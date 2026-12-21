//! Contract checks of the watchdog set — `mem_watchdog`, `blackbox_watchdog mem|thermal`, `vllm_drop_caches` and their
//! launchers `scripts/host_safety/mem_watchdog.sh`, `scripts/node_blackbox/{mem_watchdog_eta,thermal_watchdog}.sh`. They
//! replace the shells' own `--self-test`.
//!
//! The judgement is checked as pure functions with scripted inputs (no host, no clock); the daemons are started as the
//! built executables with a fake `docker` first on `PATH`, a scratch directory for every file they read or write, and a
//! stop by TERM once the line under test has appeared. Nothing needs the network, a GPU or sudo. Scratch names are the
//! process id and a counter; no case reads the clock.
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

#[path = "exec_gate.rs"]
mod exec_gate;
use terraforming_runtime::blackbox_eta;
use terraforming_runtime::hostsafety::eta_watchdog::{self as eta, Params, NO_CEILING};
use terraforming_runtime::hostsafety::mem_watchdog as mw;
use terraforming_runtime::hostsafety::thermal_watchdog as tw;
use terraforming_runtime::hostsafety::attribution::{self as att, Attribution, Decision};
use terraforming_runtime::hostsafety::{daemon, drop_caches, target};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch() -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("tn-watchdog-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    Scratch(std::fs::canonicalize(&p).unwrap())
}

// ── the kill-target predicate ───────────────────────────────────────────────

#[test]
fn target_table_and_defaults() {
    for (label, image, names, want) in target::TARGET_CASES {
        assert_eq!(
            target::bb_target_match(image, names),
            want,
            "{label}: {image} / {names}"
        );
    }
    // the table holds both directions: an organisation path alone never matches, a repository name always does
    assert!(!target::bb_target_match(
        "ghcr.io/vllm-project/guidellm:latest",
        "bench"
    ));
    assert!(target::bb_target_match("ghcr.io/org/easy-vllm:1", "x"));
    assert_eq!(target::DEFAULT_FILTER, "@vllm");
    // No default threshold exists any more (plan_26120817 D6'): the node value is manifest host_safety.mem_floor_mib.
    assert!(!std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hostsafety/target.rs")
    )
    .unwrap()
    .contains("THRESH"));
}

#[test]
fn the_three_watchdogs_use_the_one_predicate() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hostsafety");
    let daemon_rs = std::fs::read_to_string(src.join("daemon.rs")).unwrap();
    assert!(
        daemon_rs.contains("super::target::bb_target_match"),
        "the target selection of all three daemons is daemon::targets"
    );
    for f in [
        "mem_watchdog.rs",
        "eta_watchdog.rs",
        "thermal_watchdog.rs",
        "vram_watchdog.rs",
    ] {
        let text = std::fs::read_to_string(src.join(f)).unwrap();
        assert!(
            text.contains("daemon::targets("),
            "{f} must select its targets with daemon::targets"
        );
        assert!(
            !text.contains("fn bb_target_match"),
            "{f} must not carry its own copy of the predicate"
        );
    }
}

#[test]
fn new_executables_make_no_forbidden_call() {
    // The watchdogs kill containers (`docker kill`) and signal process groups; they never build, pull, run or compose, never
    // touch git or a model, and never signal by name (`pkill -f` ended its own parent shell once).
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hostsafety");
    for f in [
        "mem_watchdog.rs",
        "eta_watchdog.rs",
        "thermal_watchdog.rs",
        "daemon.rs",
        "drop_caches.rs",
        "target.rs",
        "watchdog_cli.rs",
        "vram_watchdog.rs",
        "attribution.rs",
    ] {
        let text = std::fs::read_to_string(src.join(f)).unwrap();
        for forbidden in [
            "pkill",
            "pgrep",
            "\"build\"",
            "\"pull\"",
            "\"run\"",
            "\"compose\"",
            "\"git\"",
            "huggingface",
            "\"clone\"",
        ] {
            assert!(
                !text.contains(forbidden),
                "{f} must not contain {forbidden}"
            );
        }
        if f != "daemon.rs" {
            assert!(
                !text.contains("process::Command"),
                "{f} starts no program; only daemon.rs calls docker"
            );
        }
    }
    let daemon_rs = std::fs::read_to_string(src.join("daemon.rs")).unwrap();
    let starts: Vec<&str> = daemon_rs
        .lines()
        .filter(|l| l.contains("Command::new("))
        .collect();
    assert_eq!(
        starts.len(),
        4,
        "daemon.rs starts docker in three places (list — by predicate or by name, kill, top) and nvidia-smi in one (the VRAM watchdog's query and the attribution's device usage): {starts:?}"
    );
    assert!(
        starts
            .iter()
            .all(|l| l.contains("Command::new(docker)") || l.contains("Command::new(nvidia_smi)")),
        "the only programs started are docker and nvidia-smi: {starts:?}"
    );
    assert!(
        daemon_rs.contains(".arg(\"kill\")"),
        "the only docker verb that changes state is kill"
    );
}

// ── the ETA verdict ─────────────────────────────────────────────────────────

fn eta_params() -> Params {
    let mut p = Params::fallback();
    // the band the emitter writes from the manifest; the GB10 main manifest floor (a test input, plan_26120817 D12)
    p.abs_band_mib = Some(10240);
    p.decl_margin_mib = Some(8192);
    p.decl_min_ceiling_mib = Some(16384);
    p
}

#[test]
fn fallback_constants_agree_with_the_rule_owner() {
    // The fallback of a missing parameter file is a second copy of the owner's defaults; this keeps the two together.
    let f = Params::fallback();
    let d = blackbox_eta::defaults();
    let runway = blackbox_eta::runway_s(&d).unwrap();
    assert_eq!(f.runway_ms, (runway * 1000.0).round() as i64);
    for (k, want) in [
        ("hard_floor_mib", f.hard_floor_mib),
        ("min_rate_mib_s", f.min_rate_mib_s),
    ] {
        let (_, v) = blackbox_eta::DEFAULTS
            .iter()
            .find(|(n, _)| *n == k)
            .expect(k);
        let got = match v {
            blackbox_eta::D::F(x) => *x as i64,
            blackbox_eta::D::I(n) => *n,
        };
        assert_eq!(got, want, "{k}");
    }
    assert_eq!(f.debounce_n, 3);
    assert_eq!(
        f.max_rate_mib_s, 0,
        "a missing file must leave the dual rule off (the stricter direction)"
    );
    assert_eq!(
        f.abs_band_mib, None,
        "the band has no built-in value: it is the manifest floor the emitter writes (plan_26120817 D12)"
    );
}

fn tripped(p: &Params, mem: i64, rate: i64) -> bool {
    eta::trip_now(p, NO_CEILING, mem, rate).0
}

#[test]
fn verdict_anchor_cases() {
    let p = eta_params();
    for (label, want, mem, rate) in [
        ("floor", true, 4000, 0),
        ("floor boundary is inclusive", true, 5120, 0),
        ("above the floor, still", false, 6000, 0),
        ("slow descent under min_rate", false, 60000, 0),
        (
            "the 7/22 false positive (10186 @ 44 MiB/s)",
            false,
            10186,
            44,
        ),
        ("2 GiB/s with 5 GiB left", true, 5000, 2000),
        ("6.2 GiB/s with 37 GiB left", true, 37000, 6241),
        ("6.2 GiB/s with 60 GiB left", false, 60000, 6241),
        ("normal serving", false, 120000, 1),
    ] {
        assert_eq!(tripped(&p, mem, rate), want, "{label}");
    }
}

#[test]
fn debounce_filters_a_drop_that_stops() {
    let p = eta_params();
    let fires = |c: i64, polls: &[(i64, i64)]| eta::sequence_fires(&p, c, polls);
    assert!(
        !fires(NO_CEILING, &[(37000, 6241), (20000, 100), (19800, 10)]),
        "one poll, then still"
    );
    assert!(
        fires(NO_CEILING, &[(37000, 6241), (30800, 6200), (24600, 6200)]),
        "three polls"
    );
    assert!(
        !fires(NO_CEILING, &[(37000, 6241), (30800, 6200), (31000, 0)]),
        "two polls, then recovery"
    );
}

#[test]
fn declared_floor_arms_the_rule_only_below_it() {
    let p = eta_params();
    // the three observed model loads (declared floor 40960 → ceiling 32768): no kill
    for load in [
        vec![
            (112195, 4127),
            (88000, 24195),
            (63316, 24684),
            (59894, 3422),
        ],
        vec![(106510, 9938), (82338, 24172), (57986, 24352), (59881, 0)],
        vec![(97363, 18244), (72734, 24629), (56839, 15895)],
    ] {
        assert!(!eta::sequence_fires(&p, 32768, &load), "{load:?}");
    }
    assert!(
        eta::sequence_fires(
            &p,
            NO_CEILING,
            &[(74181, 27893), (51848, 22333), (28686, 23162)]
        ),
        "no declaration: the balloon fires"
    );
    assert!(
        eta::sequence_fires(&p, 32768, &[(31000, 12000), (20000, 11000), (9000, 11000)]),
        "a drop through the declared floor re-arms"
    );
    assert!(
        tripped(&p, 4000, 0) && eta::trip_now(&p, 32768, 4000, 0).0,
        "the absolute floor ignores the declaration"
    );
}

