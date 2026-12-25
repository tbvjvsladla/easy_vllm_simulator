//! Contract checks of the terraforming bins (plan 26111805 「보존 계약」, cell c21b): what their consumers read
//! This file holds the checks of the programs every node runs (the sub included); the main-only programs (A2A caller
//! plane etc.) are checked by `../rust-main/checks/contract_checks.rs` (plan_26120905 X3).
//! (runtime-support/contract/consumers.tsv L1·L2 rows of this crate) —
//! - every consumer starts a bin through its launcher (`scripts/*.sh`, `scripts/node_blackbox/*.sh`); the launchers honour
//!   `TERRAFORMING_BIN_DIR`, export `TERRAFORMING_OWNER_PATH` (their own path) and refuse an absent executable with exit 127;
//!   the skill documents name subcommands and long options;
//! - policy-distribution `checks.rs`, policy-selftest `suite.rs` and `verify_node_blackbox.sh` run the self-tests and the
//!   self-test drivers and need exit 0;
//! - run_bench.sh·budget_renew_loop.sh·single_serve_up.sh·single_serve_down.sh·multinode_serve_smoke.sh·
//!   native_multinode.rs·recipe `run_trial_session.rs`·mem_watchdog_eta.sh: the `blackbox_session` budget subcommands,
//!   `budget-defaults --field ttl_s` digits, `budget-status` JSON (`label` read by `sed`), renew exit 3, `serve_budget.env`;
//! - install_node_blackbox.sh·mem_watchdog_eta.sh·thermal_watchdog.sh·verify_node_blackbox.sh·upstream
//!   `budget_preflight.rs`·broad_search.sh: `blackbox_eta`/`blackbox_thermal` `--emit-params` files (sourced `BB_*` keys),
//!   `--explain`, `--print-uncalibrated`;
//! - upstream `branch_sync_selftest.rs` (S6): `render_sub_env` stops with exit 5 and `TOPOLOGY_RULES_MISMATCH` on stderr
//!   before any write, and reaches the manifest check (exit 3) when the rules match;
//! - multinode_serve_smoke.sh: `regen_envelope --node-dir staleness --now --max-age-days` (merged output, warning only);
//! - verify_node_blackbox.sh: `hostsafety::verify::carried_proof` returns the carried proof JSON or `null`;
//! - build_rust_packages.sh: `rust_package_check METADATA_JSON CRATE_DIR` exit 0 / 1 and its summary line;
//! - install_node_blackbox.sh·verify_node_blackbox.sh: the installed daemon copies (`/usr/local/sbin/easy-vllm-bb-*`) run
//!   without a launcher — the units' argv, cwd `/`, no owner path — and their `--self-test`;
//! - wiki-desk `accessor.rs`·`gateway.rs`: `library_access --revoke` rewrites the manifest's `library` block lines and drops
//!   the `wiki-desk-gateway:<id>` line of authorized_keys;
//! - relay's ledgers keep the keys relay does not own when it rewrites them (`--supervise-step`), and relay keeps refusing
//!   a sub report with a key outside `task-report.schema.json`;
//! - thermal_watchdog.sh·install_node_blackbox.sh·verify_node_blackbox.sh: the collector's sample CSV (header, columns,
//!   integer `ts`, the UTC-date file name, one flushed row per sample);
//! - node_identity.sh·role-contract `identity.rs`: the sub manifest render_sub_env delivers keeps its top-level
//!   `self_role: sub` line;
//! - policy-predicates `claims_text.rs` and upstream `branch_sync_selftest.rs`: the source tokens they read in this crate;
//! - text arguments that are not UTF-8: exit 2 where base refuses them (closed choices); the consumers' options no other
//!   check runs are probed against a renamed control.
//!
//! The bins run for real (through the launchers where the consumers do) in scratch directories. Values (L2) and exit
//! codes, option names, line shapes and keys (L1) are fixed; message texts are not (L3).
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use json::Json;


/// A launcher (relative to the skill's `scripts/`) where this checkout holds it: the blackbox and host-safety launchers sit
/// under their source on the main and under the sub install placement on a sub (`role_contract::repo_input::placed`).
fn launcher_path(launcher: &str) -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    role_contract::repo_input::placed(&repo, &format!("skills/terraforming_node/scripts/{launcher}"))
        .unwrap_or_else(|| panic!("{launcher}: not in this checkout"))
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(tag: &str) -> Scratch {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let p = std::env::temp_dir().join(format!(
        "terraforming-contract-{tag}-{}-{n}",
        std::process::id()
    ));
    std::fs::create_dir_all(&p).unwrap();
    Scratch(std::fs::canonicalize(&p).unwrap())
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

/// The launchers (relative to the skill's `scripts/`); each starts `$TERRAFORMING_BIN_DIR/<file stem>`.
const LAUNCHERS: [&str; 12] = [
    "check_sub_hint_equip.sh",
    "harness_permission_probe.sh",
    "node_blackbox/adversarial_stress.sh",
    "node_blackbox/agent_guard.sh",
    "node_blackbox/blackbox_collect.sh",
    "node_blackbox/blackbox_eta.sh",
    "node_blackbox/blackbox_events.sh",
    "node_blackbox/blackbox_session.sh",
    "node_blackbox/blackbox_thermal.sh",
    "node_blackbox/logs_lifecycle.sh",
    "node_blackbox/regen_envelope.sh",
    "node_blackbox/seed_from_journal.sh",
];

/// The directory of this build's executables (`TERRAFORMING_BIN_DIR`).
fn bin_dir() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_agent_guard"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn stem(launcher: &str) -> &str {
    launcher.rsplit('/').next().unwrap().trim_end_matches(".sh")
}

/// `bash <scripts/launcher> <args>` with `TERRAFORMING_BIN_DIR` = `dir`, stdin closed.
fn launch_with(dir: &Path, cwd: &Path, launcher: &str, args: &[&str]) -> Output {
    Command::new("bash")
        .arg(launcher_path(launcher))
        .args(args)
        .env("TERRAFORMING_BIN_DIR", dir)
        .env_remove("TERRAFORMING_OWNER_PATH")
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn launch(cwd: &Path, launcher: &str, args: &[&str]) -> Output {
    launch_with(&bin_dir(), cwd, launcher, args)
}

/// `launch` whose child runs with `PATH` = `tools` alone.
fn launch_on_path(cwd: &Path, launcher: &str, args: &[&str], tools: &Path) -> Output {
    Command::new(on_path("bash"))
        .arg(launcher_path(launcher))
        .args(args)
        .env("TERRAFORMING_BIN_DIR", bin_dir())
        .env_remove("TERRAFORMING_OWNER_PATH")
        .env("PATH", tools)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// `declare-budget` asks `systemctl show easy-vllm-memwatch.service` for the watchdog's trip threshold. The child's `PATH`
/// is a directory of the test holding a stand-in `systemctl` and nothing else, so no host unit is asked.
fn fake_systemctl(dir: &Path, body: &str) {
    install_script(&dir.join("systemctl"), &format!("#!/bin/sh\n{body}\n"));
}

/// Every node's `events/*.jsonl` lines, parsed.
fn node_events(node: &Path) -> Vec<Json> {
    let mut events = Vec::new();
    for e in std::fs::read_dir(node.join("events")).unwrap().flatten() {
        if e.path().extension().is_some_and(|x| x == "jsonl") {
            for line in std::fs::read_to_string(e.path())
                .unwrap()
                .lines()
                .filter(|l| !l.trim().is_empty())
            {
                events.push(Json::parse(line).unwrap());
            }
        }
    }
    events
}

/// `env` from `PATH`, an executable ELF that prints the environment it is started with (the launchers start only ELF files).
fn env_program() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&path)
        .map(|d| d.join("env"))
        .find(|p| p.is_file() && std::fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o111 != 0))
        .expect("env on PATH")
}

