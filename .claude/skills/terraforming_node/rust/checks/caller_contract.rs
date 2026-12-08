//! What the shell scripts and the other packages read from the terraforming bins (evs-rust-261122 c3-contract-retire):
//! exit codes, the stdout records they parse, the files they write. The bins run through their launchers or as the
//! installed units run them, in scratch directories, with a `PATH` that holds only the tools a check lists (no docker,
//! no systemctl, no network, no GPU).

use agent_runtime_support::serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use terraforming_runtime::agent_control::pyhelp::load_wire;

/// `.claude/skills/terraforming_node` (this crate is its `rust/`).
fn skill() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap()
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound && !std::thread::panicking() {
                panic!("removing {:?}: {e}", self.0);
            }
        }
    }
}

fn scratch(tag: &str) -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("tn-caller-{tag}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    Scratch(std::fs::canonicalize(&p).unwrap())
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn json(body: &str) -> Value {
    load_wire(body).unwrap_or_else(|e| panic!("not JSON ({e:?}): {body}"))
}

fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
    match v {
        Value::Object(d) => d
            .get(key)
            .unwrap_or_else(|| panic!("key {key:?} missing in {v:?}")),
        other => panic!("not an object: {other:?}"),
    }
}

fn strings(items: &[&str]) -> Value {
    Value::Array(items.iter().copied().map(Value::from).collect())
}

fn bin_dir() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_relay"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// `bash scripts/<launcher> <args>` with the launcher pointed at this build's executables, stdin closed.
fn launch_in(cwd: &Path, launcher: &str, args: &[&str]) -> Output {
    launch_command(cwd, launcher, args, None)
}

/// `launch_in` whose child runs with `PATH` = `tools` alone.
fn launch_on_path(cwd: &Path, launcher: &str, args: &[&str], tools: &Path) -> Output {
    launch_command(cwd, launcher, args, Some(tools))
}

fn launch_command(cwd: &Path, launcher: &str, args: &[&str], tools: Option<&Path>) -> Output {
    let mut c = Command::new(on_path("bash"));
    c.arg(skill().join("scripts").join(launcher))
        .args(args)
        .env("TERRAFORMING_BIN_DIR", bin_dir())
        .env_remove("TERRAFORMING_OWNER_PATH")
        .current_dir(cwd)
        .stdin(Stdio::null());
    if let Some(dir) = tools {
        c.env("PATH", dir);
    }
    c.output().unwrap()
}

/// The first `name` on this process's `PATH`.
fn on_path(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{name} on PATH"))
}

/// An executable at `to`, made by `install -m 0755` (a file this process wrote and runs at once can still be open for
/// writing in a child another check thread forks: ETXTBSY).
fn install_exec(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    let st = Command::new(on_path("install"))
        .arg("-m")
        .arg("0755")
        .arg(from)
        .arg(to)
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(st.success(), "install {from:?} {to:?}");
}

fn install_script(to: &Path, body: &str) {
    let source = to.with_file_name(format!(
        ".{}.source",
        to.file_name().unwrap().to_str().unwrap()
    ));
    write(&source, body);
    install_exec(&source, to);
}

/// Every node's `events/*.jsonl` lines, parsed.
fn node_events(node: &Path) -> Vec<Value> {
    let mut events = Vec::new();
    for e in std::fs::read_dir(node.join("events")).unwrap() {
        let path = e.unwrap().path();
        if path.extension().is_some_and(|x| x == "jsonl") {
            for line in std::fs::read_to_string(&path)
                .unwrap()
                .lines()
                .filter(|l| !l.trim().is_empty())
            {
                events.push(json(line));
            }
        }
    }
    events
}

/// The `"label": *"…"` sed of budget_renew_loop.sh (label charset `[A-Za-z0-9._-]{1,64}`).
fn sed_label(out: &str) -> Option<String> {
    out.lines().find_map(|l| {
        let rest = l[l.find("\"label\":")? + 8..].trim_start_matches(' ');
        let v: String = rest
            .strip_prefix('"')?
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            .collect();
        (rest[1 + v.len()..].starts_with('"') && (1..=64).contains(&v.len())).then_some(v)
    })
}

/// `declare-budget` asks `systemctl show easy-vllm-memwatch.service` for the watchdog's trip threshold. The child's `PATH`
/// is a directory of the test holding a stand-in `systemctl` and nothing else, so no host unit is asked.
fn fake_systemctl(dir: &Path, body: &str) {
    install_script(&dir.join("systemctl"), &format!("#!/bin/sh\n{body}\n"));
}