#[test]
fn dual_rule_judges_the_fast_band_by_the_remainder() {
    let mut p = eta_params();
    p.max_rate_mib_s = 15576;
    for (label, want, mem, rate) in [
        ("under the cap the ETA rule is unchanged", true, 37000, 6241),
        ("under the cap, gentle", false, 10186, 44),
        ("R0 attempt 1 kill point", false, 50772, 21943),
        ("R0 attempt 2 kill point", false, 35158, 22799),
        ("R0 attempt 3 point", false, 46641, 23313),
        ("the cap itself is the band", false, 60000, 15576),
        ("just under the cap is the ETA rule", true, 60000, 15575),
        ("band boundary", true, 10240, 20000),
        ("band boundary + 1", false, 10241, 20000),
        ("under the floor above the cap", true, 5000, 30000),
    ] {
        assert_eq!(tripped(&p, mem, rate), want, "{label}");
    }
    assert_eq!(eta::trip_now(&p, NO_CEILING, 50772, 21943).1, "abs_band");
    assert_eq!(eta::trip_now(&p, NO_CEILING, 37000, 6241).1, "eta");
    assert_eq!(eta::trip_now(&p, NO_CEILING, 4000, 30000).1, "hard_floor");
    assert!(
        !eta::sequence_fires(
            &p,
            NO_CEILING,
            &[(74181, 27893), (51848, 22333), (28686, 23162)]
        ),
        "the real balloon is given up on purpose"
    );
    assert!(
        eta::sequence_fires(
            &p,
            NO_CEILING,
            &[(10000, 20000), (9000, 20000), (8000, 20000)]
        ),
        "three polls inside the band fire"
    );
    assert!(
        !eta::sequence_fires(
            &p,
            NO_CEILING,
            &[(20000, 20000), (12000, 20000), (9000, 20000)]
        ),
        "two polls inside the band do not"
    );
    p.max_rate_mib_s = 0;
    assert!(
        tripped(&p, 50772, 21943),
        "cap 0 = unknown = dual rule off = the old rule"
    );
}

// ── parameters and the declaration file ─────────────────────────────────────

fn settings(text: &str) -> Vec<(String, String)> {
    let s = scratch();
    let f = s.0.join("p.env");
    std::fs::write(&f, text).unwrap();
    daemon::read_settings(f.to_str().unwrap()).unwrap()
}

#[test]
fn parameter_file_is_read_not_executed() {
    let s = settings("# comment\nBB_HARD_FLOOR_MIB=3072.5\nBB_MAX_RATE_MIB_S=15576\nBB_ABS_BAND_MIB=9216\nBB_DECL_MARGIN_MIB=3072\nBB_DECL_MIN_CEILING_MIB=8192\nBB_AGENT_NOTIFY_S=900\n_CANARY=$(touch /nonexistent/x)\nBB_TP_UNCALIBRATED=\"a b\"\n");
    let (p, bad) = Params::load(&s, &|_| None);
    assert!(bad.is_empty());
    assert_eq!(
        p.hard_floor_mib, 3072,
        "the whole part of a fractional value"
    );
    assert_eq!(p.max_rate_mib_s, 15576);
    assert_eq!(p.abs_band_mib, Some(9216), "the band is the file's value");
    let (nb, bad) = Params::load(&settings("BB_MAX_RATE_MIB_S=15576\n"), &|_| None);
    assert!(bad.is_empty());
    assert_eq!(
        (nb.abs_band_mib, nb.max_rate_mib_s),
        (None, 0),
        "a file without the band switches the dual rule off instead of inventing one"
    );
    assert!(
        eta::trip_now(&nb, NO_CEILING, 50772, 21943).0,
        "without the band the fast drop is judged by the plain (stricter) rule"
    );
    assert_eq!(
        (p.decl_margin_mib, p.decl_min_ceiling_mib),
        (Some(3072), Some(8192))
    );
    assert_eq!(daemon::setting(&s, "BB_TP_UNCALIBRATED"), Some("a b"));
    let (q, bad) = Params::load(&settings("BB_HARD_FLOOR_MIB=abc\n"), &|_| None);
    assert_eq!(bad, vec!["BB_HARD_FLOOR_MIB".to_string()]);
    assert_eq!(
        q.hard_floor_mib, 5120,
        "a value that is not a number keeps the conservative fallback"
    );
    let (r, _) = Params::load(&[], &|k| {
        (k == "BB_DECL_MARGIN_MIB").then(|| "4096".to_string())
    });
    assert_eq!(
        r.decl_margin_mib,
        Some(4096),
        "the environment fills what the file does not give"
    );
}

const NOW: i64 = 1_800_000_000;

fn decl(p: &Params, text: Option<&str>) -> eta::DeclView {
    let s = scratch();
    let f = s.0.join("serve_budget.env");
    if let Some(t) = text {
        std::fs::write(&f, t).unwrap();
    }
    eta::evaluate_decl(p, f.to_str().unwrap(), NOW)
}

#[test]
fn declaration_states() {
    let p = eta_params();
    let future = NOW + 3600;
    let v = decl(&p, None);
    assert_eq!((v.state, v.ceiling), ("none", NO_CEILING));
    let v = decl(
        &p,
        Some(&format!(
            "floor_mib=40960\nexpires_epoch={future}\nlabel=glm-47-flash\n"
        )),
    );
    assert_eq!((v.state, v.ceiling), ("honored", 32768));
    assert!(
        v.extra.contains("\"label\":\"glm-47-flash\"") && !v.extra.contains("arm_ceiling_mib"),
        "{}",
        v.extra
    );
    let v = decl(
        &p,
        Some(&format!("floor_mib=40960\nexpires_epoch={}\n", NOW - 10)),
    );
    assert_eq!((v.state, v.ceiling), ("expired", NO_CEILING));
    let soon = NOW + p.expiring_s - 60;
    let v = decl(
        &p,
        Some(&format!("floor_mib=40960\nexpires_epoch={soon}\n")),
    );
    assert_eq!(
        (v.state, v.ceiling),
        ("expiring", 32768),
        "the warning keeps the rule armed"
    );
    assert!(v.reason.contains("renew-budget"));
    let v = decl(
        &p,
        Some(&format!("floor_mib=20000\nexpires_epoch={future}\n")),
    );
    assert_eq!(
        (v.state, v.ceiling),
        ("rejected", NO_CEILING),
        "a ceiling under the minimum blinds the gate"
    );
    for bad in [
        format!("floor_mib=abc\nexpires_epoch={future}\n"),
        format!("expires_epoch={future}\n"),
    ] {
        let v = decl(&p, Some(&bad));
        assert_eq!((v.state, v.ceiling), ("rejected", NO_CEILING), "{bad}");
    }
    let mut missing = p.clone();
    missing.decl_margin_mib = None;
    missing.decl_min_ceiling_mib = None;
    let v = decl(
        &missing,
        Some(&format!("floor_mib=40960\nexpires_epoch={future}\n")),
    );
    assert_eq!(
        (v.state, v.ceiling),
        ("params_missing", NO_CEILING),
        "no stand-in constants: the declaration is not interpreted"
    );
    // a declaration is data: a field value outside the allowed characters is not read
    let v = decl(
        &p,
        Some(&format!(
            "floor_mib=40960\nexpires_epoch={future}\n_CANARY=pwned\nlabel=$(id -u)\n"
        )),
    );
    assert_eq!(v.state, "honored");
    assert!(v.extra.contains("\"label\":\"\""), "{}", v.extra);
}

// ── what a trip does ────────────────────────────────────────────────────────

/// A decision over plain ids (one id = single target, none = no match).
fn dec(ids: &[&str]) -> Decision {
    let targets: Vec<daemon::Target> = ids
        .iter()
        .map(|i| daemon::Target {
            id: i.to_string(),
            full_id: i.to_string(),
            image: "easy-vllm:test".into(),
            names: format!("vllm-{i}"),
        })
        .collect();
    Decision::all(
        &targets,
        Attribution::SingleTarget,
        att::MEMORY_RULE_ID,
        "test".into(),
        Vec::new(),
        &[],
    )
}

fn eta_watch(dir: &Path, dry: bool) -> eta::Watch {
    eta::Watch {
        cfg: eta::Cfg {
            filter: "@vllm".into(),
            interval_s: 1,
            dry_run: dry,
            hb_sec: 0,
            params_path: String::new(),
            events: dir.join("events.jsonl").to_string_lossy().into_owned(),
            decl_path: String::new(),
            docker: "docker".into(),
        },
        params: eta_params(),
        params_src: "test".into(),
        ceiling: NO_CEILING,
        decl_state: String::new(),
    }
}

fn events(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("events.jsonl")).unwrap_or_default()
}

#[test]
fn eta_dry_run_kills_nothing_and_says_so() {
    let s = scratch();
    let w = eta_watch(&s.0, true);
    let mut calls = Vec::new();
    let rc = w.fire(
        9000,
        20000,
        "abs_band",
        3,
        &dec(&["cafe1234"]),
        &mut |ids| {
            calls.push(ids.to_vec());
            (0, String::new())
        },
    );
    assert_eq!(rc, 1);
    assert!(calls.is_empty(), "docker must not be called");
    let ev = events(&s.0);
    assert!(
        ev.contains("\"kind\":\"watchdog_trip_dryrun\"")
            && ev.contains("\"mode\":\"dry-run\"")
            && ev.contains("\"action\":\"none\""),
        "{ev}"
    );
    assert!(
        !ev.contains("\"kind\":\"watchdog_trip\""),
        "a dry run must not write the armed event"
    );
}

