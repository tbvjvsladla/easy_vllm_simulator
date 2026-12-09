//! Contract checks of `budget_renew_loop.sh` (the launcher of `blackbox_session renew-loop`): the resident sidecar that
//! keeps a serving's budget declaration alive. They replace the shell's own `--self-test`.
//!
//! The command line and the immediate exits are observed through the launcher with a fake `docker` on `PATH`; the loop's
//! turns (renew, wait, probe again) run through the library with a scripted world, so no case waits for the 60-second
//! interval floor, reads the clock (every instant is given) or starts a process. Scratch names are the process id and
//! a counter.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use terraforming_runtime::renew_loop::{self, Alive, Cfg, Env, Target};

#[path = "exec_gate.rs"]
mod exec_gate;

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
        let p = std::env::temp_dir().join(format!("tn-renewloop-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    Scratch(std::fs::canonicalize(&p).unwrap())
}

/// 2026-01-01T00:00:00Z and the instant used by every renewal in these cases.
const NOW: &str = "2026-01-01T00:00:00Z";
const NOW_EPOCH: i64 = 1_767_225_600;

fn node_dir(s: &Scratch) -> PathBuf {
    s.0.join("node")
}

fn declare(s: &Scratch, label: &str, expires: i64) {
    let dir = node_dir(s);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("serve_budget.env"),
        format!(
            "floor_mib={}\nexpires_epoch={expires}\nlabel={label}\n",
            91030
        ),
    )
    .unwrap();
}

fn budget(s: &Scratch) -> String {
    std::fs::read_to_string(node_dir(s).join("serve_budget.env")).unwrap()
}

fn expires(s: &Scratch) -> i64 {
    budget(s)
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix("expires_epoch="))
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

fn renewals(s: &Scratch) -> usize {
    budget(s)
        .lines()
        .filter(|l| l.starts_with("# 갱신 "))
        .count()
}

/// A `docker` stub answering `answer` (stdout) and exiting `rc`; with `log`, it records its parent's command line.
fn docker_stub(dir: &Path, answer: &str, rc: i32, log: Option<&Path>) {
    std::fs::create_dir_all(dir).unwrap();
    let record = log.map_or(String::new(), |l| {
        format!("tr '\\0' ' ' < /proc/$PPID/cmdline > '{}'\n", l.display())
    });
    let body = format!("#!/bin/sh\n{record}printf '%s' '{answer}'\nexit {rc}\n");
    exec_gate::write_exec(&dir.join("docker"), &body);
}

fn bin_dir() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_blackbox_session"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// A launcher (relative to the skill's `scripts/`) where this checkout holds it: the blackbox and host-safety launchers sit
/// under their source on the main and under the sub install placement on a sub (`role_contract::repo_input::placed`).
fn launcher_path(launcher: &str) -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    role_contract::repo_input::placed(&repo, &format!(".claude/skills/terraforming_node/scripts/{launcher}"))
        .unwrap_or_else(|| panic!("{launcher}: not in this checkout"))
}

fn launcher() -> PathBuf {
    launcher_path("node_blackbox/budget_renew_loop.sh")
}