/// run_bench.sh, budget_renew_loop.sh, single_serve_up/down.sh, multinode_serve_smoke.sh, native_multinode.rs and the
/// recipe's `run_trial_session.rs` declare and renew the serving budget through `blackbox_session --node-dir D …`:
/// `budget-defaults --field ttl_s` prints digits, `budget-status` is exit 3 until declared then JSON with `floor_mib`
/// and a `label` the shell reads with sed, `renew-budget --expect-label` is exit 3 for another label. hint-publisher
/// `e2.rs` reads the session file and the serve_start / serve_stop / budget_declare events. The node's watchdog unit
/// cannot be queried here (the stand-in `systemctl` exits 1): the declaration goes through.
#[test]
fn blackbox_session_budget_declaration() {
    let s = scratch("session");
    let node = s.0.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let n = node.to_str().unwrap();
    let tools = s.0.join("tools");
    fake_systemctl(&tools, "exit 1");
    let bs = |args: &[&str]| {
        let mut a = vec!["--node-dir", n];
        a.extend_from_slice(args);
        launch_on_path(&s.0, "node_blackbox/blackbox_session.sh", &a, &tools)
    };
    let ok = |what: &str, out: Output| {
        assert_eq!(
            out.status.code(),
            Some(0),
            "{what}: {}{}",
            text(&out.stdout),
            text(&out.stderr)
        );
        out
    };
    let now = "2026-11-18T03:00:00Z";
    let out = ok(
        "budget-defaults",
        bs(&["budget-defaults", "--field", "ttl_s"]),
    );
    let ttl = text(&out.stdout);
    assert!(
        !ttl.trim_end().is_empty() && ttl.trim_end().bytes().all(|b| b.is_ascii_digit()),
        "{ttl:?}"
    );
    let out = bs(&["budget-status", "--now", now]);
    assert_eq!(out.status.code(), Some(3), "undeclared");
    assert_eq!(
        field(&json(&text(&out.stdout)), "declared"),
        &Value::Bool(false)
    );
    ok(
        "declare-budget",
        bs(&[
            "declare-budget",
            "--mem-total-mib",
            "1000000",
            "--weights-mib",
            "1000",
            "--kv-mib",
            "1000",
            "--overhead-mib",
            "1000",
            "--ttl-s",
            "600",
            "--expected-load-s",
            "60",
            "--label",
            "model-a",
            "--now",
            now,
        ]),
    );
    let env = std::fs::read_to_string(node.join("serve_budget.env")).unwrap();
    let value = |k: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")).map(str::to_string))
    };
    assert_eq!(value("floor_mib").as_deref(), Some("997000"), "{env}");
    assert!(
        value("expires_epoch").is_some_and(|v| v.parse::<u64>().is_ok()),
        "{env}"
    );
    assert_eq!(value("label").as_deref(), Some("model-a"), "{env}");
    let status = text(&ok("budget-status", bs(&["budget-status", "--now", now])).stdout);
    let doc = json(&status);
    assert_eq!(field(&doc, "floor_mib"), &Value::from(997000));
    assert_eq!(field(&doc, "label"), &Value::from("model-a"));
    assert_eq!(sed_label(&status).as_deref(), Some("model-a"), "{status}");
    ok(
        "renew expected",
        bs(&[
            "renew-budget",
            "--ttl-s",
            "600",
            "--expect-label",
            "model-a",
            "--now",
            "2026-11-18T03:05:00Z",
        ]),
    );
    let out = bs(&[
        "renew-budget",
        "--ttl-s",
        "600",
        "--expect-label",
        "model-b",
        "--now",
        "2026-11-18T03:06:00Z",
    ]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "another declaration replaced the label"
    );
    ok(
        "budget-block",
        bs(&[
            "budget-block",
            "--stage",
            "preflight_ceiling",
            "--reason",
            "arm_ceiling_below_min",
            "--label",
            "model-a",
            "--now",
            now,
        ]),
    );
    ok(
        "budget-skip",
        bs(&[
            "budget-skip",
            "--reason=--no-watchdog",
            "--label",
            "model-a",
            "--now",
            now,
        ]),
    );
    ok(
        "start",
        bs(&[
            "start",
            "--session-id",
            "sess-1",
            "--topology",
            "single",
            "--tp",
            "1",
            "--config-file",
            "cfg-1",
            "--model",
            "org/model",
            "--model-path",
            "/app/models/org/model",
            "--now",
            now,
        ]),
    );
    ok(
        "stop",
        bs(&[
            "stop",
            "--session-id",
            "sess-1",
            "--now",
            "2026-11-18T03:10:00Z",
        ]),
    );
    let session = json(&std::fs::read_to_string(node.join("sessions/sess-1.json")).unwrap());
    for (key, value) in [
        ("session_id", "sess-1"),
        ("started_utc", now),
        ("stopped_utc", "2026-11-18T03:10:00Z"),
        ("config_file", "cfg-1"),
        ("topology", "single"),
    ] {
        assert_eq!(field(&session, key), &Value::from(value), "{key}");
    }
    let events = node_events(&node);
    let of_kind = |kind: &str| {
        events
            .iter()
            .find(|e| field(e, "kind") == &Value::from(kind))
            .unwrap_or_else(|| panic!("no {kind}: {events:?}"))
    };
    for kind in ["serve_start", "serve_stop"] {
        assert_eq!(
            field(of_kind(kind), "session_id"),
            &Value::from("sess-1"),
            "{kind}"
        );
        assert_eq!(
            field(of_kind(kind), "source"),
            &Value::from("blackbox_session"),
            "{kind}"
        );
    }
    assert_eq!(
        field(of_kind("serve_start"), "topology"),
        &Value::from("single")
    );
    let declared = of_kind("budget_declare");
    assert_eq!(field(declared, "source"), &Value::from("blackbox_session"));
    assert_eq!(field(declared, "label"), &Value::from("model-a"));
    for (key, value) in [
        ("floor_mib", 997000),
        ("weights_mib", 1000),
        ("kv_mib", 1000),
        ("overhead_mib", 1000),
        ("mem_total_mib", 1000000),
    ] {
        assert_eq!(field(declared, key), &Value::from(value), "{key}");
    }
    ok("clear-budget", bs(&["clear-budget", "--now", now]));
    assert_eq!(bs(&["budget-status", "--now", now]).status.code(), Some(3));
}