#[test]
fn eta_armed_kills_and_records_the_outcome_that_happened() {
    let s = scratch();
    let w = eta_watch(&s.0, false);
    let mut calls = Vec::new();
    assert_eq!(
        w.fire(
            9000,
            20000,
            "abs_band",
            3,
            &dec(&["cafe1234"]),
            &mut |ids| {
                calls.push(ids.to_vec());
                (0, "cafe1234\n".into())
            }
        ),
        0
    );
    assert_eq!(calls, vec![vec!["cafe1234".to_string()]]);
    let ev = events(&s.0);
    assert!(
        ev.contains("\"mode\":\"armed\"") && ev.contains("\"kind\":\"watchdog_kill_ack\""),
        "{ev}"
    );
    // a kill that failed is recorded as failed, never as acknowledged
    std::fs::remove_file(s.0.join("events.jsonl")).unwrap();
    assert_eq!(
        w.fire(
            9000,
            20000,
            "abs_band",
            3,
            &dec(&["cafe1234"]),
            &mut |_| (1, "cannot kill\n".into())
        ),
        0
    );
    let ev = events(&s.0);
    assert!(
        ev.contains("\"kind\":\"watchdog_kill_failed\"") && !ev.contains("watchdog_kill_ack"),
        "{ev}"
    );
    // no match: no kill at all
    std::fs::remove_file(s.0.join("events.jsonl")).unwrap();
    let mut called = false;
    assert_eq!(
        w.fire(9000, 20000, "abs_band", 3, &dec(&[]), &mut |_| {
            called = true;
            (0, String::new())
        }),
        2
    );
    assert!(!called && events(&s.0).contains("watchdog_trip_nomatch"));
}

// ── the thermal watchdog ────────────────────────────────────────────────────

fn thermal_watch(dir: &Path, dry: bool) -> tw::Watch {
    tw::Watch {
        cfg: tw::config(&[], &|_| None, 1)
            .unwrap()
            .with_events(dir.join("events.jsonl").to_string_lossy().into_owned(), dry),
        loaded: tw::load_params(&[]),
        state: Default::default(),
    }
}

trait WithEvents {
    fn with_events(self, events: String, dry: bool) -> Self;
}
impl WithEvents for tw::Cfg {
    fn with_events(mut self, events: String, dry: bool) -> Self {
        self.events = events;
        self.dry_run = dry;
        self
    }
}

fn thermal_fires(w: &mut tw::Watch, polls: &[(i64, i64, bool)]) -> Option<&'static str> {
    w.state = Default::default();
    let mut rule = None;
    for (pwr, soc, stale) in polls {
        let v = w.step(*pwr, *soc, *stale);
        if v.trip {
            rule = Some(v.rule);
        }
    }
    rule
}

fn rep(n: i64, poll: (i64, i64, bool)) -> Vec<(i64, i64, bool)> {
    (0..n).map(|_| poll).collect()
}

#[test]
fn thermal_axes() {
    let s = scratch();
    let mut w = thermal_watch(&s.0, false);
    let a = -1;
    assert_eq!(
        thermal_fires(&mut w, &rep(59, (1000, a, false))),
        None,
        "100 W, 59 polls"
    );
    assert_eq!(
        thermal_fires(&mut w, &rep(60, (1000, a, false))),
        Some("gpu_pwr_sustained")
    );
    assert_eq!(
        thermal_fires(&mut w, &rep(10, (1008, a, false))),
        None,
        "a 100.8 W burst of 10 s"
    );
    assert_eq!(
        thermal_fires(&mut w, &rep(600, (450, a, false))),
        None,
        "45 W for 600 polls"
    );
    assert_eq!(
        thermal_fires(&mut w, &rep(29, (a, 97, false))),
        None,
        "97 C for 29 polls"
    );
    assert_eq!(
        thermal_fires(&mut w, &rep(30, (a, 97, false))),
        Some("soc_temp_sustained")
    );
    assert_eq!(
        thermal_fires(&mut w, &rep(3, (a, 99, false))),
        Some("soc_hard_ceiling")
    );
    assert_eq!(
        thermal_fires(&mut w, &[(a, 99, false), (a, 60, false), (a, 99, false)]),
        None,
        "the immediate tier needs consecutive polls"
    );
    assert_eq!(
        thermal_fires(&mut w, &rep(600, (a, 47, false))),
        None,
        "an ordinary 47 C"
    );
    assert_eq!(
        thermal_fires(&mut w, &rep(600, (a, a, false))),
        None,
        "no reading at all is not 0"
    );
    // a stale tail freezes the power bucket (it neither adds nor drains)
    w.state = Default::default();
    for _ in 0..30 {
        w.step(1000, a, false);
    }
    let before = w.state.gpu_bucket;
    for _ in 0..50 {
        w.step(1000, a, true);
    }
    assert_eq!(w.state.gpu_bucket, before);
    // a disarmed power axis (an uncalibrated GPU) adds nothing however high the reading
    w.loaded.gpu_axis = false;
    assert_eq!(thermal_fires(&mut w, &rep(600, (5000, a, false))), None);
}

#[test]
fn thermal_signal_readers() {
    let s = scratch();
    let root = s.0.join("thermal");
    for (z, t) in [
        ("0", "46800"),
        ("1", "45000"),
        ("5", "91200"),
        ("6", "45800"),
        ("7", "2147483647"),
        ("8", "-274000"),
    ] {
        std::fs::create_dir_all(root.join(format!("thermal_zone{z}"))).unwrap();
        std::fs::write(root.join(format!("thermal_zone{z}/temp")), format!("{t}\n")).unwrap();
    }
    assert_eq!(
        tw::read_soc(root.to_str().unwrap()),
        Some((91, "5".to_string())),
        "the hottest plausible zone"
    );
    assert_eq!(
        tw::read_soc(s.0.join("none").to_str().unwrap()),
        None,
        "no zone is absent, not 0"
    );
    let csv = s.0.join("s.csv");
    std::fs::write(&csv, "ts,mem_avail,mem_rate,gpu_temp,gpu_pwr,gpu_sm,gpu_util,gpu_mem,load1,ctr_n,soc_temp,soc_zone\n1787477017,19251,0,63,90.33,2457,96,,1.0,1,47,0\n").unwrap();
    assert_eq!(tw::read_gpu(csv.to_str().unwrap()), (1787477017, 903));
    std::fs::write(&csv, "ts,mem_avail,mem_rate,gpu_temp,gpu_pwr,gpu_sm,gpu_util,gpu_mem,load1,ctr_n\n1787400000,60000,0,70,45.0,2400,50,,1.0,1\n").unwrap();
    assert_eq!(
        tw::read_gpu(csv.to_str().unwrap()),
        (1787400000, 450),
        "an older schema is read too"
    );
    std::fs::write(&csv, "ts,a\n1787400001,60000,0,70,,2400,50,,1.0,1\n").unwrap();
    assert_eq!(
        tw::read_gpu(csv.to_str().unwrap()),
        (1787400001, -1),
        "an empty power column is absent"
    );
    std::fs::write(&csv, "ts,mem_avail\n").unwrap();
    assert_eq!(tw::read_gpu(csv.to_str().unwrap()), (0, -1), "no data row");
    assert_eq!(
        tw::read_gpu(s.0.join("nope.csv").to_str().unwrap()),
        (0, -1),
        "no file"
    );
}

#[test]
fn thermal_fire_paths() {
    let s = scratch();
    let ids = ["cafe1234"];
    let w = thermal_watch(&s.0, true);
    let mut calls = 0;
    assert_eq!(
        w.fire(
            "gpu_pwr_sustained",
            "gpu=90W",
            "\"gpu_bucket\":60",
            -1,
            &dec(&ids),
            &mut |_| {
                calls += 1;
                (0, String::new())
            }
        ),
        1
    );
    assert_eq!(calls, 0);
    let ev = events(&s.0);
    assert!(
        ev.contains("\"kind\":\"thermal_trip_dryrun\"")
            && ev.contains("\"mode\":\"dry-run\"")
            && !ev.contains("\"kind\":\"thermal_trip\""),
        "{ev}"
    );
    let w = thermal_watch(&s.0, false);
    std::fs::remove_file(s.0.join("events.jsonl")).unwrap();
    assert_eq!(
        w.fire(
            "gpu_pwr_sustained",
            "gpu=90W",
            "\"gpu_bucket\":60",
            -1,
            &dec(&ids),
            &mut |_| (1, "cannot kill\n".into())
        ),
        0
    );
    let ev = events(&s.0);
    assert!(
        ev.contains("thermal_kill_failed") && !ev.contains("thermal_kill_ack"),
        "{ev}"
    );
    std::fs::remove_file(s.0.join("events.jsonl")).unwrap();
    assert_eq!(
        w.fire(
            "gpu_pwr_sustained",
            "gpu=90W",
            "\"gpu_bucket\":60",
            -1,
            &dec(&[]),
            &mut |_| (0, String::new())
        ),
        2
    );
}

// ── the drop-caches helper ──────────────────────────────────────────────────

#[test]
fn drop_caches_requires_root_and_writes_one_value() {
    let s = scratch();
    let f = s.0.join("drop_caches");
    std::fs::write(&f, "0\n").unwrap();
    assert_eq!(
        drop_caches::run_with(1000, f.to_str().unwrap()),
        1,
        "not root: refused"
    );
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "0\n",
        "and nothing written"
    );
    assert_eq!(drop_caches::run_with(0, f.to_str().unwrap()), 0);
    assert_eq!(std::fs::read_to_string(&f).unwrap().trim(), "3");
    assert_eq!(
        drop_caches::run_with(0, s.0.join("no/such/dir/file").to_str().unwrap()),
        1,
        "a failed write is a failure"
    );
}

#[test]
fn drop_caches_executable_ignores_its_arguments() {
    // As a non-root caller the executable refuses (the sudoers line runs it without arguments, as root).
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let bin = Path::new(env!("CARGO_BIN_EXE_vllm_drop_caches"));
    let o = exec_gate::output(Command::new(bin).args(["--anything", "x"]));
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("root 필요"));
}

// ── mem_watchdog: the command line ──────────────────────────────────────────

fn mem_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_mem_watchdog"))
}