/// Every launcher exists; a `TERRAFORMING_BIN_DIR` without the executable is exit 127 with nothing on stdout; the launcher
/// exports `TERRAFORMING_OWNER_PATH` = its own path to the program it starts; with this build the bin starts (`--help`).
#[test]
fn launchers_bin_dir_override_and_owner_path() {
    let s = scratch("launch");
    let empty = s.0.join("empty");
    let probe = s.0.join("probe");
    std::fs::create_dir_all(&empty).unwrap();
    std::fs::create_dir_all(&probe).unwrap();
    for launcher in LAUNCHERS {
        let path = launcher_path(launcher);
        assert!(path.is_file(), "{launcher}");
        let out = launch_with(&empty, &s.0, launcher, &["--help"]);
        assert_eq!(out.status.code(), Some(127), "{launcher}: no executable");
        assert_eq!(text(&out.stdout), "", "{launcher}");
        std::os::unix::fs::symlink(env_program(), probe.join(stem(launcher))).unwrap();
        let out = launch_with(&probe, &s.0, launcher, &[]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{launcher}: {}",
            text(&out.stderr)
        );
        let env = text(&out.stdout);
        let owner = env
            .lines()
            .find_map(|l| l.strip_prefix("TERRAFORMING_OWNER_PATH="))
            .unwrap_or_else(|| panic!("{launcher}: {env}"));
        assert_eq!(
            std::fs::canonicalize(owner).unwrap(),
            path.canonicalize().unwrap(),
            "{launcher}"
        );
        let out = launch(&s.0, launcher, &["--help"]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{launcher} --help: {}",
            text(&out.stderr)
        );
    }
}

/// The subcommands and long options the documents and consumers name are part of the parser: `--help` (of the launcher
/// or the subcommand) is exit 0 and lists them.
#[test]
fn documented_subcommands_and_long_options() {
    let s = scratch("argv");
    let table: [(&str, &[&str], &[&str]); 15] = [
        (
            "check_sub_hint_equip.sh",
            &[],
            &[
                "--clone",
                "--remote-url",
                "--self-test",
                "--push-transport",
                "--narrow-env-mode",
                "--sub-workspace-shared",
            ],
        ),
        (
            "node_blackbox/blackbox_session.sh",
            &[],
            &[
                "--node-dir",
                "--self-test",
                "start",
                "stop",
                "declare-budget",
                "budget-status",
                "renew-budget",
                "budget-defaults",
                "clear-budget",
                "budget-skip",
                "budget-block",
            ],
        ),
        (
            "node_blackbox/blackbox_session.sh",
            &["declare-budget"],
            &[
                "--mem-total-mib",
                "--weights-mib",
                "--kv-mib",
                "--overhead-mib",
                "--ttl-s",
                "--expected-load-s",
                "--label",
                "--now",
            ],
        ),
        (
            "node_blackbox/blackbox_session.sh",
            &["renew-budget"],
            &["--ttl-s", "--expect-label", "--now"],
        ),
        (
            "node_blackbox/blackbox_session.sh",
            &["budget-defaults"],
            &["--field"],
        ),
        (
            "node_blackbox/blackbox_session.sh",
            &["budget-block"],
            &["--stage", "--reason", "--label", "--detail", "--now"],
        ),
        (
            "node_blackbox/blackbox_session.sh",
            &["budget-skip"],
            &["--reason", "--label", "--now"],
        ),
        (
            "node_blackbox/blackbox_session.sh",
            &["start"],
            &[
                "--session-id",
                "--topology",
                "--tp",
                "--config-file",
                "--model",
                "--model-path",
                "--now",
                "--image",
            ],
        ),
        (
            "node_blackbox/blackbox_session.sh",
            &["stop"],
            &["--session-id", "--now"],
        ),
        (
            "node_blackbox/blackbox_session.sh",
            &["clear-budget"],
            &["--now"],
        ),
        (
            "node_blackbox/blackbox_session.sh",
            &["budget-status"],
            &["--now"],
        ),
        (
            "node_blackbox/blackbox_eta.sh",
            &[],
            &[
                "--node-dir",
                "--emit-params",
                "--set",
                "--explain",
                "--mem-total-mib",
                "--self-test",
            ],
        ),
        (
            "node_blackbox/blackbox_thermal.sh",
            &[],
            &[
                "--emit-params",
                "--set",
                "--explain",
                "--gpu-model",
                "--self-test",
            ],
        ),
        (
            "node_blackbox/regen_envelope.sh",
            &[],
            &[
                "regen",
                "check-keys",
                "staleness",
                "--node-dir",
                "--self-test",
            ],
        ),
        (
            "node_blackbox/regen_envelope.sh",
            &["staleness"],
            &["--now", "--max-age-days"],
        ),
    ];
    for (launcher, sub, options) in table {
        let mut args: Vec<&str> = sub.to_vec();
        args.push("--help");
        let out = launch(&s.0, launcher, &args);
        let help = text(&out.stdout);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{launcher} {sub:?}: {}",
            text(&out.stderr)
        );
        for o in options {
            assert!(
                help.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                    .any(|w| w == *o),
                "{launcher} {sub:?} lacks {o}:\n{help}"
            );
        }
    }
    let out = launch(
        &s.0,
        "node_blackbox/blackbox_session.sh",
        &["--bogus-option"],
    );
    assert_eq!(
        (out.status.code(), text(&out.stdout).as_str()),
        (Some(2), "")
    );
}

/// harness_permission_probe reads `services.*.build` out of a compose file whose services get it from `<<: *gpu-common`
/// (the shape of `output/<topology>/docker-compose.yaml`): the reader's merge keeps that read.
#[test]
fn compose_build_comes_through_the_merge_key() {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "terraforming-compose-merge-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    write(
        &dir.join("output/single/docker-compose.yaml"),
        "x-gpu-common: &gpu-common\n  build:\n    context: .\n    dockerfile: Dockerfile.source-build\n  runtime: nvidia\nservices:\n  vllm:\n    <<: *gpu-common\n    container_name: v\n",
    );
    let files = terraforming_runtime::harness_permission_probe::build_files(&dir, "single")
        .ok()
        .flatten();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        files,
        Some(vec![
            "docker-compose.yaml".to_string(),
            "requirements.txt".to_string(),
            "Dockerfile.source-build".to_string()
        ])
    );
}

/// The check lines of a self-test's merged output: (`[PASS] …` or `PASS …` lines, `[FAIL] …` or `FAIL …` lines).
fn check_lines(out: &str) -> (usize, usize) {
    let starts = |l: &str, word: &str| {
        l.starts_with(&format!("[{word}]")) || l.starts_with(&format!("{word} "))
    };
    let lines: Vec<&str> = out.lines().map(str::trim_start).collect();
    (
        lines.iter().filter(|l| starts(l, "PASS")).count(),
        lines.iter().filter(|l| starts(l, "FAIL")).count(),
    )
}