/// single_serve_up.sh, multinode_serve_smoke.sh and budget_renew_loop.sh stop on a refused `declare-budget` (non-zero
/// exit) and read `serve_budget.env` and the `budget_declare_rejected` event: when the node's watchdog unit reports a
/// trip threshold at or above the floor (here `easy-vllm-memwatch @vllm 999999 1` against floor 997000) the declaration
/// is refused, the earlier `serve_budget.env` stays byte for byte, and the event names the refused label.
#[test]
fn blackbox_session_declare_is_refused_at_the_watchdog_trip() {
    let s = scratch("session-trip");
    let node = s.0.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let n = node.to_str().unwrap();
    let now = "2026-11-18T03:00:00Z";
    let declare = |tools: &Path, label: &str| {
        launch_on_path(
            &s.0,
            "node_blackbox/blackbox_session.sh",
            &[
                "--node-dir",
                n,
                "declare-budget",
                "--mem-total-mib",
                "1000000",
                "--weights-mib",
                "1000",
                "--kv-mib",
                "1000",
                "--overhead-mib",
                "1000",
                "--ttl-s",
                "600",
                "--expected-load-s",
                "60",
                "--label",
                label,
                "--now",
                now,
            ],
            tools,
        )
    };
    let unreadable = s.0.join("tools-unreadable");
    fake_systemctl(&unreadable, "exit 1");
    let out = declare(&unreadable, "model-a");
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    let declared = std::fs::read(node.join("serve_budget.env")).unwrap();

    let tripping = s.0.join("tools-tripping");
    fake_systemctl(&tripping, "echo 'easy-vllm-memwatch @vllm 999999 1'");
    let out = declare(&tripping, "model-b");
    assert_ne!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_eq!(
        std::fs::read(node.join("serve_budget.env")).unwrap(),
        declared,
        "a refused declaration changes nothing"
    );
    let events = node_events(&node);
    let rejected: Vec<&Value> = events
        .iter()
        .filter(|e| field(e, "kind") == &Value::from("budget_declare_rejected"))
        .collect();
    assert_eq!(rejected.len(), 1, "{events:?}");
    assert_eq!(field(rejected[0], "label"), &Value::from("model-b"));

    let fresh = s.0.join("fresh");
    std::fs::create_dir_all(&fresh).unwrap();
    let out = launch_on_path(
        &s.0,
        "node_blackbox/blackbox_session.sh",
        &[
            "--node-dir",
            fresh.to_str().unwrap(),
            "declare-budget",
            "--mem-total-mib",
            "1000000",
            "--weights-mib",
            "1000",
            "--kv-mib",
            "1000",
            "--overhead-mib",
            "1000",
            "--ttl-s",
            "600",
            "--expected-load-s",
            "60",
            "--label",
            "model-c",
            "--now",
            now,
        ],
        &tripping,
    );
    assert_ne!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert!(
        !fresh.join("serve_budget.env").exists(),
        "a refused declaration on a fresh node writes no budget file"
    );
}