fn exit_code(args: &[&str]) -> Option<i32> {
    exec_gate::spawn(
        Command::new(mem_bin())
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .wait()
    .unwrap()
    .code()
}

#[test]
fn mem_watchdog_rejects_malformed_arguments() {
    for args in [
        vec!["--pgid", "12345"],
        vec!["--pgid", "abc", "--starttime", "5"],
        vec!["--pgid", "1", "--starttime", "5"],
        vec!["--pgid", "0", "--starttime", "5"],
        vec!["--pgid", "0123", "--starttime", "5"],
        vec!["--pgid", "12345", "--starttime", "5;id"],
        vec!["--pgid", "12345", "--starttime", "5", "--interval-s", "0"],
        vec!["--pgid", "12345", "--starttime", "5", "myfilter"],
        vec!["myfilter", "10240", "2", "--pgid", "5"],
        vec!["--self-test", "extra"],
        vec!["x", "notanumber"],
        // A given value out of range is a usage error, never a silent default (plan_26120817 stage 0).
        vec!["@vllm", "99999999999999999999", "1"],
        vec!["@vllm", "10240", "99999999999999999999999"],
        vec![
            "--pgid",
            "12345",
            "--starttime",
            "5",
            "--thresh-mib",
            "99999999999999999999",
        ],
    ] {
        assert_eq!(exit_code(&args), Some(2), "{args:?}");
    }
}

#[test]
fn mem_watchdog_self_test_passes() {
    assert_eq!(exit_code(&["--self-test"]), Some(0));
}

#[test]
fn mem_watchdog_threshold_has_no_default() {
    // The threshold is the node's manifest host_safety.mem_floor_mib, passed by every caller (plan_26120817 D6'); an
    // omitted or zero one is a usage error, never a silent number. The value 8192 below is a fixture, not a node's.
    let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    for omitted in [
        &[][..],
        &["@vllm"][..],
        &["--pgid", "12345", "--starttime", "77"][..],
        &["@vllm", "0", "1"][..],
    ] {
        assert_eq!(mw::parse(&argv(omitted)).err(), Some(2), "{omitted:?}");
    }
    let c = mw::parse(&argv(&["@vllm", "8192", "1"])).unwrap().unwrap();
    assert_eq!(
        (c.filter.as_str(), c.thresh_mib, c.interval_s),
        ("@vllm", 8192, 1),
        "the argument shape of the resident unit"
    );
    let c = mw::parse(&argv(&[
        "--pgid",
        "12345",
        "--starttime",
        "77",
        "--thresh-mib",
        "8192",
    ]))
    .unwrap()
    .unwrap();
    assert_eq!(
        c.kind,
        mw::Kind::Pgid {
            pgid: 12345,
            starttime: "77".into()
        }
    );
    assert_eq!((c.filter.as_str(), c.thresh_mib), ("pgid:12345", 8192));
}

#[test]
fn mem_watchdog_normalizes_empty_positional_filter() {
    for (args, expected) in [
        (&["", "2048"][..], target::DEFAULT_FILTER),
        (&["", "2048", "3"][..], target::DEFAULT_FILTER),
        (&["serve-custom", "2048", "3"][..], "serve-custom"),
    ] {
        let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let cfg = mw::parse(&argv).unwrap().unwrap();
        assert_eq!(cfg.kind, mw::Kind::Container, "{args:?}");
        assert_eq!(cfg.filter, expected, "{args:?}");
    }
}

#[test]
fn eta_watchdog_normalizes_empty_positional_filter() {
    for (args, expected) in [
        (&[][..], target::DEFAULT_FILTER),
        (&[""][..], target::DEFAULT_FILTER),
        (&["--dry-run", "", "3"][..], target::DEFAULT_FILTER),
        (&["serve-custom", "3"][..], "serve-custom"),
    ] {
        let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let cfg = eta::config(&argv, &|_| None).unwrap();
        assert_eq!(cfg.filter, expected, "{args:?}");
    }
}

#[test]
fn thermal_watchdog_normalizes_empty_positional_filter() {
    for (args, expected) in [
        (&[][..], target::DEFAULT_FILTER),
        (&[""][..], target::DEFAULT_FILTER),
        (&["--dry-run", "", "3"][..], target::DEFAULT_FILTER),
        (&["serve-custom", "3"][..], "serve-custom"),
    ] {
        let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let cfg = tw::config(&argv, &|_| None, 0).unwrap();
        assert_eq!(cfg.filter, expected, "{args:?}");
    }
}

// ── mem_watchdog and the other daemons as processes ─────────────────────────

/// A fake `docker` on the front of PATH: it logs its arguments, answers `ps`, and `kill` exits `kill_rc`.
fn fake_docker(dir: &Path, kill_rc: i32) -> (PathBuf, PathBuf) {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = dir.join("docker_calls");
    let body = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$1\" in\n  ps) case \"$*\" in\n    *name=*) printf 'cafe1234|easy-vllm:1|x-serve\\n' ;;\n    *--format*) printf 'aaa|easy-vllm:1|serve\\nbbb|ghcr.io/vllm-project/guidellm:latest|guidellm-bench\\nccc|ubuntu:24.04|helper\\n' ;;\n    *) echo cafe1234 ;;\n  esac ;;\n  kill) exit {kill_rc} ;;\nesac\nexit 0\n",
        log.display()
    );
    exec_gate::write_exec(&bin.join("docker"), &body);
    (bin, log)
}

fn spawn_daemon(
    bin: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    path_front: &Path,
    out: &Path,
) -> Child {
    let file = std::fs::File::create(out).unwrap();
    let err = file.try_clone().unwrap();
    let mut c = Command::new(bin);
    c.args(args)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", path_front.display()))
        .env("MEMWATCH_HEARTBEAT_SEC", "0")
        .envs(envs.iter().copied())
        .stdin(Stdio::null())
        .stdout(file)
        .stderr(err);
    exec_gate::spawn(&mut c)
}