/// The launcher, started with only the stub directory on `PATH` (plus `/bin` for the stub's shell).
fn run(stub: &Path, args: &[&str]) -> Output {
    exec_gate::output(
        Command::new("bash")
            .arg(launcher())
            .args(args)
            .env_clear()
            .env("PATH", format!("{}:/bin:/usr/bin", stub.display()))
            .env("TERRAFORMING_BIN_DIR", bin_dir()),
    )
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn nd(s: &Scratch) -> String {
    node_dir(s).display().to_string()
}

// ── the immediate exits, through the launcher ────────────────────────────────────────────────────────────────────────

#[test]
fn a_gone_container_ends_the_loop_without_renewing_and_says_why() {
    let s = scratch();
    declare(&s, "model-a", NOW_EPOCH + 1000);
    docker_stub(&s.0.join("bin"), "", 0, None);
    let before = budget(&s);
    let o = run(
        &s.0.join("bin"),
        &[
            "--node-dir",
            &nd(&s),
            "--container",
            "ghost",
            "--ttl-s",
            "600",
            "--interval-s",
            "60",
            "--now",
            NOW,
        ],
    );
    assert_eq!(code(&o), 0, "{}{}", out(&o), err(&o));
    assert!(
        out(&o).contains("종료 — 컨테이너 부재(ghost)"),
        "{}",
        out(&o)
    );
    assert!(
        out(&o).contains("label=model-a"),
        "the label of the declaration is pinned at start: {}",
        out(&o)
    );
    assert_eq!(budget(&s), before, "no renewal once the serving is gone");
}

#[test]
fn a_gone_process_group_ends_the_loop_without_renewing() {
    let s = scratch();
    declare(&s, "model-a", NOW_EPOCH + 1000);
    docker_stub(&s.0.join("bin"), "", 0, None);
    let before = budget(&s);
    let o = run(
        &s.0.join("bin"),
        &[
            "--node-dir",
            &nd(&s),
            "--pgid",
            "999999999",
            "--starttime",
            "5",
            "--ttl-s",
            "600",
            "--now",
            NOW,
        ],
    );
    assert_eq!(code(&o), 0, "{}{}", out(&o), err(&o));
    assert!(
        out(&o).contains("표적 프로세스그룹 종료(target=pgid:999999999"),
        "{}",
        out(&o)
    );
    assert!(
        out(&o).contains("target=pgid:999999999 starttime=5"),
        "{}",
        out(&o)
    );
    assert_eq!(budget(&s), before);
}

#[test]
fn once_renews_a_live_declaration_and_pushes_the_expiry() {
    let s = scratch();
    declare(&s, "model-a", NOW_EPOCH + 1000);
    docker_stub(&s.0.join("bin"), "", 0, None);
    let o = run(
        &s.0.join("bin"),
        &[
            "--node-dir",
            &nd(&s),
            "--container",
            "c",
            "--ttl-s",
            "600",
            "--once",
            "--now",
            NOW,
        ],
    );
    assert_eq!(code(&o), 0, "{}{}", out(&o), err(&o));
    assert!(out(&o).contains("[budget-renew] 선언 갱신:"), "{}", out(&o));
    assert!(out(&o).contains("--once 완료."), "{}", out(&o));
    assert_eq!(expires(&s), NOW_EPOCH + 600);
    assert_eq!(renewals(&s), 1);
}

#[test]
fn a_refused_renewal_is_loud_and_an_expired_declaration_is_not_revived() {
    let s = scratch();
    docker_stub(&s.0.join("bin"), "", 0, None);
    let no_decl = run(
        &s.0.join("bin"),
        &[
            "--node-dir",
            &nd(&s),
            "--container",
            "c",
            "--ttl-s",
            "600",
            "--once",
            "--now",
            NOW,
        ],
    );
    assert_eq!(code(&no_decl), 5, "{}{}", out(&no_decl), err(&no_decl));
    assert!(
        err(&no_decl).contains("renew-budget 거부"),
        "{}",
        err(&no_decl)
    );

    declare(&s, "model-a", NOW_EPOCH - 1);
    let before = budget(&s);
    let expired = run(
        &s.0.join("bin"),
        &[
            "--node-dir",
            &nd(&s),
            "--container",
            "c",
            "--ttl-s",
            "600",
            "--once",
            "--now",
            NOW,
        ],
    );
    assert_eq!(code(&expired), 5, "{}{}", out(&expired), err(&expired));
    assert!(
        err(&expired).contains("이미 만료된 선언은 갱신하지 않는다"),
        "{}",
        err(&expired)
    );
    assert_eq!(
        budget(&s),
        before,
        "an expired declaration is left as it was"
    );
}

#[test]
fn a_superseded_declaration_ends_the_loop_with_exit_zero() {
    let s = scratch();
    // The loop pins model-a at start; the declaration then carries another label (a co-resident model stacked on it).
    declare(&s, "model-a", NOW_EPOCH + 1000);
    let cfg = Cfg {
        node_dir: nd(&s),
        target: Target::Container("c".into()),
        ttl_s: 600,
        interval_s: 60,
        once: false,
        share_label: None,
    };
    let mut env = Scripted::new(vec![Alive::Yes, Alive::Yes, Alive::Yes]);
    let dir = node_dir(&s);
    env.on_sleep = Some(Box::new(move || {
        let path = dir.join("serve_budget.env");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("label=model-a", "label=model-b");
        std::fs::write(path, text).unwrap();
    }));
    assert_eq!(renew_loop::run(&cfg, &mut env), 0);
    assert_eq!(
        env.sleeps,
        vec![60],
        "one renewal, one wait, then the label changed and the second renewal ended the loop"
    );
    assert_eq!(renewals(&s), 1, "the superseded declaration is not renewed");
}

#[test]
fn a_container_that_cannot_be_read_is_not_absent() {
    let s = scratch();
    let docker = s.0.join("bin/docker");
    docker_stub(&s.0.join("bin"), "abc123", 0, None);
    assert_eq!(renew_loop::container_running_via(&docker, "c"), Alive::Yes);
    docker_stub(&s.0.join("bin"), "", 0, None);
    assert!(
        matches!(
            renew_loop::container_running_via(&docker, "c"),
            Alive::Gone(_)
        ),
        "an empty answer is absence"
    );
    docker_stub(&s.0.join("bin"), "daemon down", 1, None);
    assert!(
        matches!(renew_loop::container_running_via(&docker, "c"), Alive::Unknown(w) if w.contains("rc=1") && w.contains("daemon down")),
        "a failing query is undecidable, never absence"
    );
    assert!(
        matches!(
            renew_loop::container_running_via(&s.0.join("no-docker"), "c"),
            Alive::Unknown(_)
        ),
        "no client is undecidable too"
    );
}

// ── the loop's turns, through the library ────────────────────────────────────────────────────────────────────────────

struct Scripted {
    alive: Vec<Alive>,
    sleeps: Vec<i64>,
    on_sleep: Option<Box<dyn FnMut()>>,
}

impl Scripted {
    fn new(alive: Vec<Alive>) -> Scripted {
        Scripted {
            alive,
            sleeps: Vec::new(),
            on_sleep: None,
        }
    }
}

impl Env for Scripted {
    fn alive(&mut self, _: &Target) -> Alive {
        if self.alive.is_empty() {
            Alive::Gone("script ended".into())
        } else {
            self.alive.remove(0)
        }
    }
    fn now(&mut self) -> String {
        NOW.to_string()
    }
    fn sleep(&mut self, secs: i64) {
        self.sleeps.push(secs);
        if let Some(f) = self.on_sleep.as_mut() {
            f();
        }
    }
}

#[test]
fn an_undecidable_probe_keeps_renewing_and_a_gone_one_stops() {
    let s = scratch();
    declare(&s, "model-a", NOW_EPOCH + 1000);
    let cfg = Cfg {
        node_dir: nd(&s),
        target: Target::Container("c".into()),
        ttl_s: 600,
        interval_s: 120,
        once: false,
        share_label: None,
    };
    let mut env = Scripted::new(vec![
        Alive::Unknown("docker down".into()),
        Alive::Yes,
        Alive::Gone("x".into()),
    ]);
    assert_eq!(renew_loop::run(&cfg, &mut env), 0);
    assert_eq!(
        env.sleeps,
        vec![120, 120],
        "one wait of the interval after each renewal"
    );
    assert_eq!(
        renewals(&s),
        2,
        "the unreadable turn renewed too; the gone turn did not"
    );
    assert_eq!(expires(&s), NOW_EPOCH + 600);
}

#[test]
fn a_failed_renewal_ends_the_loop_with_exit_five() {
    let s = scratch();
    let cfg = Cfg {
        node_dir: nd(&s),
        target: Target::Container("c".into()),
        ttl_s: 600,
        interval_s: 60,
        once: false,
        share_label: None,
    };
    let mut env = Scripted::new(vec![Alive::Yes, Alive::Yes]);
    assert_eq!(
        renew_loop::run(&cfg, &mut env),
        5,
        "no declaration to renew"
    );
    assert!(env.sleeps.is_empty());
}

#[test]
fn the_interval_is_floored_capped_and_defaults_to_a_quarter_of_the_ttl() {
    assert_eq!(renew_loop::clamp_interval(7200, None), (1800, false));
    assert_eq!(renew_loop::clamp_interval(7200, Some(1)), (60, false));
    assert_eq!(renew_loop::clamp_interval(7200, Some(99999)), (3600, true));
    assert_eq!(
        renew_loop::clamp_interval(100, Some(60)),
        (50, true),
        "a short TTL caps below the floor"
    );
}

#[test]
fn the_start_line_shows_the_resolved_interval() {
    let s = scratch();
    docker_stub(&s.0.join("bin"), "", 0, None);
    for (args, want) in [
        (vec!["--ttl-s", "7200", "--interval-s", "1"], "interval=60s"),
        (
            vec!["--ttl-s", "7200", "--interval-s", "99999"],
            "interval=3600s",
        ),
        (vec!["--ttl-s", "7200"], "interval=1800s"),
    ] {
        let mut all = vec![
            "--node-dir",
            "/nonexistent-node-dir",
            "--container",
            "ghost",
        ];
        all.extend(args);
        let o = run(&s.0.join("bin"), &all);
        assert!(out(&o).contains(want), "{want}: {}", out(&o));
    }
}

// ── the command line ─────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn bad_target_options_are_usage_errors() {
    let s = scratch();
    docker_stub(&s.0.join("bin"), "", 0, None);
    let n = nd(&s);
    let cases: Vec<(&str, Vec<&str>)> = vec![
        ("no node dir", vec!["--container", "c"]),
        ("no target", vec!["--node-dir", &n]),
        (
            "container with pgid",
            vec![
                "--node-dir",
                &n,
                "--container",
                "c",
                "--pgid",
                "12345",
                "--starttime",
                "5",
            ],
        ),
        ("a flag without its value", vec!["--node-dir", &n, "--pgid"]),
        (
            "pgid without starttime",
            vec!["--node-dir", &n, "--pgid", "12345"],
        ),
        (
            "starttime alone",
            vec!["--node-dir", &n, "--starttime", "5"],
        ),
        (
            "pgid not an integer",
            vec!["--node-dir", &n, "--pgid", "x;id", "--starttime", "5"],
        ),
        (
            "pgid 1",
            vec!["--node-dir", &n, "--pgid", "1", "--starttime", "5"],
        ),
        (
            "starttime with a leading zero",
            vec!["--node-dir", &n, "--pgid", "12345", "--starttime", "05"],
        ),
        (
            "ttl not an integer",
            vec!["--node-dir", &n, "--container", "c", "--ttl-s", "x"],
        ),
        (
            "ttl zero",
            vec!["--node-dir", &n, "--container", "c", "--ttl-s", "0"],
        ),
        (
            "interval not an integer",
            vec!["--node-dir", &n, "--container", "c", "--interval-s", "-5"],
        ),
    ];
    for (name, args) in cases {
        let o = run(&s.0.join("bin"), &args);
        assert_eq!(code(&o), 2, "{name}: {}{}", out(&o), err(&o));
    }
    let help = run(&s.0.join("bin"), &["--help"]);
    assert_eq!(code(&help), 0);
    assert!(
        out(&help).contains("--pgid") && out(&help).contains("--once"),
        "{}",
        out(&help)
    );
}