/// multinode_serve_smoke.sh writes `budget-skip --reason=--no-watchdog` (a value that starts with `--` is accepted only
/// as `--opt=value`) and puts `--node-dir` before the subcommand. A usage error is exit 2 with nothing on stdout, `-h`
/// is exit 0 with the usage on stdout, `--opt=value` works for the global option too.
#[test]
fn blackbox_session_command_line_forms() {
    let s = scratch("session-cli");
    let node = format!("--node-dir={}", s.0.display());
    for args in [
        vec!["--bogus"],
        vec!["budget-status", "--node-dir", s.0.to_str().unwrap()],
        vec![node.as_str(), "budget-status", "--bogus"],
    ] {
        let out = launch_in(&s.0, "node_blackbox/blackbox_session.sh", &args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            text(&out.stderr)
        );
        assert_eq!(
            text(&out.stdout),
            "",
            "{args:?}: a usage error prints nothing on stdout"
        );
    }
    let out = launch_in(&s.0, "node_blackbox/blackbox_session.sh", &["-h"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).starts_with("usage:"),
        "{}",
        text(&out.stdout)
    );
    let out = launch_in(
        &s.0,
        "node_blackbox/blackbox_session.sh",
        &[&node, "budget-status", "--now=2026-11-18T03:00:00Z"],
    );
    assert_eq!(
        out.status.code(),
        Some(3),
        "undeclared, read through --opt=value: {}",
        text(&out.stderr)
    );
    let out = launch_in(
        &s.0,
        "node_blackbox/blackbox_session.sh",
        &[
            &node,
            "budget-skip",
            "--reason=--no-watchdog",
            "--label",
            "l",
            "--now",
            "2026-11-18T03:00:00Z",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
}

/// Keys of a `KEY=VALUE` params file as bash sees them after `source` (the watchdogs source it).
fn sourced(file: &Path, keys: &[&str]) -> Vec<String> {
    let script = keys
        .iter()
        .map(|k| format!("printf '%s\\n' \"${{{k}-UNSET}}\""))
        .collect::<Vec<_>>()
        .join("; ");
    let out = Command::new("bash")
        .arg("-c")
        .arg(format!(". \"$0\"; {script}"))
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    text(&out.stdout).lines().map(str::to_string).collect()
}

#[test]
fn eta_handles_missing_and_non_regular_envelopes() {
    let s = scratch("eta-envelope");
    let run = |node: &Path| {
        launch_in(
            &s.0,
            "node_blackbox/blackbox_eta.sh",
            &[
                "--node-dir",
                node.to_str().unwrap(),
                "--set",
                "abs_band_mib=9216",
                "--explain",
                "100",
                "1",
            ],
        )
    };

    let missing = run(&s.0);
    assert_eq!(missing.status.code(), Some(0), "{}", text(&missing.stderr));

    let envelope = s.0.join("envelope.json");
    let target = s.0.join("target");
    std::os::unix::fs::symlink(&target, &envelope).unwrap();
    let dangling = run(&s.0);
    assert_eq!(
        dangling.status.code(),
        Some(0),
        "{}",
        text(&dangling.stderr)
    );
    assert_eq!(dangling.stdout, missing.stdout);

    write(&target, "{}");
    let regular_link = run(&s.0);
    assert_eq!(
        regular_link.status.code(),
        Some(0),
        "{}",
        text(&regular_link.stderr)
    );
    assert_eq!(regular_link.stdout, missing.stdout);

    let not_directory = run(&target);
    assert_eq!(
        not_directory.status.code(),
        Some(0),
        "{}",
        text(&not_directory.stderr)
    );
    assert_eq!(not_directory.stdout, missing.stdout);

    std::fs::remove_file(&target).unwrap();
    std::fs::create_dir(&target).unwrap();
    let directory_link = run(&s.0);
    assert_eq!(
        directory_link.status.code(),
        Some(1),
        "{}",
        text(&directory_link.stderr)
    );
    assert!(text(&directory_link.stderr).contains("IsADirectoryError"));

    std::fs::remove_file(&envelope).unwrap();
    std::fs::create_dir(&envelope).unwrap();
    let directory = run(&s.0);
    assert_eq!(
        directory.status.code(),
        Some(1),
        "{}",
        text(&directory.stderr)
    );
    assert!(text(&directory.stderr).contains("IsADirectoryError"));
}

/// `blackbox_eta --emit-params F` and `blackbox_thermal --emit-params F [--gpu-model]` write the shell constants that
/// mem_watchdog_eta.sh and thermal_watchdog.sh source and upstream `budget_preflight.rs` parses as `KEY=<int>`;
/// `--explain` is exit 0; `--print-uncalibrated` prints the comma-joined keys (empty = none) with exit 0.
#[test]
fn eta_and_thermal_params_files() {
    let s = scratch("params");
    let node = s.0.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let eta = s.0.join("eta_params.env");
    let out = launch_in(
        &s.0,
        "node_blackbox/blackbox_eta.sh",
        &[
            "--node-dir",
            node.to_str().unwrap(),
            "--emit-params",
            eta.to_str().unwrap(),
            "--mem-total-mib",
            "1",
            "--set",
            "abs_band_mib=9216",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        std::fs::read_to_string(&eta)
            .unwrap()
            .lines()
            .any(|l| l == "BB_ABS_BAND_MIB=9216"),
        "the band is the value the caller passed (manifest floor), not a default"
    );
    let keys = [
        "BB_HARD_FLOOR_MIB",
        "BB_RUNWAY_MS",
        "BB_DEBOUNCE_N",
        "BB_MIN_RATE_MIB_S",
        "BB_MAX_RATE_MIB_S",
        "BB_ABS_BAND_MIB",
        "BB_DECL_MARGIN_MIB",
        "BB_DECL_MIN_CEILING_MIB",
        "BB_KILL_LATENCY_S",
        "BB_DETECT_MARGIN_S",
        "BB_DEBOUNCE_POLLS",
    ];
    for (k, v) in keys.iter().zip(sourced(&eta, &keys)) {
        assert!(v != "UNSET" && v.parse::<f64>().is_ok(), "{k}={v:?}");
    }
    let body = std::fs::read_to_string(&eta).unwrap();
    for k in [
        "BB_DECL_MARGIN_MIB",
        "BB_DECL_MIN_CEILING_MIB",
        "BB_ABS_BAND_MIB",
    ] {
        assert!(
            body.lines().any(|l| l
                .strip_prefix(&format!("{k}="))
                .is_some_and(|v| v.parse::<i64>().is_ok())),
            "{k}: {body}"
        );
    }
    let out = launch_in(
        &s.0,
        "node_blackbox/blackbox_eta.sh",
        &[
            "--set",
            "kill_latency_s=5",
            "--set",
            "detect_margin_s=5",
            "--set",
            "debounce_polls=3",
            "--set",
            "abs_band_mib=9216",
            "--explain",
            "10000",
            "100",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));

    let keys = [
        "BB_TP_GPU_PWR_W",
        "BB_TP_GPU_PWR_DW",
        "BB_TP_GPU_SUSTAIN_S",
        "BB_TP_SOC_WARN_C",
        "BB_TP_SOC_HARD_C",
        "BB_TP_GPU_AXIS",
        "BB_TP_UNCALIBRATED",
    ];
    for gpu in [None, Some("NVIDIA GB10")] {
        let th = s.0.join("thermal_params.env");
        let mut args = vec!["--emit-params", th.to_str().unwrap()];
        if let Some(g) = gpu {
            args.extend(["--gpu-model", g]);
        }
        let out = launch_in(&s.0, "node_blackbox/blackbox_thermal.sh", &args);
        assert_eq!(out.status.code(), Some(0), "{gpu:?}: {}", text(&out.stderr));
        let got = sourced(&th, &keys);
        for (k, v) in keys.iter().zip(&got) {
            assert_ne!(v, "UNSET", "{k}");
        }
        assert!(
            matches!(got[5].as_str(), "0" | "1"),
            "BB_TP_GPU_AXIS={}",
            got[5]
        );
    }
    let out = launch_in(
        &s.0,
        "node_blackbox/blackbox_thermal.sh",
        &[
            "--set",
            "gpu_pwr_w=100",
            "--set",
            "gpu_sustain_s=60",
            "--set",
            "soc_warn_c=80",
            "--set",
            "soc_hard_c=95",
            "--explain",
            "90",
            "47",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let out = launch_in(
        &s.0,
        "node_blackbox/blackbox_thermal.sh",
        &["--print-uncalibrated"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let line = text(&out.stdout);
    let line = line.trim_end();
    assert!(
        line.is_empty() || line.split(',').all(|k| !k.is_empty() && !k.contains(' ')),
        "{line:?}"
    );
}

/// verify_node_blackbox.sh: `bb_capture_proven <OUT>` (no launcher) prints the carried `capture_proven` object, converts
/// a schema-1 post record, and prints `null` for anything else; exit 0.
#[test]
fn bb_capture_proven_carry_forward() {
    let s = scratch("proven");
    let run = |body: Option<&str>| {
        let f = s.0.join("capture_verified.json");
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => panic!("{e}"),
            _ => {}
        }
        if let Some(b) = body {
            write(&f, b);
        }
        let out = Command::new(env!("CARGO_BIN_EXE_bb_capture_proven"))
            .arg(&f)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
        json(&text(&out.stdout))
    };
    let doc = run(Some(
        r#"{"schema_version": 2, "capture_proven": {"proven_utc": "2026-11-01T00:00:00Z", "pass": 28, "fail": 0, "pending": 0}}"#,
    ));
    assert_eq!(field(&doc, "pass"), &Value::from(28));
    assert_eq!(
        field(&doc, "proven_utc"),
        &Value::from("2026-11-01T00:00:00Z")
    );
    let doc = run(Some(
        r#"{"mode": "post", "verified_utc": "2026-10-01T00:00:00Z", "pass": 2, "fail": 0, "pending": 1}"#,
    ));
    assert_eq!(
        field(&doc, "proven_utc"),
        &Value::from("2026-10-01T00:00:00Z")
    );
    assert_eq!(field(&doc, "pass"), &Value::from(2));
    assert_eq!(field(&doc, "pending"), &Value::from(1));
    assert_eq!(run(Some(r#"{"mode": "check"}"#)), Value::Null);
    assert_eq!(run(Some("not json")), Value::Null);
    assert_eq!(run(None), Value::Null);
}

/// build_rust_packages.sh: `rust_package_check METADATA_JSON CRATE_DIR` is exit 0 with one JSON line (`package`,
/// `normal_bins`, `normal_bin_count`, `libraries`) when every normal bin is an executable under `target/release` and
/// every library has its `.rlib`; exit 1 with nothing on stdout otherwise.
#[test]
fn rust_package_check_summary_and_failure() {
    let s = scratch("pkgcheck");
    let krate = s.0.join("crate");
    write(&krate.join("Cargo.toml"), "[package]\nname = \"demo\"\n");
    std::fs::create_dir_all(krate.join("target/release")).unwrap();
    std::os::unix::fs::symlink(
        env!("CARGO_BIN_EXE_bb_capture_proven"),
        krate.join("target/release/demo_tool"),
    )
    .unwrap();
    write(&krate.join("target/release/libdemo.rlib"), "rlib");
    let meta = s.0.join("metadata.json");
    let manifest = krate.join("Cargo.toml");
    let body = |bins: &[&str]| {
        let targets: Vec<String> = bins
            .iter()
            .map(|b| format!(r#"{{"kind": ["bin"], "name": "{b}", "required-features": []}}"#))
            .chain([
                r#"{"kind": ["lib"], "name": "demo"}"#.to_string(),
                r#"{"kind": ["bin"], "name": "gated", "required-features": ["fixture"]}"#
                    .to_string(),
            ])
            .collect();
        format!(
            r#"{{"packages": [{{"name": "demo", "manifest_path": "{}", "targets": [{}]}}]}}"#,
            manifest.display(),
            targets.join(", ")
        )
    };
    let check = || {
        Command::new(env!("CARGO_BIN_EXE_rust_package_check"))
            .arg(&meta)
            .arg(&krate)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    write(&meta, &body(&["demo_tool"]));
    let out = check();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let doc = json(&text(&out.stdout));
    assert_eq!(field(&doc, "package"), &Value::from("demo"));
    assert_eq!(field(&doc, "normal_bins"), &strings(&["demo_tool"]));
    assert_eq!(field(&doc, "normal_bin_count"), &Value::from(1));
    assert_eq!(field(&doc, "libraries"), &strings(&["demo"]));
    write(&meta, &body(&["demo_tool", "missing_tool"]));
    let out = check();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stdout), "");
}

const SAMPLES_HEADER: &str =
    "ts,mem_avail,mem_rate,gpu_temp,gpu_pwr,gpu_sm,gpu_util,gpu_mem,load1,ctr_n,soc_temp,soc_zone";

/// The collector as install_node_blackbox.sh's unit starts it (the ELF, cwd `/`, no owner path), with `PATH` holding only
/// `date`: it ends by itself after `--max-samples` rows with exit 0, writes `samples/<UTC date>.csv` with the header line
/// and one row per sample.
fn run_collector_as_installed(sbin: &Path, tools: &Path, node: &Path) {
    let out = Command::new(sbin.join("easy-vllm-bb-collect"))
        .args([
            "--node-dir",
            node.to_str().unwrap(),
            "--interval",
            "1",
            "--max-samples",
            "2",
            "--no-kmsg",
        ])
        .current_dir("/")
        .env_remove("TERRAFORMING_OWNER_PATH")
        .env_remove("TERRAFORMING_BIN_DIR")
        .env("PATH", tools)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
}

/// install_node_blackbox.sh copies the daemons' ELFs to `$BIN/easy-vllm-bb-<name>` and its systemd units start the copies
/// with no launcher; verify_node_blackbox.sh runs each copy's `--self-test` from `/` (exit 0 = deployed). Each copy runs
/// as its unit runs it: copied (not linked) into a scratch `sbin/`, cwd `/`, neither `TERRAFORMING_OWNER_PATH` nor
/// `TERRAFORMING_BIN_DIR`, `PATH` holding only `date`. The events unit and the lifecycle→regen units (through `sh -c` with
/// the units' command text, `--now` given as a fixed time) are exit 0 and regen writes the node's `envelope.json`.
#[test]
fn blackbox_daemons_run_as_installed() {
    let s = scratch("installed");
    let sbin = s.0.join("sbin");
    let tools = s.0.join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::os::unix::fs::symlink(on_path("date"), tools.join("date")).unwrap();
    for (name, exe) in [
        ("collect", env!("CARGO_BIN_EXE_blackbox_collect")),
        ("eta", env!("CARGO_BIN_EXE_blackbox_eta")),
        ("events", env!("CARGO_BIN_EXE_blackbox_events")),
        ("lifecycle", env!("CARGO_BIN_EXE_logs_lifecycle")),
        ("regen-envelope", env!("CARGO_BIN_EXE_regen_envelope")),
    ] {
        install_exec(Path::new(exe), &sbin.join(format!("easy-vllm-bb-{name}")));
    }
    let installed = |cmd: &mut Command| {
        cmd.current_dir("/")
            .env_remove("TERRAFORMING_OWNER_PATH")
            .env_remove("TERRAFORMING_BIN_DIR")
            .env("PATH", &tools)
            .stdin(Stdio::null());
    };
    for name in ["eta", "collect", "events", "lifecycle", "regen-envelope"] {
        let mut c = Command::new(sbin.join(format!("easy-vllm-bb-{name}")));
        installed(c.arg("--self-test"));
        let out = c.output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{name} --self-test:\n{}{}",
            text(&out.stdout),
            text(&out.stderr)
        );
    }
    let node = s.0.join("node");
    for d in ["samples", "events", "rollup"] {
        std::fs::create_dir_all(node.join(d)).unwrap();
    }
    let n = node.to_str().unwrap();
    // the node manifest the envelope regen reads its band from (plan_26120817 D12)
    let manifest = s.0.join("manifest.yaml");
    std::fs::write(
        &manifest,
        "host_safety:\n  mem_floor_mib: 9216\n  mem_floor_source: \"fixture(unit)\"\n",
    )
    .unwrap();
    let m = manifest.to_str().unwrap();
    run_collector_as_installed(&sbin, &tools, &node);
    let days: Vec<PathBuf> = std::fs::read_dir(node.join("samples"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(!days.is_empty(), "the collector wrote no sample file");
    for day in &days {
        let body = std::fs::read_to_string(day).unwrap();
        assert_eq!(body.lines().next(), Some(SAMPLES_HEADER), "{day:?}");
        assert!(body.lines().count() >= 2, "{day:?}: a header and a row");
    }
    let mut c = Command::new(sbin.join("easy-vllm-bb-events"));
    installed(c.args(["--node-dir", n]));
    let out = c.output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    for unit_command in [
        format!(
            r#"{}/easy-vllm-bb-lifecycle --node-dir {n} --now "2026-11-18T03:00:00Z" --apply"#,
            sbin.display()
        ),
        format!(
            r#"{}/easy-vllm-bb-regen-envelope --node-dir {n} regen --now "2026-11-18T03:00:00Z" --manifest {m}"#,
            sbin.display()
        ),
    ] {
        let mut c = Command::new(on_path("sh"));
        installed(c.arg("-c").arg(&unit_command));
        let out = c.output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{unit_command}: {}{}",
            text(&out.stdout),
            text(&out.stderr)
        );
    }
    let envelope = json(&std::fs::read_to_string(node.join("envelope.json")).unwrap());
    assert!(envelope.is_object(), "{envelope:?}");
}

/// `library_access --revoke --approved-by WHO --node ID --topology T` (SKILL.md §2.7.8; wiki-desk `accessor.rs` and
/// `gateway.rs` read the result): drops the authorized_keys line that ends with `wiki-desk-gateway:<id>` (other lines
/// stay), rewrites the manifest's `library` block after the rest of the manifest (two-space keys, JSON-string paths,
/// `access_points.<id>`), prints `{"mode": "revoke", "node_id", "approved_by"}`. Without `--approved-by` it is exit 3 and
/// changes nothing; without `--topology` exit 2. The tree is a copy of the launcher (the repository is found from it);
/// `HOME` is a scratch directory.
#[test]
fn library_access_revoke_rewrites_the_block_and_the_marked_line() {
    let s = scratch("library");
    let tree = s.0.join("tree");
    let launcher = tree.join(".claude/skills/terraforming_node/scripts/library_access.sh");
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::copy(skill().join("scripts/library_access.sh"), &launcher).unwrap();
    let home = s.0.join("home");
    let keys = home.join(".ssh/authorized_keys");
    let kept_key = "ssh-ed25519 AAAAkeep me@main";
    let other_gateway = r#"command="/w/repo/.claude/skills/wiki-desk/rust/target/release/wiki-desk-gateway --node sub2",restrict ssh-ed25519 AAAAsub2 wiki-desk-gateway:sub2"#;
    let gateway = r#"command="/w/repo/.claude/skills/wiki-desk/rust/target/release/wiki-desk-gateway --node sub",restrict ssh-ed25519 AAAAsub wiki-desk-gateway:sub"#;
    write(&keys, &format!("{kept_key}\n{gateway}\n{other_gateway}\n"));
    let rest = "# manifest fixture\ntopology: single\ngpus_per_node: 1\nnodes:\n  - role: main\n    host: main.invalid\n    ssh_user: u\n    work_dir: /w/repo\n  - role: sub\n    host: sub.invalid\n    ssh_user: u\n    work_dir: /w/sub\n    node_id: sub\n";
    let block = "library:\n  transport: local\n  wiki_dir: __llm-wiki\n  repo_root: \"/w/repo\"\n  access_points:\n    sub:\n      identity_file: \"/h/.ssh/k\"\n      known_hosts: \"/h/.ssh/kh\"\n    sub2:\n      identity_file: \"/h/.ssh/k2\"\n      known_hosts: \"/h/.ssh/kh2\"\n";
    let manifest = tree.join("output/single/manifest.yaml");
    write(
        &manifest,
        &format!("{rest}{block}terraforming:\n  complete: true\n"),
    );
    let la = |args: &[&str]| {
        Command::new("bash")
            .arg(&launcher)
            .args(args)
            .env("TERRAFORMING_BIN_DIR", bin_dir())
            .env_remove("TERRAFORMING_OWNER_PATH")
            .env("HOME", &home)
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .current_dir(&s.0)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let state = || {
        (
            std::fs::read_to_string(&manifest).unwrap(),
            std::fs::read_to_string(&keys).unwrap(),
        )
    };
    let before = state();
    let out = la(&["--revoke", "--node", "sub", "--topology", "single"]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "no approval: {}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_eq!(state(), before);
    assert_eq!(
        la(&["--revoke", "--node", "sub"]).status.code(),
        Some(2),
        "no --topology"
    );
    let out = la(&[
        "--revoke",
        "--approved-by",
        "reviewer",
        "--node",
        "sub",
        "--topology",
        "single",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    let doc = json(&text(&out.stdout));
    assert_eq!(field(&doc, "mode"), &Value::from("revoke"));
    assert_eq!(field(&doc, "node_id"), &Value::from("sub"));
    assert_eq!(field(&doc, "approved_by"), &Value::from("reviewer"));
    assert_eq!(
        std::fs::read_to_string(&keys).unwrap(),
        format!("{kept_key}\n{other_gateway}\n")
    );
    let after = std::fs::read_to_string(&manifest).unwrap();
    let lines: Vec<&str> = after.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with("library:"))
        .unwrap_or_else(|| panic!("{after}"));
    let outside: Vec<&str> = lines[..at]
        .iter()
        .copied()
        .filter(|l| !l.is_empty())
        .collect();
    let mut want_outside: Vec<&str> = rest.lines().collect();
    want_outside.extend(["terraforming:", "  complete: true"]);
    assert_eq!(
        outside, want_outside,
        "the rest of the manifest stays, before the block"
    );
    assert_eq!(
        &lines[at + 1..],
        [
            "  transport: local",
            "  wiki_dir: __llm-wiki",
            "  repo_root: \"/w/repo\"",
            "  access_points:",
            "    sub2:",
            "      identity_file: \"/h/.ssh/k2\"",
            "      known_hosts: \"/h/.ssh/kh2\""
        ],
        "{after}"
    );
}

/// The UTC date `YYYY-MM-DD` of an epoch second, from `date`.
fn utc_date(epoch: &str) -> String {
    let out = Command::new(on_path("date"))
        .args(["-u", "-d", &format!("@{epoch}"), "+%F"])
        .output()
        .unwrap();
    assert!(out.status.success(), "date @{epoch}");
    text(&out.stdout).trim().to_string()
}

/// The collector's sample CSV, which thermal_watchdog.sh reads (`tp_read_gpu`: the last row whose first field is an
/// integer, fifth field `gpu_pwr`, in today's UTC-date file), install_node_blackbox.sh and verify_node_blackbox.sh (today's
/// file is not empty): `<node_dir>/samples/<UTC date>.csv` has the header line, then one 12-field row per sample with an
/// integer `ts` whose UTC date is the file's name. `PATH` holds `date`, `sleep` and a stand-in `nvidia-smi` that prints
/// one query row a second (so `gpu_pwr` has a value); there is no container tool. The watchdog's own `tp_read_gpu`
/// function, taken from the script, reads the file.
#[test]
fn blackbox_samples_csv_rows_the_watchdog_reads() {
    let s = scratch("samples");
    let tools = s.0.join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    for name in ["date", "sleep"] {
        std::os::unix::fs::symlink(on_path(name), tools.join(name)).unwrap();
    }
    install_script(
        &tools.join("nvidia-smi"),
        "#!/bin/sh\nwhile :; do echo '45, 87.25, 2400, 50, 1234'; sleep 1; done\n",
    );
    let node = s.0.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_blackbox_collect"))
        .args([
            "--node-dir",
            node.to_str().unwrap(),
            "--interval",
            "1",
            "--max-samples",
            "3",
            "--no-kmsg",
        ])
        .current_dir("/")
        .env_remove("TERRAFORMING_OWNER_PATH")
        .env_remove("TERRAFORMING_BIN_DIR")
        .env("PATH", &tools)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let mut files: Vec<PathBuf> = std::fs::read_dir(node.join("samples"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    assert!(!files.is_empty() && files.len() <= 2, "{files:?}");
    let mut rows: Vec<Vec<String>> = Vec::new();
    for file in &files {
        let body = std::fs::read_to_string(file).unwrap();
        assert!(body.ends_with('\n'), "{file:?} ends with a whole line");
        let mut lines = body.lines();
        assert_eq!(lines.next(), Some(SAMPLES_HEADER), "{file:?}");
        let name = file.file_name().unwrap().to_str().unwrap();
        for line in lines {
            let fields: Vec<String> = line.split(',').map(str::to_string).collect();
            assert_eq!(fields.len(), 12, "{line:?}");
            assert!(
                !fields[0].is_empty() && fields[0].bytes().all(|b| b.is_ascii_digit()),
                "ts, an integer: {line:?}"
            );
            assert_eq!(
                format!("{}.csv", utc_date(&fields[0])),
                name,
                "a row's file is the UTC date of its ts"
            );
            rows.push(fields);
        }
    }
    assert_eq!(rows.len(), 3, "{rows:?}");
    let last = rows.last().unwrap();
    assert_eq!(last[4], "87.25", "gpu_pwr is the fifth field: {last:?}");
    // the thermal watchdog's reader reads that same file: GPU_TS = the last row's ts, GPU_PWR_DW = round(gpu_pwr × 10)
    let (ts, pwr_dw) = terraforming_runtime::hostsafety::thermal_watchdog::read_gpu(
        files.last().unwrap().to_str().unwrap(),
    );
    assert_eq!((ts.to_string(), pwr_dw), (last[0].clone(), 873));
}

/// The launchers (relative to `scripts/`); each starts `$TERRAFORMING_BIN_DIR/<file stem>`. The shells, hooks and the
/// policy-distribution loop start the bins only through these.
const LAUNCHERS: [&str; 26] = [
    "agent_card_contract.sh",
    "agent_control.sh",
    "audit_session_ssh.sh",
    "bootstrap_canary.sh",
    "check_sub_hint_equip.sh",
    "harness_permission_probe.sh",
    "library_access.sh",
    "relay.sh",
    "render_sub_env.sh",
    "selftest_bootstrap_permissions.sh",
    "selftest_campaign_lifecycle.sh",
    "selftest_claude_native_events.sh",
    "selftest_harness_switch.sh",
    "selftest_sub_hint_write_scopes.sh",
    "staleness_gate.sh",
    "node_blackbox/adversarial_stress.sh",
    "node_blackbox/agent_guard.sh",
    "node_blackbox/blackbox_collect.sh",
    "node_blackbox/blackbox_eta.sh",
    "node_blackbox/blackbox_events.sh",
    "node_blackbox/blackbox_session.sh",
    "node_blackbox/blackbox_thermal.sh",
    "node_blackbox/logs_lifecycle.sh",
    "node_blackbox/publish_install_request.sh",
    "node_blackbox/regen_envelope.sh",
    "node_blackbox/seed_from_journal.sh",
];

/// A `TERRAFORMING_BIN_DIR` without the launcher's executable is exit 2 with nothing on stdout: the callers read an empty
/// stdout as "no answer" and exit 127 as "the tool is not installed".
#[test]
fn launchers_refuse_an_absent_bin_with_exit_127_and_nothing_on_stdout() {
    let s = scratch("absent-bin");
    let empty = s.0.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    for launcher in LAUNCHERS {
        let path = skill().join("scripts").join(launcher);
        assert!(path.is_file(), "{launcher}");
        let out = Command::new("bash")
            .arg(&path)
            .arg("--help")
            .env("TERRAFORMING_BIN_DIR", &empty)
            .env_remove("TERRAFORMING_OWNER_PATH")
            .current_dir(&s.0)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(127),
            "{launcher}: {}",
            text(&out.stderr)
        );
        assert_eq!(text(&out.stdout), "", "{launcher}");
    }
}

/// The repository root (`.claude/skills/terraforming_node` → three levels up).
fn root() -> PathBuf {
    skill().join("../../..").canonicalize().unwrap()
}

/// A usage error of the parsers: exit 2 with a usage block on stderr.
fn usage_error(out: &Output) -> bool {
    out.status.code() == Some(2) && text(&out.stderr).to_ascii_lowercase().contains("usage")
}

/// The options other tools pass that no other check runs are taken by the parser: adversarial-benchmark `campaign_write`
/// prints `relay.sh --campaign-control reslice --campaign-id <c> --node <n>` for the agent, and sync_to_sub.sh runs
/// `render_sub_env.sh --topology <t> --tracked-list <f> [--hint-write-scopes <f>]`. Each line is not a usage error (a domain
/// answer passes: relay asks for `--context-id`, render_sub_env finds no manifest), while the same line with one of its
/// options renamed is one, with nothing on stdout. relay runs in a tree of copies; the render answers before it reads
/// anything of the checkout when the options parse, whichever topology the checkout's rules declare.
#[test]
fn consumer_options_are_taken_by_the_parser() {
    let s = scratch("probe");
    let tree = s.0.join("tree");
    for rel in [
        ".claude/skills/terraforming_node/scripts/relay.sh",
        ".claude/skills/terraforming_node/scripts/agent_control.sh",
        ".claude/schemas/agent-control-request.schema.json",
    ] {
        let to = tree.join(rel);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(root().join(rel), &to).unwrap();
    }
    let relay = tree.join(".claude/skills/terraforming_node/scripts/relay.sh");
    let render = skill().join("scripts/render_sub_env.sh");
    let (absent, list, scopes) = (
        s.0.join("absent.yaml"),
        s.0.join("tracked.list"),
        s.0.join("scopes.json"),
    );
    write(&list, "CLAUDE.md\n");
    write(&scopes, "{}\n");
    let run = |launcher: &Path, args: &[&str]| {
        Command::new("bash")
            .arg(launcher)
            .args(args)
            .env("TERRAFORMING_BIN_DIR", bin_dir())
            .env_remove("TERRAFORMING_OWNER_PATH")
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .current_dir(&s.0)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let probes: [(&Path, Vec<&str>, &[&str]); 2] = [
        (
            &relay,
            vec![
                "--campaign-control",
                "reslice",
                "--campaign-id",
                "c1",
                "--node",
                "sub",
            ],
            &["--campaign-control", "--campaign-id", "--node"],
        ),
        (
            &render,
            vec![
                "--topology",
                "single",
                "--manifest",
                absent.to_str().unwrap(),
                "--tracked-list",
                list.to_str().unwrap(),
                "--hint-write-scopes",
                scopes.to_str().unwrap(),
            ],
            &["--tracked-list", "--hint-write-scopes"],
        ),
    ];
    for (launcher, line, words) in probes {
        let out = run(launcher, &line);
        assert!(
            !usage_error(&out),
            "{line:?} is a usage error:\n{}",
            text(&out.stderr)
        );
        for word in words {
            let mut control = line.clone();
            let at = control.iter().position(|w| w == word).unwrap();
            control[at] = "--contract-no-such-option";
            let out = run(launcher, &control);
            assert!(
                usage_error(&out),
                "{control:?}: an unknown option must be a usage error: {:?}\n{}",
                out.status,
                text(&out.stderr)
            );
            assert_eq!(text(&out.stdout), "", "{control:?}");
        }
    }
}