/// Waits (in 100 ms steps, at most `steps`) until the file contains `needle`.
fn wait_for(path: &Path, needle: &str, steps: u32) -> bool {
    for _ in 0..steps {
        if std::fs::read_to_string(path).is_ok_and(|t| t.contains(needle)) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}

fn stop_with_term(mut child: Child) -> Option<i32> {
    // SAFETY: the pid is this test's own child.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    child.wait().unwrap().code()
}

#[test]
fn mem_watchdog_container_mode_kills_with_docker_only() {
    let s = scratch();
    let (bin, log) = fake_docker(&s.0, 0);
    let out = s.0.join("out.log");
    let child = spawn_daemon(&mem_bin(), &["x", "999999999", "1"], &[], &bin, &out);
    assert!(
        wait_for(&out, "TRIP MemAvailable=", 100),
        "{}",
        std::fs::read_to_string(&out).unwrap_or_default()
    );
    assert_eq!(stop_with_term(child), Some(143));
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(
        text.contains(
            "[mem-watchdog] start filter='x' threshold=999999999MiB interval=1s heartbeat=0s pid="
        ),
        "{text}"
    );
    assert!(text.contains("→ docker kill cafe1234 "), "{text}");
    assert!(
        text.contains("[mem-watchdog] stop rc=143 signal=TERM "),
        "{text}"
    );
    assert!(
        !text.contains("target_kind"),
        "container mode must not speak of process groups"
    );
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(calls.lines().any(|l| l == "kill cafe1234"), "{calls}");
    assert!(
        calls.contains("name=x"),
        "the name filter is passed on: {calls}"
    );
    assert!(
        calls
            .lines()
            .all(|l| l.starts_with("ps ") || l.starts_with("kill ")),
        "docker is only asked to list and kill: {calls}"
    );
}

#[test]
fn mem_watchdog_wide_filter_spares_the_measurement_tool() {
    let s = scratch();
    let (bin, log) = fake_docker(&s.0, 0);
    let out = s.0.join("out.log");
    let child = spawn_daemon(&mem_bin(), &["@vllm", "999999999", "1"], &[], &bin, &out);
    assert!(wait_for(&out, "docker kill", 100));
    stop_with_term(child);
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(
        calls.lines().any(|l| l == "kill aaa"),
        "only the serving container is killed: {calls}"
    );
    assert!(
        !calls
            .lines()
            .any(|l| l.starts_with("kill") && l.contains("bbb")),
        "the guidellm container survives: {calls}"
    );
}

#[test]
fn mem_watchdog_failed_kill_is_reported() {
    let s = scratch();
    let (bin, _) = fake_docker(&s.0, 1);
    let out = s.0.join("out.log");
    let child = spawn_daemon(&mem_bin(), &["x", "999999999", "1"], &[], &bin, &out);
    assert!(wait_for(&out, "KILL-FAILED rc=1", 100));
    stop_with_term(child);
}

/// A process group in its own session: a shell with one member that ignores TERM (`immune`) or plain sleepers.
struct Group {
    child: Child,
    pgid: i32,
    starttime: String,
}

impl Group {
    fn spawn(immune: bool) -> Group {
        let script = if immune {
            "(trap '' TERM; exec sleep 300) & sleep 300 & wait"
        } else {
            "sleep 300 & wait"
        };
        let mut c = Command::new("sh");
        c.args(["-c", script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: `setsid` is async-signal-safe and the only call made between fork and exec.
        unsafe {
            c.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let child = exec_gate::spawn(&mut c);
        let pgid = child.id() as i32;
        let proc = Path::new("/proc");
        for _ in 0..100 {
            if mw::group_live_pids(proc, pgid).len() >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let starttime = mw::proc_ident(proc, pgid)
            .expect("leader visible")
            .starttime;
        Group {
            child,
            pgid,
            starttime,
        }
    }

    fn alive(&self) -> bool {
        matches!(
            mw::target_state(Path::new("/proc"), self.pgid, &self.starttime),
            mw::TargetState::Alive
        )
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // only the group this case started, and only while its identity still matches
        if self.alive() {
            // SAFETY: signals the process group of this test's own child.
            unsafe { libc::kill(-self.pgid, libc::SIGKILL) };
        }
        let _ = self.child.wait();
    }
}

fn pgid_args(g: &Group, extra: &[&str]) -> Vec<String> {
    let mut v = vec![
        "--pgid".to_string(),
        g.pgid.to_string(),
        "--starttime".to_string(),
        g.starttime.clone(),
    ];
    v.extend(extra.iter().map(|s| s.to_string()));
    v
}

#[test]
fn mem_watchdog_pgid_mode_ends_the_target_group_only() {
    let s = scratch();
    let (bin, _) = fake_docker(&s.0, 0);
    let target = Group::spawn(true);
    let control = Group::spawn(false);
    let out = s.0.join("run.log");
    let args = pgid_args(&target, &["--thresh-mib", "999999999", "--interval-s", "1"]);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut child = spawn_daemon(
        &mem_bin(),
        &argv,
        &[("MEMWATCH_PGID_GRACE_S", "1")],
        &bin,
        &out,
    );
    let rc = child.wait().unwrap().code();
    let text = std::fs::read_to_string(&out).unwrap();
    assert_eq!(
        rc,
        Some(0),
        "the daemon ends when the leader is gone: {text}"
    );
    assert!(
        text.contains("TRIP MemAvailable=")
            && text.contains(&format!("target_kind=pgid pgid={}", target.pgid)),
        "{text}"
    );
    assert!(
        text.contains(&format!("SIGKILL target_kind=pgid pgid={}", target.pgid)),
        "a member that ignores TERM is escalated: {text}"
    );
    assert!(
        !text.contains("docker kill"),
        "pgid mode never talks to docker: {text}"
    );
    assert!(
        mw::group_live_pids(Path::new("/proc"), target.pgid).is_empty(),
        "every member of the target group is gone"
    );
    assert!(
        control.alive(),
        "a group that is not the target is never touched"
    );
}

#[test]
fn mem_watchdog_pgid_mode_ends_by_itself_when_the_leader_goes() {
    let s = scratch();
    let (bin, _) = fake_docker(&s.0, 0);
    let target = Group::spawn(false);
    let out = s.0.join("end.log");
    let args = pgid_args(&target, &["--thresh-mib", "1", "--interval-s", "1"]);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut child = spawn_daemon(&mem_bin(), &argv, &[], &bin, &out);
    assert!(wait_for(&out, "start filter='pgid:", 100));
    assert!(
        child.try_wait().unwrap().is_none(),
        "the daemon stays while the target lives"
    );
    // SAFETY: signals the group of this test's own child.
    unsafe { libc::kill(-target.pgid, libc::SIGKILL) };
    assert_eq!(child.wait().unwrap().code(), Some(0));
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(
        text.contains(&format!("표적 종료 target_kind=pgid pgid={}", target.pgid)),
        "the end is explained: {text}"
    );
}

#[test]
fn mem_watchdog_refuses_to_arm_on_a_wrong_target() {
    let s = scratch();
    let (bin, _) = fake_docker(&s.0, 0);
    let g = Group::spawn(false);
    let out = s.0.join("arm.log");
    let wrong = (g.starttime.parse::<u64>().unwrap() + 1).to_string();
    for args in [
        vec![
            "--pgid".to_string(),
            "4194000".into(),
            "--starttime".into(),
            "1".into(),
            "--thresh-mib".into(),
            "1".into(),
        ],
        vec![
            "--pgid".to_string(),
            g.pgid.to_string(),
            "--starttime".into(),
            wrong,
            "--thresh-mib".into(),
            "1".into(),
        ],
    ] {
        let argv: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut child = spawn_daemon(&mem_bin(), &argv, &[], &bin, &out);
        assert_eq!(child.wait().unwrap().code(), Some(1), "{args:?}");
    }
    assert!(g.alive(), "a refused arming leaves the target alone");
    // the watchdog's own process group is never a target
    let me = mw::proc_ident(Path::new("/proc"), std::process::id() as i32)
        .unwrap()
        .pgrp;
    assert!(me > 1);
}

// ── blackbox_watchdog ───────────────────────────────────────────────────────

fn bw_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_blackbox_watchdog"))
}

#[test]
fn blackbox_watchdog_has_two_subcommands_and_self_tests() {
    for sub in ["mem", "thermal"] {
        let o = exec_gate::output(Command::new(bw_bin()).args([sub, "--self-test"]));
        assert_eq!(
            o.status.code(),
            Some(0),
            "{sub}: {}",
            String::from_utf8_lossy(&o.stdout)
        );
        assert!(String::from_utf8_lossy(&o.stdout).contains("self-test: PASS"));
    }
    assert_eq!(
        exec_gate::output(&mut Command::new(bw_bin())).status.code(),
        Some(2)
    );
    assert_eq!(
        exec_gate::output(Command::new(bw_bin()).arg("other"))
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn eta_daemon_dry_run_records_without_killing() {
    let s = scratch();
    let (bin, log) = fake_docker(&s.0, 0);
    let node = s.0.join("node");
    std::fs::create_dir_all(node.join("events")).unwrap();
    // an absolute floor above any real reading: every poll is a trip, three in a row fire
    let params = s.0.join("eta_params.env");
    std::fs::write(&params, "BB_HARD_FLOOR_MIB=999999999\nBB_DEBOUNCE_N=3\nBB_DECL_MARGIN_MIB=3072\nBB_DECL_MIN_CEILING_MIB=8192\n").unwrap();
    let ev = node.join("events/watchdog.jsonl");
    let out = s.0.join("eta.log");
    let child = spawn_daemon(
        &bw_bin(),
        &["mem", "--dry-run", "@vllm", "1"],
        &[
            ("BB_PARAMS", params.to_str().unwrap()),
            ("BB_EVENTS", ev.to_str().unwrap()),
        ],
        &bin,
        &out,
    );
    assert!(
        wait_for(&out, "TRIP-DRYRUN", 100),
        "{}",
        std::fs::read_to_string(&out).unwrap_or_default()
    );
    assert_eq!(stop_with_term(child), Some(143));
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("[bb-watchdog] ★★ DRY-RUN"), "{text}");
    assert!(
        text.contains("rule=hard_floor streak=3 → 실무장이었으면 docker kill aaa "),
        "the target list is the predicate's: {text}"
    );
    let events = std::fs::read_to_string(&ev).unwrap();
    assert!(
        events.contains("\"kind\":\"watchdog_trip_dryrun\"")
            && events.contains("\"would_kill_targets\":\"aaa\""),
        "{events}"
    );
    assert!(
        events.contains("\"kind\":\"watchdog_stop\"") && events.contains("\"signal\":\"TERM\""),
        "{events}"
    );
    assert!(
        events.lines().all(|l| l.contains("\"mode\":\"dry-run\"")),
        "every event carries its mode: {events}"
    );
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(
        !calls.lines().any(|l| l.starts_with("kill")),
        "a dry run kills nothing: {calls}"
    );
}

#[test]
fn eta_daemon_armed_kills_the_serving_container() {
    let s = scratch();
    let (bin, log) = fake_docker(&s.0, 0);
    let node = s.0.join("node");
    std::fs::create_dir_all(node.join("events")).unwrap();
    let params = s.0.join("eta_params.env");
    std::fs::write(&params, "BB_HARD_FLOOR_MIB=999999999\nBB_DEBOUNCE_N=3\nBB_DECL_MARGIN_MIB=3072\nBB_DECL_MIN_CEILING_MIB=8192\n").unwrap();
    let ev = node.join("events/watchdog.jsonl");
    let out = s.0.join("eta.log");
    let child = spawn_daemon(
        &bw_bin(),
        &["mem", "@vllm", "1"],
        &[
            ("BB_PARAMS", params.to_str().unwrap()),
            ("BB_EVENTS", ev.to_str().unwrap()),
        ],
        &bin,
        &out,
    );
    assert!(wait_for(&out, "TRIP mem=", 100));
    stop_with_term(child);
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("streak=3 → docker kill aaa "), "{text}");
    assert!(std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .any(|l| l == "kill aaa"));
    let events = std::fs::read_to_string(&ev).unwrap();
    assert!(
        events.contains("\"kind\":\"watchdog_kill_ack\"") && events.contains("\"mode\":\"armed\""),
        "{events}"
    );
}

#[test]
fn eta_daemon_without_a_parameter_file_says_so_and_still_runs() {
    let s = scratch();
    let (bin, _) = fake_docker(&s.0, 0);
    let out = s.0.join("eta.log");
    let missing = s.0.join("none.env");
    let node = s.0.join("node");
    std::fs::create_dir_all(node.join("events")).unwrap();
    let decl = node.join("serve_budget.env");
    let child = spawn_daemon(
        &bw_bin(),
        &["mem", "--dry-run", "@vllm", "1"],
        &[
            ("BB_PARAMS", missing.to_str().unwrap()),
            ("BB_DECL", decl.to_str().unwrap()),
        ],
        &bin,
        &out,
    );
    assert!(
        wait_for(&out, "DECL params_missing", 100),
        "{}",
        std::fs::read_to_string(&out).unwrap_or_default()
    );
    stop_with_term(child);
    assert!(std::fs::read_to_string(&out)
        .unwrap()
        .contains("(내장 기본값 —"));
}

#[test]
fn thermal_daemon_needs_a_node_dir() {
    let s = scratch();
    let (bin, _) = fake_docker(&s.0, 0);
    let out = s.0.join("tp.log");
    let mut child = spawn_daemon(&bw_bin(), &["thermal", "--dry-run"], &[], &bin, &out);
    assert_eq!(child.wait().unwrap().code(), Some(1));
    assert!(std::fs::read_to_string(&out)
        .unwrap()
        .contains("노드 디렉터리를 알 수 없다"));
}

#[test]
fn thermal_daemon_dry_run_trips_on_the_hard_ceiling() {
    let s = scratch();
    let (bin, log) = fake_docker(&s.0, 0);
    let node = s.0.join("node");
    std::fs::create_dir_all(node.join("events")).unwrap();
    let zones = s.0.join("thermal");
    std::fs::create_dir_all(zones.join("thermal_zone0")).unwrap();
    std::fs::write(zones.join("thermal_zone0/temp"), "100000\n").unwrap();
    let ev = node.join("events/thermal.jsonl");
    let out = s.0.join("tp.log");
    let child = spawn_daemon(
        &bw_bin(),
        &["thermal", "--dry-run", "@vllm", "1"],
        &[
            ("BB_TP_NODE_DIR", node.to_str().unwrap()),
            ("BB_TP_EVENTS", ev.to_str().unwrap()),
            ("BB_TP_THERMAL_ROOT", zones.to_str().unwrap()),
            ("BB_TP_PARAMS", s.0.join("none.env").to_str().unwrap()),
            ("TW_HEARTBEAT_SEC", "0"),
        ],
        &bin,
        &out,
    );
    assert!(
        wait_for(&out, "TRIP-DRYRUN rule=soc_hard_ceiling", 100),
        "{}",
        std::fs::read_to_string(&out).unwrap_or_default()
    );
    stop_with_term(child);
    let events = std::fs::read_to_string(&ev).unwrap();
    assert!(
        events.contains("\"kind\":\"thermal_trip_dryrun\"")
            && events.contains("\"would_kill_targets\":\"aaa\""),
        "{events}"
    );
    assert!(
        events.contains("\"kind\":\"thermal_watchdog_start\"")
            && events.contains("\"soc_axis\":\"on\""),
        "{events}"
    );
    assert!(
        !std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .any(|l| l.starts_with("kill")),
        "a dry run kills nothing"
    );
}

// ── the launchers ───────────────────────────────────────────────────────────

/// A launcher (relative to the skill's `scripts/`) where this checkout holds it: the blackbox and host-safety launchers sit
/// under their source on the main and under the sub install placement on a sub (`role_contract::repo_input::placed`).
fn launcher_path(launcher: &str) -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    role_contract::repo_input::placed(&repo, &format!("skills/terraforming_node/scripts/{launcher}"))
        .unwrap_or_else(|| panic!("{launcher}: not in this checkout"))
}

fn launcher(rel: &str) -> PathBuf {
    launcher_path(rel)
}

fn bin_dir() -> PathBuf {
    mem_bin().parent().unwrap().to_path_buf()
}

fn via_launcher(
    rel: &str,
    args: &[&str],
    envs: &[(&str, &str)],
    path_front: &Path,
    out: &Path,
) -> Child {
    let mut all = vec![launcher(rel).to_string_lossy().into_owned()];
    all.extend(args.iter().map(|s| s.to_string()));
    let argv: Vec<&str> = all.iter().map(String::as_str).collect();
    let bd = bin_dir();
    let mut envs = envs.to_vec();
    envs.push(("TERRAFORMING_BIN_DIR", bd.to_str().unwrap()));
    spawn_daemon(Path::new("/bin/bash"), &argv, &envs, path_front, out)
}

#[test]
fn launchers_run_the_self_tests_of_their_executables() {
    for rel in [
        "host_safety/mem_watchdog.sh",
        "node_blackbox/mem_watchdog_eta.sh",
        "node_blackbox/thermal_watchdog.sh",
    ] {
        let o = exec_gate::output(
            Command::new("bash")
                .arg(launcher(rel))
                .arg("--self-test")
                .env("TERRAFORMING_BIN_DIR", bin_dir()),
        );
        assert_eq!(
            o.status.code(),
            Some(0),
            "{rel}: {}",
            String::from_utf8_lossy(&o.stdout)
        );
        assert!(
            String::from_utf8_lossy(&o.stdout).contains("self-test: PASS"),
            "{rel}"
        );
    }
}

#[test]
fn the_launcher_keeps_its_name_as_argv_zero_so_teardown_finds_it() {
    // verify, purge, single_serve_down.sh and multinode_serve_smoke.sh recognise a narrow instance by `<path>/mem_watchdog.sh`
    // in argv[0] (or `bash <path>/mem_watchdog.sh` for an instance started before the launcher became a launcher)
    let s = scratch();
    let (bin, _) = fake_docker(&s.0, 0);
    let out = s.0.join("l.log");
    let child = via_launcher(
        "host_safety/mem_watchdog.sh",
        &["x", "999999999", "1"],
        &[],
        &bin,
        &out,
    );
    assert!(wait_for(&out, "[mem-watchdog] start filter='x'", 100));
    let raw = std::fs::read(format!("/proc/{}/cmdline", child.id())).unwrap();
    let argv: Vec<String> = raw
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    assert!(
        argv[0].ends_with("/host_safety/mem_watchdog.sh"),
        "{argv:?}"
    );
    assert_eq!(&argv[1..], ["x", "999999999", "1"], "{argv:?}");
    assert!(
        terraforming_runtime::hostsafety::units::is_narrow_memwatch(&argv),
        "{argv:?}"
    );
    // the resident unit's name and a bare mention are not an instance
    let unit = ["/usr/local/sbin/easy-vllm-memwatch", "@vllm", "10240", "1"].map(String::from);
    assert!(!terraforming_runtime::hostsafety::units::is_narrow_memwatch(&unit));
    let mention = ["bash", "-c", "echo mem_watchdog.sh"].map(String::from);
    assert!(!terraforming_runtime::hostsafety::units::is_narrow_memwatch(&mention));
    let old = ["bash", "/x/mem_watchdog.sh", "x"].map(String::from);
    assert!(
        terraforming_runtime::hostsafety::units::is_narrow_memwatch(&old),
        "the earlier `bash <script>` shape is still found"
    );
    stop_with_term(child);
}

#[test]
fn a_launcher_without_its_executable_says_what_to_build() {
    let s = scratch();
    let empty = s.0.join("none");
    std::fs::create_dir_all(&empty).unwrap();
    for rel in [
        "host_safety/mem_watchdog.sh",
        "node_blackbox/mem_watchdog_eta.sh",
        "node_blackbox/thermal_watchdog.sh",
    ] {
        let o = exec_gate::output(
            Command::new("bash")
                .arg(launcher(rel))
                .env("TERRAFORMING_BIN_DIR", &empty),
        );
        assert_eq!(o.status.code(), Some(127), "{rel}");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(
            err.contains("Rust 실행파일이 없다") && err.contains("build_rust_packages.sh"),
            "{rel}: {err}"
        );
    }
    // a file that is not an ELF is refused too
    let fake = s.0.join("fake");
    std::fs::create_dir_all(&fake).unwrap();
    exec_gate::write_exec(&fake.join("mem_watchdog"), "#!/bin/sh\nexit 0\n");
    let o = exec_gate::output(
        Command::new("bash")
            .arg(launcher("host_safety/mem_watchdog.sh"))
            .env("TERRAFORMING_BIN_DIR", &fake),
    );
    assert_eq!(o.status.code(), Some(126));
    assert!(String::from_utf8_lossy(&o.stderr).contains("ELF 가 아니다"));
}

#[test]
fn the_eta_and_thermal_launchers_pass_the_sub_command_and_keep_their_names() {
    let s = scratch();
    let (bin, _) = fake_docker(&s.0, 0);
    let node = s.0.join("node");
    std::fs::create_dir_all(node.join("events")).unwrap();
    for (rel, sub, needle) in [
        (
            "node_blackbox/mem_watchdog_eta.sh",
            "mem",
            "[bb-watchdog] start mode=dry-run",
        ),
        (
            "node_blackbox/thermal_watchdog.sh",
            "thermal",
            "[tp-watchdog] start mode=dry-run",
        ),
    ] {
        let out = s.0.join(format!("{sub}.log"));
        let envs = [
            ("BB_TP_NODE_DIR", node.to_str().unwrap()),
            ("BB_TP_PARAMS", "/nonexistent"),
            ("BB_PARAMS", "/nonexistent"),
        ];
        let child = via_launcher(rel, &["--dry-run", "@vllm", "1"], &envs, &bin, &out);
        assert!(
            wait_for(&out, needle, 100),
            "{rel}: {}",
            std::fs::read_to_string(&out).unwrap_or_default()
        );
        let raw = std::fs::read(format!("/proc/{}/cmdline", child.id())).unwrap();
        let argv: Vec<String> = raw
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect();
        assert!(
            argv[0].ends_with(rel.rsplit('/').next().unwrap()),
            "{argv:?}"
        );
        assert_eq!(argv[1], sub, "{argv:?}");
        assert_eq!(stop_with_term(child), Some(143));
    }
}

// ── the discrete-only VRAM watchdog (plan_26120817 D6''' · 라이브 미검증, fixtures only) ─────────────────────────

#[test]
fn vram_watchdog_self_test_passes_and_says_it_is_unproven_live() {
    let o = exec_gate::output(
        Command::new(env!("CARGO_BIN_EXE_blackbox_watchdog"))
            .args(["vram", "--self-test"])
            .stdin(Stdio::null()),
    );
    let text = String::from_utf8_lossy(&o.stdout);
    assert_eq!(o.status.code(), Some(0), "{text}");
    assert!(
        text.contains("정상 전량 선할당(gmu 1.0 · extensible KV) = 비발동"),
        "{text}"
    );
    assert!(text.contains("라이브 미검증"), "{text}");
    assert!(!text.contains("[FAIL]"), "{text}");
}

#[test]
fn vram_watchdog_refuses_to_arm_without_its_manifest_inputs() {
    let s = scratch();
    let write = |name: &str, text: &str| {
        let p = s.0.join(name);
        std::fs::write(&p, text).unwrap();
        p.to_str().unwrap().to_string()
    };
    let unified = write("unified.yaml", "gpu_memory_model: unified\n");
    let required = write(
        "required.yaml",
        "gpu_memory_model: discrete\nhost_safety:\n  vram_margin_mib: __REQUIRED__\n  vram_margin_source: \"underivable(x)\"\n",
    );
    let unknown = write("unknown.yaml", "gpu_memory_model: unknown\n");
    let ok = write(
        "ok.yaml",
        "gpu_memory_model: discrete\nhost_safety:\n  vram_margin_mib: 1024\n  vram_margin_source: \"fixture\"\n",
    );
    for args in [
        vec!["vram", "@vllm"],
        vec![
            "vram",
            "--manifest",
            &unified,
            "--gmu",
            "0.9",
            "--budget-source",
            "x",
            "@vllm",
        ],
        vec![
            "vram",
            "--manifest",
            &required,
            "--gmu",
            "0.9",
            "--budget-source",
            "x",
            "@vllm",
        ],
        vec![
            "vram",
            "--manifest",
            &unknown,
            "--gmu",
            "0.9",
            "--budget-source",
            "x",
            "@vllm",
        ],
        // the budget is the engine log's applied value: none, two or no source is refused
        vec!["vram", "--manifest", &ok, "--budget-source", "x", "@vllm"],
        vec![
            "vram",
            "--manifest",
            &ok,
            "--gmu",
            "0.9",
            "--budget-mib",
            "100",
            "--budget-source",
            "x",
            "@vllm",
        ],
        vec!["vram", "--manifest", &ok, "--gmu", "0.9", "@vllm"],
    ] {
        let o = exec_gate::output(
            Command::new(env!("CARGO_BIN_EXE_blackbox_watchdog"))
                .args(&args)
                .stdin(Stdio::null()),
        );
        assert_eq!(
            o.status.code(),
            Some(2),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    // a readable manifest and budget, but nvidia-smi gives no answer: the watchdog does not arm (no silent pass)
    let empty_path = s.0.join("nopath");
    std::fs::create_dir_all(&empty_path).unwrap();
    let o = exec_gate::output(
        Command::new(env!("CARGO_BIN_EXE_blackbox_watchdog"))
            .args([
                "vram",
                "--manifest",
                &ok,
                "--gmu",
                "0.9",
                "--budget-source",
                "fixture",
                "@vllm",
            ])
            .env("PATH", &empty_path)
            .stdin(Stdio::null()),
    );
    assert_eq!(
        o.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// Rule (d) end to end on a WDDM-shaped host (WSL2, 2026-12-14): nvidia-smi answers every compute process `[N/A]`, so the
/// watchdog arms on the device total, kills the `@vllm` container after the debounce streak at the ceiling, leaves a
/// serving under the ceiling alone, and refuses to arm without `vram_device_headroom_mib`.
#[test]
fn vram_watchdog_arms_device_level_where_per_process_memory_is_na() {
    use std::os::unix::fs::PermissionsExt;
    let run = |tag: &str, used_mib: u64, manifest: &str, watch_s: u64| {
        let s = scratch();
        let bin = s.0.join(format!("bin-{tag}"));
        std::fs::create_dir_all(&bin).unwrap();
        let log = s.0.join("docker.log");
        let stub = |name: &str, body: String| {
            let p = bin.join(name);
            std::fs::write(&p, body).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        stub(
            "nvidia-smi",
            format!(
                "#!/bin/sh\ncase \"$*\" in *query-gpu*) echo '0, GPU-aaaa, {used_mib}, 32607' ;; *query-compute-apps*) echo '175, GPU-aaaa, [N/A]' ;; esac\n"
            ),
        );
        stub(
            "docker",
            format!(
                "#!/bin/sh\ncase \"$1\" in ps) echo 'abc123|easy-vllm:0.34.0-cu134-x86_64-source|q8b-gmu070-serving-container' ;; kill) shift; echo \"kill $*\" >> '{}'; echo \"$*\" ;; esac\n",
                log.display()
            ),
        );
        let m = s.0.join("manifest.yaml");
        std::fs::write(&m, manifest).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_blackbox_watchdog"))
            .args([
                "vram",
                "--manifest",
                m.to_str().unwrap(),
                "--gmu",
                "0.9",
                "--budget-source",
                "fixture",
                "--interval-s",
                "1",
                "@vllm",
            ])
            .env("PATH", &bin)
            .env("VRAMWATCH_HEARTBEAT_SEC", "1")
            .env("VRAMWATCH_WDDM_NODE", "/nonexistent-wddm-node")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(watch_s);
        let mut exited = None;
        while std::time::Instant::now() < end {
            if let Some(st) = child.try_wait().unwrap() {
                exited = st.code();
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if exited.is_none() {
            child.kill().unwrap();
        }
        let o = child.wait_with_output().unwrap();
        let kills = std::fs::read_to_string(&log).unwrap_or_default();
        (
            exited,
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            kills,
        )
    };
    let with_headroom = "gpu_memory_model: discrete\nhost_safety:\n  vram_margin_mib: 1536\n  vram_margin_source: \"fixture\"\n  vram_device_headroom_mib: 1024\n  vram_device_headroom_source: \"fixture\"\n";
    // at the ceiling (32607 − 1024 = 31583): armed device-level, killed after the streak
    let (code, out, err, kills) = run("over", 31_600, with_headroom, 8);
    assert_eq!(code, None, "the watchdog keeps watching: {out}{err}");
    assert!(
        out.contains("start mode=device-level") && out.contains("attribution=device-level"),
        "{out}{err}"
    );
    assert!(out.contains("TRIP device"), "{out}");
    assert!(kills.contains("kill abc123"), "{kills}");
    // under the ceiling: armed, heartbeats, no kill
    let (code, out, _, kills) = run("under", 20_000, with_headroom, 5);
    assert_eq!(code, None, "{out}");
    assert!(out.contains("HB device") && !out.contains("TRIP"), "{out}");
    assert!(kills.is_empty(), "{kills}");
    // no headroom in the manifest: rule (d) cannot arm (exit 2), nothing killed
    let no_headroom = "gpu_memory_model: discrete\nhost_safety:\n  vram_margin_mib: 1536\n  vram_margin_source: \"fixture\"\n";
    let (code, _, err, kills) = run("nohead", 31_600, no_headroom, 5);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("vram_device_headroom_mib"), "{err}");
    assert!(kills.is_empty(), "{kills}");
}

/// Rule (d) where the WDDM node exists but nvidia-smi lists NO compute process (WSL2, 2026-12-14 GMU ladder: cell 0.88
/// stage 2 armed rule (b) on an empty list and read serving=0 — no protection). The node decides: device-level, trips at
/// the ceiling; without the node the same empty list does not arm device-level.
#[test]
fn vram_watchdog_arms_device_level_on_a_wddm_node_even_with_an_empty_process_list() {
    use std::os::unix::fs::PermissionsExt;
    let run = |tag: &str, wddm_node: &Path, watch_s: u64| {
        let s = scratch();
        let bin = s.0.join(format!("bin-{tag}"));
        std::fs::create_dir_all(&bin).unwrap();
        let log = s.0.join("docker.log");
        let stub = |name: &str, body: String| {
            let p = bin.join(name);
            std::fs::write(&p, body).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        stub(
            "nvidia-smi",
            "#!/bin/sh\ncase \"$*\" in *query-gpu*) echo '0, GPU-aaaa, 31600, 32607' ;; *query-compute-apps*) : ;; esac\n".into(),
        );
        stub(
            "docker",
            format!(
                "#!/bin/sh\ncase \"$1\" in ps) echo 'abc123|easy-vllm:0.34.0-cu134-x86_64-source|q8b-gmu088-serving-container' ;; kill) shift; echo \"kill $*\" >> '{}'; echo \"$*\" ;; esac\n",
                log.display()
            ),
        );
        let m = s.0.join("manifest.yaml");
        std::fs::write(&m, "gpu_memory_model: discrete\nhost_safety:\n  vram_margin_mib: 1536\n  vram_margin_source: \"fixture\"\n  vram_device_headroom_mib: 1024\n  vram_device_headroom_source: \"fixture\"\n").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_blackbox_watchdog"))
            .args([
                "vram",
                "--manifest",
                m.to_str().unwrap(),
                "--gmu",
                "0.88",
                "--budget-source",
                "fixture",
                "--interval-s",
                "1",
                "q8b-gmu",
            ])
            .env("PATH", &bin)
            .env("VRAMWATCH_HEARTBEAT_SEC", "1")
            .env("VRAMWATCH_WDDM_NODE", wddm_node)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(watch_s));
        let _ = child.kill();
        let o = child.wait_with_output().unwrap();
        (
            String::from_utf8_lossy(&o.stdout).into_owned(),
            std::fs::read_to_string(&log).unwrap_or_default(),
        )
    };
    let s = scratch();
    let node = s.0.join("dxg");
    std::fs::write(&node, "").unwrap();
    let (out, kills) = run("wddm", &node, 7);
    assert!(
        out.contains("start mode=device-level") && out.contains("accounting_basis=wddm-node"),
        "{out}"
    );
    assert!(out.contains("TRIP device"), "{out}");
    assert!(kills.contains("kill abc123"), "{kills}");
    // no WDDM node: an empty list is not evidence of a WDDM host, so rule (d) does not arm
    let (out, _) = run("plain", &s.0.join("absent-node"), 3);
    assert!(!out.contains("mode=device-level"), "{out}");
}

// ── per-model attribution replay (plan_26120919 B1·B3 · provenance=injected) ─────────────────────────────────────

fn share(label: &str, container: &str, share_mib: i64, port: u16) -> terraforming_runtime::serve_shares::Share {
    terraforming_runtime::serve_shares::Share {
        label: label.into(),
        container: container.into(),
        weights_mib: share_mib - 6144,
        weights_source: "formula:config".into(),
        kv_mib: 0,
        host_side_mib: 6144,
        host_side_source: "measured:testlog_26110118".into(),
        port: Some(port),
        mem_total_mib: 124_608,
        mem_floor_mib: 10_240,
        mem_floor_source: "declared:manifest/test".into(),
        expires_epoch: 2_000_000_000,
    }
}

fn node_with_shares(dir: &Path, shares: &[terraforming_runtime::serve_shares::Share]) {
    let sd = dir.join(terraforming_runtime::serve_shares::SHARES_DIR);
    std::fs::create_dir_all(&sd).unwrap();
    for s in shares {
        std::fs::write(
            sd.join(format!("{}.env", s.label)),
            s.render("2026-12-09T00:00:00Z"),
        )
        .unwrap();
    }
}

fn rows3() -> Vec<daemon::Target> {
    daemon::parse_target_rows(
        &[
            format!("{}|easy-vllm:0.35.0|vllm-qwen", "a".repeat(64)),
            format!("{}|easy-vllm:0.35.0|vllm-granite", "b".repeat(64)),
            format!("{}|easy-vllm:0.35.0|vllm-gptoss", "c".repeat(64)),
            format!(
                "{}|ghcr.io/vllm-project/guidellm:latest|guidellm-bench",
                "d".repeat(64)
            ),
        ]
        .join("\n"),
        "@vllm",
    )
}

/// The injected usage of a replay: (first char of the short id → MiB).
fn injected_usage(
    m: &[(char, i64)],
) -> impl FnMut(&daemon::Target) -> Result<att::Reading<i64>, String> + '_ {
    move |t| {
        m.iter()
            .find(|(c, _)| t.id.starts_with(*c))
            .map(|(_, v)| att::Reading {
                value: *v,
                source: "injected".into(),
            })
            .ok_or_else(|| "injected: none".to_string())
    }
}

#[test]
fn target_rows_keep_the_predicate_and_short_ids() {
    let rows = rows3();
    assert_eq!(rows.len(), 3, "the measurement tool is not a target");
    assert_eq!(rows[0].id, "a".repeat(12));
    assert_eq!(rows[0].full_id, "a".repeat(64));
}

#[test]
fn eta_replay_kills_only_the_attributed_model() {
    let s = scratch();
    node_with_shares(
        &s.0,
        &[
            share("qwen", "vllm-qwen", 26_624, 8001),
            share("granite", "vllm-granite", 36_864, 8002),
            share("gptoss", "vllm-gptoss", 36_864, 8003),
        ],
    );
    let mut w = eta_watch(&s.0, false);
    w.cfg.decl_path = s.0.join("serve_budget.env").to_string_lossy().into_owned();
    let rows = rows3();
    let now = 1_900_000_000;
    let usage = [('a', 20_000), ('b', 40_000), ('c', 30_000)];
    let d = w.decide("eta", &rows, now, &mut injected_usage(&usage));
    assert_eq!(d.attribution, Attribution::Resolved);
    assert_eq!(d.kill, vec!["b".repeat(12)]);
    let mut calls = Vec::new();
    assert_eq!(
        w.fire(9000, 20000, "eta", 3, &d, &mut |ids| {
            calls.push(ids.to_vec());
            (0, String::new())
        }),
        0
    );
    assert_eq!(calls, vec![vec!["b".repeat(12)]], "only the culprit is killed");
    let ev = events(&s.0);
    assert!(
        ev.contains("\"attribution\":\"resolved\"") && ev.contains("\"models\":[\"granite\"]"),
        "{ev}"
    );
    assert!(
        ev.contains("\"source\":\"injected\""),
        "replay rows carry provenance=injected: {ev}"
    );
    assert!(ev.contains("\"kill_reason\":\"memory_kill\""), "{ev}");
    for line in ev.lines() {
        agent_runtime_support::serde_json::from_str::<agent_runtime_support::serde_json::Value>(line)
            .unwrap_or_else(|e| panic!("{e}: {line}"));
    }

    // the share of one model expired → unresolved → all three, loudly
    std::fs::remove_file(s.0.join("events.jsonl")).unwrap();
    let mut old = share("gptoss", "vllm-gptoss", 36_864, 8003);
    old.expires_epoch = now - 1;
    node_with_shares(&s.0, &[old]);
    let d = w.decide("eta", &rows, now, &mut injected_usage(&usage));
    assert_eq!((d.attribution, d.kill.len()), (Attribution::Unresolved, 3));
    assert!(d.reason.contains("gptoss.env: expired"), "{}", d.reason);
    w.fire(9000, 20000, "eta", 3, &d, &mut |_| (0, String::new()));
    let ev = events(&s.0);
    assert!(
        ev.contains("\"attribution\":\"unresolved\"") && ev.contains("expired"),
        "{ev}"
    );

    // the hard floor does not attribute
    let d = w.decide("hard_floor", &rows, now, &mut |_| {
        panic!("the hard floor reads no usage")
    });
    assert_eq!((d.attribution, d.kill.len()), (Attribution::NotApplied, 3));
}

#[test]
fn thermal_replay_records_a_thermal_kill_with_its_threshold_source() {
    let s = scratch();
    node_with_shares(
        &s.0,
        &[
            share("qwen", "vllm-qwen", 26_624, 8001),
            share("granite", "vllm-granite", 36_864, 8002),
            share("gptoss", "vllm-gptoss", 40_960, 8003),
        ],
    );
    let mut w = thermal_watch(&s.0, false);
    w.cfg.node_dir = s.0.to_string_lossy().into_owned();
    let rows = rows3();
    // gptoss has the largest share but is idle: granite (loaded, larger than qwen) is the one
    let mut load =
        |sh: &terraforming_runtime::serve_shares::Share| -> Result<att::Reading<i64>, String> {
            let v = match sh.label.as_str() {
                "qwen" => 1,
                "granite" => 3,
                _ => 0,
            };
            Ok(att::Reading {
                value: v,
                source: "injected".into(),
            })
        };
    let d = w.decide(&rows, 1_900_000_000, &mut load);
    assert_eq!(
        (d.attribution, d.kill.clone()),
        (Attribution::Resolved, vec!["b".repeat(12)])
    );
    let mut calls = Vec::new();
    w.fire(
        "soc_hard_ceiling",
        "soc=99C",
        "\"soc_temp_c\":99",
        99,
        &d,
        &mut |ids| {
            calls.push(ids.to_vec());
            (0, String::new())
        },
    );
    assert_eq!(calls, vec![vec!["b".repeat(12)]]);
    let ev = events(&s.0);
    let kill: agent_runtime_support::serde_json::Value = agent_runtime_support::serde_json::from_str(
        ev.lines()
            .find(|l| l.contains("\"kind\":\"thermal_kill\""))
            .expect("a thermal_kill event"),
    )
    .unwrap();
    assert_eq!(kill["kill_reason"], "thermal_kill");
    assert_eq!(kill["soc_c"], 99);
    assert_eq!(kill["model"], "granite");
    assert_eq!(kill["threshold_key"], "soc_hard_c");
    assert_eq!(kill["threshold"], blackbox_thermal_default("soc_hard_c"));
    assert!(
        kill["threshold_source"]
            .as_str()
            .unwrap()
            .starts_with("builtin:calibrated:2026-09-09"),
        "{kill}"
    );
    assert!(
        ev.contains("\"kind\":\"thermal_kill_ack\""),
        "the acknowledgement classify_cell reads stays"
    );
    // a threshold the parameter file set names the file
    let mut w2 = thermal_watch(&s.0, false);
    w2.loaded = tw::load_params(&[("BB_TP_SOC_HARD_C".into(), "98".into())]);
    w2.loaded.source = "/etc/easy-vllm/thermal_params.env".into();
    assert_eq!(
        w2.loaded.threshold_source("soc_hard_ceiling"),
        "params_file:/etc/easy-vllm/thermal_params.env#BB_TP_SOC_HARD_C"
    );
    // a failed kill writes no thermal_kill
    std::fs::remove_file(s.0.join("events.jsonl")).unwrap();
    w.fire(
        "soc_hard_ceiling",
        "soc=99C",
        "\"soc_temp_c\":99",
        99,
        &d,
        &mut |_| (1, "no\n".into()),
    );
    assert!(!events(&s.0).contains("\"kind\":\"thermal_kill\""));
}

fn blackbox_thermal_default(k: &str) -> i64 {
    terraforming_runtime::blackbox_thermal::default_int(k).unwrap()
}

/// plan_26120919 B4: the hard SoC threshold has one built-in value (blackbox_thermal::DEFAULTS). No source file under
/// src/ writes another default for it (the caller contracts' `--set soc_hard_c=95` overrides live under checks/).
#[test]
fn soc_hard_threshold_has_one_source() {
    assert_eq!(blackbox_thermal_default("soc_hard_c"), 99, "calibrated 2026-09-09");
    let mut files = Vec::new();
    let mut stack = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                files.push(p);
            }
        }
    }
    let mut defs = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        for (i, line) in text.lines().enumerate() {
            let l = line.replace(' ', "");
            let numeric_after = |pat: &str| {
                l.match_indices(pat).any(|(at, _)| {
                    l[at + pat.len()..]
                        .trim_start_matches('"')
                        .starts_with(|c: char| c.is_ascii_digit())
                })
            };
            if numeric_after("(\"soc_hard_c\",")
                || numeric_after("\"BB_TP_SOC_HARD_C\",")
                || numeric_after("soc_hard_c=\"")
            {
                defs.push(format!("{}:{}", f.display(), i + 1));
            }
        }
    }
    assert_eq!(defs.len(), 1, "exactly the DEFAULTS row: {defs:?}");
    assert!(defs[0].contains("blackbox_thermal.rs"), "{defs:?}");
}