/// Exit 0 and, for a self-test that prints one line per check, at least the checks it has at base and no failed one
/// (a shrunken self-test still exits 0, so its exit code alone would not show it; 0 = no check lines are printed).
fn assert_self_test(what: &str, out: &Output, min_checks: usize) {
    let merged = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert_eq!(out.status.code(), Some(0), "{what}:\n{merged}");
    let (passed, failed) = check_lines(&merged);
    assert!(
        passed >= min_checks && failed == 0,
        "{what}: {passed} passed (base {min_checks}), {failed} failed:\n{merged}"
    );
}

/// policy-distribution, policy-selftest and verify_node_blackbox.sh run these through the launchers and need exit 0.
/// (`blackbox_collect --self-test` runs in `blackbox_daemons_run_as_installed`, away from the host's container and GPU
/// tools.)
#[test]
fn consumer_self_tests_pass() {
    let s = scratch("selftest");
    for (launcher, min_checks) in [
        ("check_sub_hint_equip.sh", 22),
        ("node_blackbox/agent_guard.sh", 45),
        ("node_blackbox/blackbox_eta.sh", 79),
        ("node_blackbox/blackbox_events.sh", 42),
        ("node_blackbox/blackbox_session.sh", 69),
        ("node_blackbox/blackbox_thermal.sh", 46),
        ("node_blackbox/logs_lifecycle.sh", 29),
        ("node_blackbox/regen_envelope.sh", 37),
        ("node_blackbox/seed_from_journal.sh", 13),
    ] {
        assert_self_test(
            &format!("{launcher} --self-test"),
            &launch(&s.0, launcher, &["--self-test"]),
            min_checks,
        );
    }
}

#[test]
fn blackbox_session_refuses_unreadable_budget_without_rewriting_it() {
    let s = scratch("unreadable-budget");
    let budget = s.0.join("serve_budget.env");
    let original = b"# \xff\nfloor_mib=40000\nexpires_epoch=1785463200\nlabel=model-a\n";
    std::fs::write(&budget, original).unwrap();
    let out = launch(
        &s.0,
        "node_blackbox/blackbox_session.sh",
        &[
            "--node-dir",
            s.0.to_str().unwrap(),
            "declare-budget",
            "--mem-total-mib",
            "124610",
            "--weights-mib",
            "13123",
            "--kv-mib",
            "8192",
            "--overhead-mib",
            "12265",
            "--ttl-s",
            "7200",
            "--label",
            "model-b",
            "--now",
            "2026-07-31T00:10:00Z",
        ],
    );
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(out.stdout.is_empty());
    assert!(err.starts_with("기존 예산 선언을 읽지 못했다"), "{err}");
    assert_eq!(std::fs::read(budget).unwrap(), original);
    let event = std::fs::read_to_string(s.0.join("events/2026-07.jsonl")).unwrap();
    let event = Json::parse(event.trim_end()).unwrap();
    assert_eq!(event.at("kind").str(), Some("budget_declare_rejected"));
    assert_eq!(event.at("reason").str(), Some(err.trim_end()));
}

/// The `"label": *"…"` sed of budget_renew_loop.sh:145 (label charset `[A-Za-z0-9._-]{1,64}`).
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