#[test]
fn the_process_carries_the_launcher_name_in_its_argv() {
    let s = scratch();
    let log = s.0.join("parent.cmdline");
    docker_stub(&s.0.join("bin"), "", 0, Some(&log));
    let o = run(
        &s.0.join("bin"),
        &[
            "--node-dir",
            &nd(&s),
            "--container",
            "ghost",
            "--ttl-s",
            "600",
            "--now",
            NOW,
        ],
    );
    assert_eq!(code(&o), 0, "{}{}", out(&o), err(&o));
    let argv = std::fs::read_to_string(&log).unwrap();
    let mut words = argv.split_whitespace();
    let first = words.next().unwrap();
    assert!(
        first.ends_with("/budget_renew_loop.sh"),
        "argv[0] is the launcher path (a teardown finds the loop by it): {argv}"
    );
    assert_eq!(words.next(), Some("renew-loop"), "{argv}");
}

#[test]
fn a_missing_executable_is_an_explicit_error_not_a_silent_start() {
    let s = scratch();
    let o = exec_gate::output(
        Command::new("bash")
            .arg(launcher())
            .arg("--help")
            .env_clear()
            .env("PATH", "/bin:/usr/bin")
            .env("TERRAFORMING_BIN_DIR", s.0.join("no-such-dir")),
    );
    assert_eq!(code(&o), 127);
    assert!(err(&o).contains("Rust 실행파일이 없다"), "{}", err(&o));
}