/// `blackbox_session --node-dir D …`, the serving-budget declaration of the serve and bench scripts.
/// The node's watchdog unit cannot be queried here (the stand-in `systemctl` exits 1): the declaration goes through.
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
    let now = "2026-11-18T03:00:00Z";
    // budget-defaults --field ttl_s: ASCII digits only (run_trial_session.rs, budget_renew_loop.sh)
    let out = bs(&["budget-defaults", "--field", "ttl_s"]);
    let ttl = text(&out.stdout);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        !ttl.trim_end().is_empty() && ttl.trim_end().bytes().all(|b| b.is_ascii_digit()),
        "{ttl:?}"
    );
    // budget-status: rc 3 = not declared
    let out = bs(&["budget-status", "--now", now]);
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(
        Json::parse(&text(&out.stdout)).unwrap().at("declared"),
        &Json::Bool(false)
    );
    // declare-budget writes serve_budget.env (`floor_mib=`, `expires_epoch=`, `label=` lines read by sed)
    let out = bs(&[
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
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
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
    // budget-status: JSON with `floor_mib` (int) and `label`, which the shell reads with its sed
    let out = bs(&["budget-status", "--now", now]);
    assert_eq!(out.status.code(), Some(0));
    let status = text(&out.stdout);
    let doc = Json::parse(&status).unwrap();
    assert_eq!(doc.at("floor_mib"), &Json::Num("997000".into()));
    assert_eq!(doc.at("label").str(), Some("model-a"));
    assert_eq!(sed_label(&status).as_deref(), Some("model-a"), "{status}");
    // renew-budget: 0 for the expected label, 3 when another declaration replaced it
    let out = bs(&[
        "renew-budget",
        "--ttl-s",
        "600",
        "--expect-label",
        "model-a",
        "--now",
        "2026-11-18T03:05:00Z",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let out = bs(&[
        "renew-budget",
        "--ttl-s",
        "600",
        "--expect-label",
        "model-b",
        "--now",
        "2026-11-18T03:06:00Z",
    ]);
    assert_eq!(out.status.code(), Some(3));
    // budget-block / budget-skip are recorded (exit 0); start / stop a session
    assert_eq!(
        bs(&[
            "budget-block",
            "--stage",
            "preflight_ceiling",
            "--reason",
            "arm_ceiling_below_min",
            "--label",
            "model-a",
            "--now",
            now
        ])
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        bs(&[
            "budget-skip",
            "--reason=no-budget",
            "--label",
            "model-a",
            "--now",
            now
        ])
        .status
        .code(),
        Some(0)
    );
    let out = bs(&[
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
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    let out = bs(&[
        "stop",
        "--session-id",
        "sess-1",
        "--now",
        "2026-11-18T03:10:00Z",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    // the data hint-publisher `e2.rs` reads: the session file (`session_id`, `started_utc`, `stopped_utc`,
    // `config_file`, `topology`) and the node's events (`kind` serve_start / serve_stop with `session_id`, `source` =
    // blackbox_session and, on the start, `topology`; budget_declare with the same `source`)
    let session =
        Json::parse(&std::fs::read_to_string(node.join("sessions/sess-1.json")).unwrap()).unwrap();
    for (key, value) in [
        ("session_id", "sess-1"),
        ("started_utc", now),
        ("stopped_utc", "2026-11-18T03:10:00Z"),
        ("config_file", "cfg-1"),
        ("topology", "single"),
    ] {
        assert_eq!(session.at(key).str(), Some(value), "{key}: {session:?}");
    }
    let mut events = Vec::new();
    for e in std::fs::read_dir(node.join("events")).unwrap().flatten() {
        if e.path().extension().is_some_and(|x| x == "jsonl") {
            for line in std::fs::read_to_string(e.path())
                .unwrap()
                .lines()
                .filter(|l| !l.trim().is_empty())
            {
                events.push(Json::parse(line).unwrap());
            }
        }
    }
    for kind in ["serve_start", "serve_stop"] {
        let ev = events
            .iter()
            .find(|e| e.at("kind").str() == Some(kind))
            .unwrap_or_else(|| panic!("no {kind}: {events:?}"));
        assert_eq!(ev.at("session_id").str(), Some("sess-1"), "{kind}");
        assert_eq!(ev.at("source").str(), Some("blackbox_session"), "{kind}");
    }
    let start = events
        .iter()
        .find(|e| e.at("kind").str() == Some("serve_start"))
        .unwrap();
    assert_eq!(start.at("topology").str(), Some("single"));
    let declared = events
        .iter()
        .find(|e| e.at("kind").str() == Some("budget_declare"))
        .unwrap_or_else(|| panic!("no budget_declare: {events:?}"));
    assert_eq!(declared.at("source").str(), Some("blackbox_session"));
    // the declaration's numbers (e2.rs `_EVENT_DETAIL_FIELDS`; `mem_total_mib` is the runner's measurement, :529-538)
    assert_eq!(declared.at("label").str(), Some("model-a"));
    for (key, value) in [
        ("floor_mib", "997000"),
        ("weights_mib", "1000"),
        ("kv_mib", "1000"),
        ("overhead_mib", "1000"),
        ("mem_total_mib", "1000000"),
    ] {
        assert_eq!(
            declared.at(key),
            &Json::Num(value.into()),
            "{key}: {declared:?}"
        );
    }
    // clear-budget removes the declaration
    assert_eq!(bs(&["clear-budget", "--now", now]).status.code(), Some(0));
    assert_eq!(bs(&["budget-status", "--now", now]).status.code(), Some(3));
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

/// `blackbox_eta --emit-params F` and `blackbox_thermal --emit-params F [--gpu-model]` write the shell constants the
/// watchdogs source and budget_preflight parses; `--explain` (with `--set`) is exit 0; `--print-uncalibrated` prints the
/// comma-joined uncalibrated keys (empty = none) with exit 0.
#[test]
fn eta_and_thermal_params_files() {
    let s = scratch("params");
    let node = s.0.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let eta = s.0.join("eta_params.env");
    let out = launch(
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
    // no band, no file: the engine has no default for it (plan_26120817 D12)
    let unbanded = s.0.join("eta_params_noband.env");
    let out = launch(
        &s.0,
        "node_blackbox/blackbox_eta.sh",
        &[
            "--emit-params",
            unbanded.to_str().unwrap(),
            "--mem-total-mib",
            "1",
        ],
    );
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("abs_band_mib 미지정"),
        "{}",
        text(&out.stderr)
    );
    assert!(
        !unbanded.exists(),
        "a parameter file without the band is not written"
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
        assert!(
            v != "UNSET" && !v.is_empty() && v.parse::<f64>().is_ok(),
            "{k}={v:?}"
        );
    }
    // budget_preflight.rs parses these lines as `KEY=<int>`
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
    let out = launch(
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
        let out = launch(&s.0, "node_blackbox/blackbox_thermal.sh", &args);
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
    let out = launch(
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
    let out = launch(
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

/// multinode_serve_smoke.sh: `regen_envelope --node-dir D staleness --now T --max-age-days N` (2>&1 shown as a warning,
/// exit ignored) runs and says something about an absent or old envelope.
#[test]
fn regen_envelope_staleness_runs() {
    let s = scratch("stale");
    let node = s.0.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let out = launch(
        &s.0,
        "node_blackbox/regen_envelope.sh",
        &[
            "--node-dir",
            node.to_str().unwrap(),
            "staleness",
            "--now",
            "2026-11-18T03:00:00Z",
            "--max-age-days",
            "14",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(!format!("{}{}", text(&out.stdout), text(&out.stderr))
        .trim()
        .is_empty());
}

/// `bb_host verify`: `hostsafety::verify::carried_proof` returns the carried `capture_proven` object, converts a
/// schema-1 post record, and returns `null` for anything else.
#[test]
fn bb_capture_proven_carry_forward() {
    let s = scratch("proven");
    let run = |body: Option<&str>| {
        let f = s.0.join("capture_verified.json");
        match std::fs::remove_file(&f) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => panic!("remove capture fixture {}: {e}", f.display()),
        }
        if let Some(b) = body {
            write(&f, b);
        }
        let line = terraforming_runtime::hostsafety::verify::carried_proof(&f);
        Json::parse(&line).unwrap()
    };
    let doc = run(Some(
        r#"{"schema_version": 2, "capture_proven": {"proven_utc": "2026-11-01T00:00:00Z", "pass": 28, "fail": 0, "pending": 0}}"#,
    ));
    assert_eq!(doc.at("pass"), &Json::Num("28".into()));
    assert_eq!(doc.at("proven_utc").str(), Some("2026-11-01T00:00:00Z"));
    let doc = run(Some(
        r#"{"mode": "post", "verified_utc": "2026-10-01T00:00:00Z", "pass": 2, "fail": 0, "pending": 1}"#,
    ));
    assert_eq!(doc.keys(), ["proven_utc", "pass", "fail", "pending"]);
    assert_eq!(doc.at("proven_utc").str(), Some("2026-10-01T00:00:00Z"));
    assert_eq!(doc.at("pass"), &Json::Num("2".into()));
    assert_eq!(doc.at("pending"), &Json::Num("1".into()));
    assert_eq!(run(Some(r#"{"mode": "check"}"#)), Json::Null);
    assert_eq!(run(Some("not json")), Json::Null);
    assert_eq!(run(None), Json::Null);
}

/// build_rust_packages.sh: `rust_package_check METADATA_JSON CRATE_DIR` — exit 0 and one JSON line (`package`,
/// `normal_bins`, `normal_bin_count`, `libraries`) when every normal bin is an executable ELF under `target/release` and
/// every library has its `.rlib`; exit 1 otherwise.
#[test]
fn rust_package_check_summary_and_failure() {
    let s = scratch("pkgcheck");
    let krate = s.0.join("crate");
    write(&krate.join("Cargo.toml"), "[package]\nname = \"demo\"\n");
    std::fs::create_dir_all(krate.join("target/release")).unwrap();
    std::os::unix::fs::symlink(
        env!("CARGO_BIN_EXE_rust_package_check"),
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
    let doc = Json::parse(&text(&out.stdout)).unwrap();
    assert_eq!(doc.at("package").str(), Some("demo"));
    assert_eq!(doc.at("normal_bins").strs(), ["demo_tool"]);
    assert_eq!(doc.at("normal_bin_count"), &Json::Num("1".into()));
    assert_eq!(doc.at("libraries").strs(), ["demo"]);
    write(&meta, &body(&["demo_tool", "missing_tool"]));
    let out = check();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stdout), "");
}

/// The first `name` on this process's `PATH`.
fn on_path(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{name} on PATH"))
}

/// The effective user id of this process (`/proc/self/status`).
fn euid() -> u32 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("Uid:")).unwrap();
    line.split_whitespace().nth(2).unwrap().parse().unwrap()
}

/// `bb_host install` (launcher install_node_blackbox.sh) copies the daemons' ELFs into `/usr/local/sbin`
/// (`units::BLACKBOX_ASSETS`) and its systemd units (`units::blackbox_units`) start the copies with no launcher;
/// `bb_host verify` (launcher verify_node_blackbox.sh) runs each installed copy of `verify::DEPLOYED_EXEC` with
/// `--self-test` from `/` (exit 0 = deployed). The asset table, the units' `ExecStart` values and that list are fixed as
/// the Rust sources hold them, then each is run the way the unit runs it: the ELF copied (not linked) into a scratch `sbin/`, cwd `/`,
/// argv[0] the installed path, neither `TERRAFORMING_OWNER_PATH` nor `TERRAFORMING_BIN_DIR` — the copy's place does not
/// lead to the repository — and a scratch node directory as the installer prepares it (`samples`·`events`·`rollup`).
/// `PATH` holds only `date` (the lifecycle units' `$(date -u …)`): the host's container, GPU and journal tools are not
/// reached, and the samplers record those columns as absent. The collector (`--interval 1`, a `Restart=always` service)
/// records samples until it is interrupted (SIGINT ends it with exit 0); lifecycle then regen run through `sh -c` with
/// the units' command text, and regen writes the node's `envelope.json`.
#[test]
fn blackbox_daemons_run_as_installed() {
    let s = scratch("installed");
    // The installer is `bb_host install`; its asset table and unit texts are read from the Rust source of truth.
    use terraforming_runtime::hostsafety::units;
    for (name, exe) in [
        ("easy-vllm-bb-collect", "blackbox_collect"),
        ("easy-vllm-bb-eta", "blackbox_eta"),
        ("easy-vllm-bb-events", "blackbox_events"),
        ("easy-vllm-bb-lifecycle", "logs_lifecycle"),
        ("easy-vllm-bb-regen-envelope", "regen_envelope"),
        ("easy-vllm-bb-watchdog", "blackbox_watchdog"),
        ("easy-vllm-bb-tp-watchdog", "blackbox_watchdog"),
        ("vllm-drop-caches", "vllm_drop_caches"),
    ] {
        assert!(
            units::BLACKBOX_ASSETS.contains(&(name, exe)),
            "bb_host install lacks the copy {exe} -> {name}"
        );
    }
    let unit_texts = units::blackbox_units("$BIN", "$ETC", "$NODE_DIR", "$MANIFEST", "");
    let execs: Vec<&str> = unit_texts
        .iter()
        .flat_map(|(_, u)| units::exec_starts(u))
        .collect();
    for exec in [
        "$BIN/easy-vllm-bb-collect --node-dir $NODE_DIR --interval 1",
        "$BIN/easy-vllm-bb-events --node-dir $NODE_DIR",
        "$BIN/easy-vllm-bb-watchdog mem @vllm 1",
        "$BIN/easy-vllm-bb-tp-watchdog thermal @vllm 1",
        r#"/bin/sh -c '$BIN/easy-vllm-bb-lifecycle --node-dir $NODE_DIR --now "$(date -u +%%Y-%%m-%%dT%%H:%%M:%%SZ)" --apply'"#,
        r#"/bin/sh -c '$BIN/easy-vllm-bb-regen-envelope --node-dir $NODE_DIR regen --now "$(date -u +%%Y-%%m-%%dT%%H:%%M:%%SZ)" --manifest $MANIFEST'"#,
    ] {
        assert!(
            execs.contains(&exec),
            "bb_host install units lack ExecStart={exec}: {execs:?}"
        );
    }
    // The verifier (`bb_host verify`, launcher verify_node_blackbox.sh) runs these installed copies' self-tests from `/`.
    assert_eq!(
        terraforming_runtime::hostsafety::verify::DEPLOYED_EXEC,
        [
            "easy-vllm-bb-eta",
            "easy-vllm-bb-collect",
            "easy-vllm-bb-events",
            "easy-vllm-bb-lifecycle",
            "easy-vllm-bb-regen-envelope"
        ],
        "bb_host verify: the installed copies"
    );

    let sbin = s.0.join("sbin");
    let tools = s.0.join("tools");
    std::fs::create_dir_all(&sbin).unwrap();
    std::fs::create_dir_all(&tools).unwrap();
    std::os::unix::fs::symlink(on_path("date"), tools.join("date")).unwrap();
    for (name, exe) in [
        ("collect", env!("CARGO_BIN_EXE_blackbox_collect")),
        ("eta", env!("CARGO_BIN_EXE_blackbox_eta")),
        ("events", env!("CARGO_BIN_EXE_blackbox_events")),
        ("lifecycle", env!("CARGO_BIN_EXE_logs_lifecycle")),
        ("regen-envelope", env!("CARGO_BIN_EXE_regen_envelope")),
    ] {
        // `install -m 0755`, as the installer copies them; a copy written by this process could still be open for
        // writing in a child another check thread is forking, and executing it would fail with ETXTBSY
        let to = sbin.join(format!("easy-vllm-bb-{name}"));
        let st = Command::new(on_path("install"))
            .arg("-m")
            .arg("0755")
            .arg(exe)
            .arg(&to)
            .stdin(Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "install {exe} {to:?}");
    }
    // (the installed eta copy has one check fewer than through its launcher: the legacy-watchdog cross-check needs the
    // repository and reports itself skipped)
    let installed = |cmd: &mut Command| {
        cmd.current_dir("/")
            .env_remove("TERRAFORMING_OWNER_PATH")
            .env_remove("TERRAFORMING_BIN_DIR")
            .env("PATH", &tools)
            .stdin(Stdio::null());
    };
    for (name, min_checks) in [
        ("eta", 78),
        ("collect", 47),
        ("events", 42),
        ("lifecycle", 29),
        ("regen-envelope", 37),
    ] {
        let mut c = Command::new(sbin.join(format!("easy-vllm-bb-{name}")));
        installed(c.arg("--self-test"));
        assert_self_test(
            &format!("installed easy-vllm-bb-{name} --self-test"),
            &c.output().unwrap(),
            min_checks,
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
    // the collector unit: samples every second until stopped
    if euid() == 0 {
        eprintln!("blackbox_daemons_run_as_installed: as root the collector would also write the kernel log (/dev/kmsg); its unit command is not run");
    } else {
        let log = s.0.join("collect.log");
        let mut c = Command::new(sbin.join("easy-vllm-bb-collect"));
        installed(c.args(["--node-dir", n, "--interval", "1"]));
        let mut child = c
            .stdout(std::fs::File::create(&log).unwrap())
            .stderr(std::fs::File::create(s.0.join("collect.err")).unwrap())
            .spawn()
            .unwrap();
        let sampled = || {
            std::fs::read_dir(node.join("samples"))
                .unwrap()
                .flatten()
                .any(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| t.lines().count() >= 2))
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut exited = None;
        while !sampled() && std::time::Instant::now() < deadline {
            // a collector that ended by itself has been reaped: it is not signalled (its pid may be another process's now)
            if let Some(st) = child.try_wait().unwrap() {
                exited = Some(st);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let rows_seen = sampled();
        let errors = || std::fs::read_to_string(s.0.join("collect.err")).unwrap_or_default();
        let status = match exited {
            Some(st) => st,
            None => {
                let kill = Command::new(on_path("kill"))
                    .args(["-INT", &child.id().to_string()])
                    .status()
                    .unwrap();
                assert!(kill.success(), "{}", errors());
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
                loop {
                    if let Some(st) = child.try_wait().unwrap() {
                        break st;
                    }
                    assert!(
                        std::time::Instant::now() < deadline,
                        "the collector did not stop on SIGINT: {}",
                        errors()
                    );
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        };
        assert!(rows_seen, "no sample row ({status:?}): {}", errors());
        assert_eq!(status.code(), Some(0), "{}", errors());
        let day = std::fs::read_dir(node.join("samples"))
            .unwrap()
            .flatten()
            .next()
            .unwrap()
            .path();
        assert_eq!(
            std::fs::read_to_string(&day).unwrap().lines().next(),
            Some(SAMPLES_HEADER),
            "{day:?}"
        );
    }
    // the events unit (oneshot)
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
    // the lifecycle unit's two ExecStart lines, in order, through sh -c with the unit's command text
    for unit_command in [
        format!(
            r#"{}/easy-vllm-bb-lifecycle --node-dir {n} --now "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --apply"#,
            sbin.display()
        ),
        format!(
            r#"{}/easy-vllm-bb-regen-envelope --node-dir {n} regen --now "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --manifest {m}"#,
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
    let envelope =
        Json::parse(&std::fs::read_to_string(node.join("envelope.json")).unwrap()).unwrap();
    assert_eq!(envelope.kind(), "object");
}

/// A text argument that is not UTF-8 (types.md 2절): where base already refuses it — an option with closed choices — the
/// refusal is a usage error, exit 2 with nothing on stdout; the same command line with a valid choice is not exit 2.
#[test]
fn non_utf8_choice_arguments_are_usage_errors() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;
    let s = scratch("nonutf8");
    let node = s.0.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let n = node.to_str().unwrap();
    for (launcher, args, option, valid) in [
        (
            "node_blackbox/blackbox_session.sh",
            vec!["--node-dir", n, "budget-defaults"],
            "--field",
            "ttl_s",
        ),
    ] {
        let run = |value: &OsStr| {
            let mut all: Vec<OsString> = args.iter().map(OsString::from).collect();
            all.extend([OsString::from(option), value.to_os_string()]);
            Command::new("bash")
                .arg(launcher_path(launcher))
                .args(&all)
                .env("TERRAFORMING_BIN_DIR", bin_dir())
                .env_remove("TERRAFORMING_OWNER_PATH")
                .current_dir(&s.0)
                .stdin(Stdio::null())
                .output()
                .unwrap()
        };
        let out = run(OsStr::from_bytes(b"\xff"));
        assert_eq!(
            (out.status.code(), text(&out.stdout).as_str()),
            (Some(2), ""),
            "{launcher} {option}: {}",
            text(&out.stderr)
        );
        assert_ne!(
            run(OsStr::new(valid)).status.code(),
            Some(2),
            "{launcher} {option} {valid}"
        );
    }
}

/// The header line of the collector's sample CSV (`blackbox_collect.rs:22-23` `CSV_HEADER`): the column order the readers
/// count on.
const SAMPLES_HEADER: &str =
    "ts,mem_avail,mem_rate,gpu_temp,gpu_pwr,gpu_sm,gpu_util,gpu_mem,load1,ctr_n,soc_temp,soc_zone";

/// The UTC calendar date `YYYY-MM-DD` of an epoch second (days to a proleptic Gregorian date).
fn utc_date(epoch: i64) -> String {
    let z = epoch.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// An executable script at `to`, made by `install -m 0755` from a source file beside it: a file this process wrote and
/// executes at once could still be open for writing in a child another check thread is forking (ETXTBSY).
fn install_script(to: &Path, body: &str) {
    let source = to.with_file_name(format!(
        ".{}.source",
        to.file_name().unwrap().to_str().unwrap()
    ));
    write(&source, body);
    let st = Command::new(on_path("install"))
        .arg("-m")
        .arg("0755")
        .arg(&source)
        .arg(to)
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(st.success(), "install {to:?}");
}

/// The collector's sample CSV (consumers.md 「영속 데이터」 블랙박스 표본 CSV) `<node_dir>/samples/<UTC date>.csv`: the header
/// line once, then one row per sample, written and flushed at once. Its readers: thermal_watchdog.sh:127-143 (`tail -c
/// 8192 | awk -F,` keeps the last row whose first field is an integer and that has at least five fields, and takes the
/// fifth, `gpu_pwr`, for its kill rule), :503 (today's file by its UTC date), install_node_blackbox.sh:659-664 (today's
/// file is not empty), verify_node_blackbox.sh:315-320 (the file grows between two looks). The collector runs as its unit
/// runs it (the ELF, cwd `/`, no owner path, `--node-dir D --interval 1`) with `--max-samples 3 --no-kmsg`; `PATH` holds
/// `date`, `sleep` and a stand-in `nvidia-smi` script in the scratch directory that prints one query row a second (so
/// `gpu_pwr` has a value) and no container tool (`ctr_n` stays empty). While it runs the file is looked at: every look
/// ends with a whole line and the rows come one by one. The watchdog's own `tp_read_gpu` function, taken from the
/// script, reads the file.
#[test]
fn blackbox_samples_csv_rows_the_watchdog_reads() {
    let s = scratch("samples");
    let tools = s.0.join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    for name in ["date", "sleep"] {
        std::os::unix::fs::symlink(on_path(name), tools.join(name)).unwrap();
    }
    // the query stream the collector reads (`--query-gpu=… --format=csv,noheader,nounits -l 1`), one row a second
    install_script(
        &tools.join("nvidia-smi"),
        "#!/bin/sh\nwhile :; do echo '45, 87.25, 2400, 50, 1234'; sleep 1; done\n",
    );
    let node = s.0.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let samples = node.join("samples");
    let err = s.0.join("collect.err");
    let mut child = Command::new(env!("CARGO_BIN_EXE_blackbox_collect"))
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
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&err).unwrap())
        .spawn()
        .unwrap();
    let files = || -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(&samples)
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        v.sort();
        v
    };
    let errors = || std::fs::read_to_string(&err).unwrap_or_default();
    // the looks while it runs: (lines of the sample files, every file ends with a whole line)
    let mut looks: Vec<(usize, bool)> = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the collector did not end after three samples: {}",
            errors()
        );
        let texts: Vec<String> = files()
            .iter()
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .collect();
        if !texts.is_empty() {
            looks.push((
                texts.iter().map(|t| t.lines().count()).sum(),
                texts.iter().all(|t| t.is_empty() || t.ends_with('\n')),
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(0), "{}", errors());
    let files = files();
    assert!(!files.is_empty() && files.len() <= 2, "{files:?}");
    let mut rows: Vec<Vec<String>> = Vec::new();
    for file in &files {
        let body = std::fs::read_to_string(file).unwrap();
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
                format!("{}.csv", utc_date(fields[0].parse().unwrap())),
                name,
                "a row's file is the UTC date of its ts"
            );
            rows.push(fields);
        }
    }
    assert_eq!(rows.len(), 3, "{rows:?}");
    let last = rows.last().unwrap();
    assert_eq!(last[4], "87.25", "gpu_pwr is the fifth field: {last:?}");
    assert!(
        looks.iter().all(|(_, whole)| *whole),
        "a look saw a partial row: {looks:?}"
    );
    assert!(looks.windows(2).all(|w| w[0].0 <= w[1].0), "{looks:?}");
    let total = files.len() + rows.len();
    assert!(
        looks.iter().any(|(n, _)| *n > 0 && *n < total),
        "the rows came one at a time, each flushed: {looks:?}"
    );
    // the thermal watchdog's reader: GPU_TS = the last row's ts, GPU_PWR_DW = round(gpu_pwr × 10)
    let (ts, pwr_dw) = terraforming_runtime::hostsafety::thermal_watchdog::read_gpu(
        files.last().unwrap().to_str().unwrap(),
    );
    assert_eq!((ts.to_string(), pwr_dw), (last[0].clone(), 873));
}


/// A small RFC 8259 reader for the contract checks: the fixed surface is the parsed value (L2), so the checks read the
/// output as JSON instead of comparing bytes. Numbers keep their source text; no dependency of the crate is used.
mod json {
    // Each crate's checks use a different part of this shared reader.

    #[derive(Debug, Clone, PartialEq)]
    pub enum Json {
        Null,
        Bool(bool),
        Num(String),
        Str(String),
        Arr(Vec<Json>),
        Obj(Vec<(String, Json)>),
    }

    impl Json {
        pub fn parse(text: &str) -> Result<Json, String> {
            let mut r = Reader {
                b: text.as_bytes(),
                i: 0,
            };
            let v = r.value()?;
            r.ws();
            if r.i != r.b.len() {
                return Err(format!("text after the JSON value at byte {}", r.i));
            }
            Ok(v)
        }
        pub fn get(&self, key: &str) -> Option<&Json> {
            match self {
                Json::Obj(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
                _ => None,
            }
        }
        /// `self[key]`, failing the check when the key is absent.
        pub fn at(&self, key: &str) -> &Json {
            self.get(key)
                .unwrap_or_else(|| panic!("key {key:?} missing in {self:?}"))
        }
        pub fn keys(&self) -> Vec<&str> {
            match self {
                Json::Obj(m) => m.iter().map(|(k, _)| k.as_str()).collect(),
                _ => Vec::new(),
            }
        }
        pub fn str(&self) -> Option<&str> {
            match self {
                Json::Str(s) => Some(s),
                _ => None,
            }
        }
        pub fn arr(&self) -> Option<&[Json]> {
            match self {
                Json::Arr(a) => Some(a),
                _ => None,
            }
        }
        /// The JSON type name: null, bool, number, string, array, object.
        pub fn kind(&self) -> &'static str {
            match self {
                Json::Null => "null",
                Json::Bool(_) => "bool",
                Json::Num(_) => "number",
                Json::Str(_) => "string",
                Json::Arr(_) => "array",
                Json::Obj(_) => "object",
            }
        }
        /// A list of strings (e.g. `reason_codes`), failing the check on any other shape.
        pub fn strs(&self) -> Vec<String> {
            let items = self
                .arr()
                .unwrap_or_else(|| panic!("not an array: {self:?}"));
            items
                .iter()
                .map(|v| {
                    v.str()
                        .unwrap_or_else(|| panic!("not a string: {v:?}"))
                        .to_string()
                })
                .collect()
        }
    }

    struct Reader<'a> {
        b: &'a [u8],
        i: usize,
    }

    impl Reader<'_> {
        fn ws(&mut self) {
            while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            }
        }
        fn eat(&mut self, lit: &str) -> Result<(), String> {
            if self.b[self.i..].starts_with(lit.as_bytes()) {
                self.i += lit.len();
                Ok(())
            } else {
                Err(format!("expected {lit:?} at byte {}", self.i))
            }
        }
        fn value(&mut self) -> Result<Json, String> {
            self.ws();
            match self.b.get(self.i) {
                None => Err("unexpected end of input".into()),
                Some(b'{') => {
                    self.i += 1;
                    let mut m = Vec::new();
                    self.ws();
                    if self.b.get(self.i) == Some(&b'}') {
                        self.i += 1;
                        return Ok(Json::Obj(m));
                    }
                    loop {
                        self.ws();
                        let k = self.string()?;
                        self.ws();
                        self.eat(":")?;
                        let v = self.value()?;
                        m.push((k, v));
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(b'}') => {
                                self.i += 1;
                                return Ok(Json::Obj(m));
                            }
                            _ => return Err(format!("expected ',' or '}}' at byte {}", self.i)),
                        }
                    }
                }
                Some(b'[') => {
                    self.i += 1;
                    let mut a = Vec::new();
                    self.ws();
                    if self.b.get(self.i) == Some(&b']') {
                        self.i += 1;
                        return Ok(Json::Arr(a));
                    }
                    loop {
                        a.push(self.value()?);
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(b']') => {
                                self.i += 1;
                                return Ok(Json::Arr(a));
                            }
                            _ => return Err(format!("expected ',' or ']' at byte {}", self.i)),
                        }
                    }
                }
                Some(b'"') => Ok(Json::Str(self.string()?)),
                Some(b't') => self.eat("true").map(|_| Json::Bool(true)),
                Some(b'f') => self.eat("false").map(|_| Json::Bool(false)),
                Some(b'n') => self.eat("null").map(|_| Json::Null),
                Some(c) if *c == b'-' || c.is_ascii_digit() => {
                    let start = self.i;
                    while self.i < self.b.len()
                        && matches!(
                            self.b[self.i],
                            b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
                        )
                    {
                        self.i += 1;
                    }
                    let t = std::str::from_utf8(&self.b[start..self.i])
                        .unwrap()
                        .to_string();
                    t.parse::<f64>()
                        .map_err(|e| format!("bad number {t:?}: {e}"))?;
                    Ok(Json::Num(t))
                }
                Some(c) => Err(format!("unexpected byte {c:#x} at {}", self.i)),
            }
        }
        fn hex4(&mut self) -> Result<u32, String> {
            let h = self.b.get(self.i..self.i + 4).ok_or("short \\u escape")?;
            let v = u32::from_str_radix(std::str::from_utf8(h).map_err(|e| e.to_string())?, 16)
                .map_err(|e| e.to_string())?;
            self.i += 4;
            Ok(v)
        }
        fn string(&mut self) -> Result<String, String> {
            self.eat("\"")?;
            let mut out = Vec::new();
            loop {
                let c = *self.b.get(self.i).ok_or("unterminated string")?;
                self.i += 1;
                match c {
                    b'"' => return String::from_utf8(out).map_err(|e| e.to_string()),
                    b'\\' => {
                        let e = *self.b.get(self.i).ok_or("unterminated escape")?;
                        self.i += 1;
                        let ch = match e {
                            b'"' => '"',
                            b'\\' => '\\',
                            b'/' => '/',
                            b'b' => '\u{8}',
                            b'f' => '\u{c}',
                            b'n' => '\n',
                            b'r' => '\r',
                            b't' => '\t',
                            b'u' => {
                                let hi = self.hex4()?;
                                let code = if (0xD800..0xDC00).contains(&hi) {
                                    self.eat("\\u")?;
                                    let lo = self.hex4()?;
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    hi
                                };
                                char::from_u32(code).ok_or("lone surrogate")?
                            }
                            _ => return Err(format!("bad escape at byte {}", self.i)),
                        };
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    }
                    c if c < 0x20 => return Err(format!("control byte in string at {}", self.i)),
                    c => out.push(c),
                }
            }
        }
    }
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
    let rejected: Vec<&Json> = events
        .iter()
        .filter(|e| e.at("kind").str() == Some("budget_declare_rejected"))
        .collect();
    assert_eq!(rejected.len(), 1, "{events:?}");
    assert_eq!(rejected[0].at("label").str(), Some("model-b"));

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
        let out = launch(&s.0, "node_blackbox/blackbox_session.sh", &args);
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
    let out = launch(&s.0, "node_blackbox/blackbox_session.sh", &["-h"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).starts_with("usage:"),
        "{}",
        text(&out.stdout)
    );
    let out = launch(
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
    let out = launch(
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

#[test]
fn eta_handles_missing_and_non_regular_envelopes() {
    let s = scratch("eta-envelope");
    let run = |node: &Path| {
        launch(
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

/// Without nvidia-smi on its PATH the collector still samples memory, but it says out loud that the GPU axis is off and
/// why: the silent version left a WSL2 node's thermal watchdog reading an empty GPU column (2026-12-14 live finding).
#[test]
fn the_collector_says_when_the_gpu_axis_is_off() {
    let s = scratch("nogpu");
    let tools = s.0.join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    for name in ["date", "sleep"] {
        std::os::unix::fs::symlink(on_path(name), tools.join(name)).unwrap();
    }
    let node = s.0.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_blackbox_collect"))
        .args([
            "--node-dir",
            node.to_str().unwrap(),
            "--interval",
            "1",
            "--max-samples",
            "1",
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
    let err = text(&out.stderr);
    assert!(
        err.contains("[collect] GPU 축 비활성") && err.contains(tools.to_str().unwrap()),
        "{err}"
    );
}

/// A `TERRAFORMING_BIN_DIR` without the launcher's executable is exit 127 with nothing on stdout: the callers read an empty
/// stdout as "no answer" and exit 127 as "the tool is not installed".
#[test]
fn launchers_refuse_an_absent_bin_with_exit_127_and_nothing_on_stdout() {
    let s = scratch("absent-bin");
    let empty = s.0.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    for launcher in LAUNCHERS {
        let path = launcher_path(launcher);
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

/// single_serve_up.sh·multinode_serve_smoke.sh·run_trial_session.rs (plan_26120919 B2) read `share defaults --field
/// host_side_mib` as digits and `--field host_side_source` as one provenance token, and single_serve_up.sh reads
/// `share status --label L` with sed for `"kv_mib": N` and `"container": "C"` (exit 3 = no live share of that label). A
/// declaration through the launcher with `--manifest` is then visible to that status read, and `share clear` removes it.
#[test]
fn blackbox_session_share_launcher_surface() {
    let s = scratch("share");
    let node = s.0.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let n = node.to_str().unwrap();
    let tools = s.0.join("tools");
    fake_systemctl(&tools, "exit 1");
    let manifest = s.0.join("manifest.yaml");
    std::fs::write(&manifest, "host_safety:\n  mem_floor_mib: 10240\n  mem_floor_source: test\n").unwrap();
    let bs = |args: &[&str]| launch_on_path(&s.0, "node_blackbox/blackbox_session.sh", args, &tools);
    let mib = bs(&["share", "defaults", "--field", "host_side_mib"]);
    let mib = text(&mib.stdout).trim().to_string();
    assert!(!mib.is_empty() && mib.bytes().all(|b| b.is_ascii_digit()), "{mib:?}");
    let src = text(&bs(&["share", "defaults", "--field", "host_side_source"]).stdout).trim().to_string();
    assert!(src.starts_with("measured:") && !src.contains(' '), "{src:?}");
    let now = "2026-12-09T00:00:00Z";
    assert_eq!(bs(&["share", "status", "--node-dir", n, "--now", now, "--label", "m"]).status.code(), Some(3));
    let out = bs(&[
        "share", "declare", "--node-dir", n, "--label", "m", "--container", "m-serving", "--weights-mib", "8192",
        "--weights-source", "formula:config", "--kv-mib", "12288", "--host-side-mib", &mib, "--host-side-source", &src,
        "--mem-total-mib", "124608", "--manifest", manifest.to_str().unwrap(), "--ttl-s", "600", "--port", "8001",
        "--now", now,
    ]);
    assert_eq!(out.status.code(), Some(0), "{}{}", text(&out.stdout), text(&out.stderr));
    let st = bs(&["share", "status", "--node-dir", n, "--now", now, "--label", "m"]);
    assert_eq!(st.status.code(), Some(0));
    let body = text(&st.stdout);
    assert!(body.contains("\"kv_mib\": 12288") && body.contains("\"container\": \"m-serving\""), "{body}");
    assert_eq!(bs(&["share", "clear", "--node-dir", n, "--label", "m", "--now", now]).status.code(), Some(0));
    assert_eq!(bs(&["share", "status", "--node-dir", n, "--now", now, "--label", "m"]).status.code(), Some(3));
}

/// plan_26120919 B3 — two models on one node, through the launcher the teardowns call: declare A, declare B, take A down
/// (its renew loop is the one `share select-procs --container A` picks from the live `ps`; `share release A`) → B's share,
/// the node declaration and B's loop survive; take B down → the node declaration goes with the last share.
#[test]
fn two_coresident_models_one_down_keeps_the_other_protected() {
    let s = scratch("coresident");
    let node = s.0.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let n = node.to_str().unwrap();
    let tools = s.0.join("tools");
    fake_systemctl(&tools, "exit 1");
    let manifest = s.0.join("manifest.yaml");
    std::fs::write(&manifest, "host_safety:\n  mem_floor_mib: 10240\n  mem_floor_source: test\n").unwrap();
    let m = manifest.to_str().unwrap();
    let bs = |args: &[&str]| launch_on_path(&s.0, "node_blackbox/blackbox_session.sh", args, &tools);
    let now = "2026-12-09T00:00:00Z";
    std::fs::write(node.join("serve_budget.env"), "floor_mib=50000\nexpires_epoch=2000000000\nlabel=serve-b\n").unwrap();
    for model in ["a", "b"] {
        let c = format!("{model}-serving");
        let out = bs(&[
            "share", "declare", "--node-dir", n, "--label", model, "--container", &c, "--weights-mib", "8192",
            "--weights-source", "formula:config", "--kv-mib", "8192", "--host-side-mib", "6144", "--host-side-source",
            "measured:t", "--mem-total-mib", "124608", "--manifest", m, "--ttl-s", "600", "--now", now,
        ]);
        assert_eq!(out.status.code(), Some(0), "{}{}", text(&out.stdout), text(&out.stderr));
    }
    let co = bs(&["share", "coresident", "--node-dir", n, "--label", "b", "--now", now]);
    assert_eq!((co.status.code(), text(&co.stdout)), (Some(0), "a\n".to_string()));
    let loop_of = |container: &str| {
        Command::new(on_path("bash"))
            .args(["-c", &format!("exec -a {}/budget_renew_loop.sh {} -c 'sleep 30; :' x renew-loop --container {container}", s.0.display(), on_path("bash").display())])
            .spawn()
            .unwrap()
    };
    let (mut la, mut lb) = (loop_of("a-serving"), loop_of("b-serving"));
    std::thread::sleep(std::time::Duration::from_millis(300));
    let ps = Command::new(on_path("ps")).args(["-eo", "pid=", "-o", "args="]).output().unwrap();
    let mut sel = Command::new(on_path("bash"))
        .arg(launcher_path("node_blackbox/blackbox_session.sh"))
        .args(["share", "select-procs", "--script", "budget_renew_loop.sh", "--container", "a-serving"])
        .env("TERRAFORMING_BIN_DIR", bin_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(sel.stdin.as_mut().unwrap(), &ps.stdout).unwrap();
    let picked = text(&sel.wait_with_output().unwrap().stdout);
    let (pa, pb) = (la.id().to_string(), lb.id().to_string());
    let _ = (la.kill(), lb.kill(), la.wait(), lb.wait());
    assert_eq!(picked.lines().collect::<Vec<_>>(), vec![pa.as_str()], "only A's loop is selected (B's {pb} survives)");
    assert_eq!(bs(&["share", "release", "--node-dir", n, "--label", "a", "--now", now]).status.code(), Some(0));
    assert_eq!(bs(&["share", "status", "--node-dir", n, "--now", now, "--label", "b"]).status.code(), Some(0));
    assert_eq!(bs(&["share", "status", "--node-dir", n, "--now", now, "--label", "a"]).status.code(), Some(3));
    assert!(node.join("serve_budget.env").exists(), "B is still protected by the node declaration");
    assert_eq!(bs(&["share", "release", "--node-dir", n, "--label", "b", "--now", now]).status.code(), Some(0));
    assert!(!node.join("serve_budget.env").exists(), "the last share takes the node declaration with it");
    let kinds: Vec<String> = node_events(&node)
        .iter()
        .filter_map(|e| e.at("kind").str().map(str::to_string))
        .filter(|k| k.starts_with("budget_clear") || k.starts_with("share_"))
        .collect();
    assert_eq!(kinds, ["share_declare", "share_declare", "share_clear", "budget_clear_deferred", "share_clear", "budget_clear"]);
}