// ── process-group identity from /proc ────────────────────────────────────────────────────────────────────────────────

/// `/proc/<pid>/stat` as the kernel writes it: the fields after the command name run state, ppid, pgrp, session, …,
/// start time at the 20th of them.
fn stat(proc_root: &Path, pid: u32, comm: &str, state: &str, pgrp: u32, start: u64) {
    let dir = proc_root.join(pid.to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let mut tail = vec![
        state.to_string(),
        "1".into(),
        pgrp.to_string(),
        pgrp.to_string(),
    ];
    tail.extend((0..15).map(|_| "0".to_string()));
    tail.push(start.to_string());
    tail.extend((0..5).map(|_| "0".to_string()));
    std::fs::write(
        dir.join("stat"),
        format!("{pid} ({comm}) {}\n", tail.join(" ")),
    )
    .unwrap();
}

#[test]
fn process_group_identity_is_read_from_the_leader_only() {
    let s = scratch();
    let p = &s.0;
    stat(p, 4000, "serve (x) y", "S", 4000, 777);
    assert_eq!(
        renew_loop::pgid_running(p, "4000", "777"),
        Ok(()),
        "a comm with blanks and parentheses is counted from the last ')'"
    );
    let moved = renew_loop::pgid_running(p, "4000", "778").unwrap_err();
    assert!(moved.contains("PID 재사용"), "{moved}");
    stat(p, 4001, "worker", "S", 4000, 800);
    let not_leader = renew_loop::pgid_running(p, "4001", "800").unwrap_err();
    assert!(not_leader.contains("그룹 리더가 아니다"), "{not_leader}");
    let absent = renew_loop::pgid_running(p, "4999", "1").unwrap_err();
    assert!(absent.contains("부재"), "{absent}");
}

#[test]
fn a_zombie_leader_is_alive_while_a_group_member_is() {
    let s = scratch();
    let p = &s.0;
    stat(p, 5000, "serve", "Z", 5000, 900);
    let dead = renew_loop::pgid_running(p, "5000", "900").unwrap_err();
    assert!(dead.contains("좀비"), "{dead}");
    stat(p, 5001, "worker", "Z", 5000, 901);
    assert!(
        renew_loop::pgid_running(p, "5000", "900").is_err(),
        "a zombie member does not count"
    );
    stat(p, 5002, "worker", "R", 5000, 902);
    assert_eq!(renew_loop::pgid_running(p, "5000", "900"), Ok(()));
}

// ── the per-model share (plan_26120919 B2) ───────────────────────────────────────────────────────────────────────────

fn write_share(s: &Scratch, label: &str, expires: i64) {
    let share = terraforming_runtime::serve_shares::Share {
        label: label.into(),
        container: format!("c-{label}"),
        weights_mib: 8192,
        weights_source: "formula:config".into(),
        kv_mib: 12288,
        host_side_mib: terraforming_runtime::serve_shares::HOST_SIDE_MIB,
        host_side_source: terraforming_runtime::serve_shares::HOST_SIDE_SOURCE.into(),
        port: Some(8001),
        mem_total_mib: 124_608,
        mem_floor_mib: 10_240,
        mem_floor_source: "declared:manifest/test".into(),
        expires_epoch: expires,
    };
    let dir = node_dir(s).join("serve_shares");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{label}.env")), share.render(NOW)).unwrap();
}

fn share_expires(s: &Scratch, label: &str) -> i64 {
    let text = std::fs::read_to_string(node_dir(s).join(format!("serve_shares/{label}.env"))).unwrap();
    terraforming_runtime::serve_shares::Share::parse(&text)
        .unwrap()
        .expires_epoch
}

#[test]
fn the_share_is_renewed_with_the_declaration_and_outlives_a_superseded_one() {
    let s = scratch();
    declare(&s, "model-a", NOW_EPOCH + 1000);
    write_share(&s, "model-a", NOW_EPOCH + 1000);
    let cfg = Cfg {
        node_dir: nd(&s),
        target: Target::Container("c-model-a".into()),
        ttl_s: 600,
        interval_s: 60,
        once: false,
        share_label: Some("model-a".into()),
    };
    // turn 1 renews both; the sleep stacks another model's declaration; turns 2 and 3 renew only the share; then gone
    let mut env = Scripted::new(vec![Alive::Yes, Alive::Yes, Alive::Yes]);
    let dir = node_dir(&s);
    env.on_sleep = Some(Box::new(move || {
        let path = dir.join("serve_budget.env");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("label=model-a", "label=model-b");
        std::fs::write(path, text).unwrap();
    }));
    assert_eq!(renew_loop::run(&cfg, &mut env), 0);
    assert_eq!(env.sleeps, vec![60, 60, 60], "the loop kept renewing the share after the supersede");
    assert_eq!(renewals(&s), 1, "the superseded node declaration is not renewed");
    assert_eq!(share_expires(&s, "model-a"), NOW_EPOCH + 600, "the share was pushed to now + ttl");
}

#[test]
fn an_expired_share_ends_the_loop_with_exit_five_and_is_not_revived() {
    let s = scratch();
    declare(&s, "model-a", NOW_EPOCH + 1000);
    write_share(&s, "model-a", NOW_EPOCH - 1);
    let cfg = Cfg {
        node_dir: nd(&s),
        target: Target::Container("c-model-a".into()),
        ttl_s: 600,
        interval_s: 60,
        once: false,
        share_label: Some("model-a".into()),
    };
    let mut env = Scripted::new(vec![Alive::Yes]);
    assert_eq!(renew_loop::run(&cfg, &mut env), 5);
    assert_eq!(share_expires(&s, "model-a"), NOW_EPOCH - 1, "an expired share stays expired");
    // a missing share is refused the same way
    let t = scratch();
    declare(&t, "model-a", NOW_EPOCH + 1000);
    let cfg = Cfg { node_dir: nd(&t), ..cfg };
    assert_eq!(renew_loop::run(&cfg, &mut Scripted::new(vec![Alive::Yes])), 5);
}

#[test]
fn the_launcher_passes_the_share_label() {
    let s = scratch();
    declare(&s, "model-a", NOW_EPOCH + 1000);
    write_share(&s, "model-a", NOW_EPOCH + 1000);
    docker_stub(&s.0.join("bin"), "", 0, None);
    let o = run(
        &s.0.join("bin"),
        &["--node-dir", &nd(&s), "--container", "c-model-a", "--ttl-s", "600", "--once", "--now", NOW, "--share-label", "model-a"],
    );
    assert_eq!(code(&o), 0, "{}{}", out(&o), err(&o));
    assert_eq!(share_expires(&s, "model-a"), NOW_EPOCH + 600);
}
