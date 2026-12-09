//! Contract checks of the terraforming bins (plan 26111805 「보존 계약」, cell c21b): what their consumers read
//! This file holds the checks of the main-only programs (A2A caller plane, sub-env render, library gateway issuance,
//! install requests, session audit, staleness gate); the node programs are checked by `../rust/checks/contract_checks.rs`
//! (plan_26120905 X3).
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
//! - verify_node_blackbox.sh: `bb_capture_proven <OUT>` prints the carried proof or `null`;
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

/// `.claude/skills/terraforming_node` (this crate is its `rust/`).
fn skill() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap()
}

/// The repository root (`.claude/skills/terraforming_node` → three levels up).
fn root() -> PathBuf {
    skill().join("../../..").canonicalize().unwrap()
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
const LAUNCHERS: [&str; 14] = [
    "agent_card_contract.sh",
    "agent_control.sh",
    "audit_session_ssh.sh",
    "bootstrap_canary.sh",
    "library_access.sh",
    "relay.sh",
    "render_sub_env.sh",
    "selftest_bootstrap_permissions.sh",
    "selftest_campaign_lifecycle.sh",
    "selftest_claude_native_events.sh",
    "selftest_harness_switch.sh",
    "selftest_sub_hint_write_scopes.sh",
    "staleness_gate.sh",
    "node_blackbox/publish_install_request.sh",
];

/// The directory of this build's executables (`TERRAFORMING_BIN_DIR`).
fn bin_dir() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_relay"))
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
        .arg(skill().join("scripts").join(launcher))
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

/// `env` from `PATH`, an ELF that prints the environment it is started with (the launchers start only ELF files).
fn env_program() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&path)
        .map(|d| d.join("env"))
        .find(|p| p.is_file())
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
        let path = skill().join("scripts").join(launcher);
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
        if stem(launcher).starts_with("selftest_") {
            continue; // self-test drivers without options (run in consumer_self_tests_pass)
        }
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
    let table: [(&str, &[&str], &[&str]); 11] = [
        ("agent_card_contract.sh", &[], &["validate", "--self-test"]),
        ("agent_card_contract.sh", &["validate"], &["--card"]),
        (
            "agent_control.sh",
            &[],
            &["invoke", "runners", "--self-test"],
        ),
        (
            "agent_control.sh",
            &["invoke"],
            &["--dispatch-id", "--request", "--result-file"],
        ),
        ("agent_control.sh", &["runners"], &["--provider"]),
        (
            "audit_session_ssh.sh",
            &[],
            &["--transcript", "--self-test"],
        ),
        (
            "bootstrap_canary.sh",
            &[],
            &[
                "--phase",
                "--target",
                "--topology",
                "--backend",
                "--self-test",
                "discovery",
                "permissions",
                "caller",
            ],
        ),
        (
            "library_access.sh",
            &[],
            &[
                "--plan",
                "--apply",
                "--revoke",
                "--approved-by",
                "--node",
                "--topology",
                "--self-test",
            ],
        ),
        (
            "relay.sh",
            &[],
            &[
                "--apply",
                "--budget-source",
                "--continue",
                "--max-turns",
                "--resume",
                "--timeout-seconds",
                "--context-id",
                "--task",
                "--task-file",
                "--emit-only",
                "--runners",
                "--supervise-step",
                "--backend",
                "--runner-effort",
                "--campaign-control",
                "--campaign-id",
                "--node",
                "--orphan-sweep",
                "--reason",
                "--self-test",
                "suspend",
                "resume",
                "close",
                "abandon",
                "reslice",
            ],
        ),
        (
            "render_sub_env.sh",
            &[],
            &[
                "--topology",
                "--manifest",
                "--out",
                "--tracked-list",
                "--sub-manifest",
                "--hint-write-scopes",
                "--self-test",
            ],
        ),
        (
            "staleness_gate.sh",
            &[],
            &["--topology", "--repo", "--observed", "--self-test"],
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
        ("agent_control.sh", 0),
        ("bootstrap_canary.sh", 10),
        ("library_access.sh", 17),
        ("relay.sh", 147),
        ("render_sub_env.sh", 24),
        ("staleness_gate.sh", 24),
    ] {
        assert_self_test(
            &format!("{launcher} --self-test"),
            &launch(&s.0, launcher, &["--self-test"]),
            min_checks,
        );
    }
    for (driver, min_checks) in [
        ("selftest_bootstrap_permissions.sh", 85),
        ("selftest_campaign_lifecycle.sh", 103),
        ("selftest_claude_native_events.sh", 49),
        ("selftest_harness_switch.sh", 147),
        ("selftest_sub_hint_write_scopes.sh", 62),
    ] {
        assert_self_test(driver, &launch(&s.0, driver, &[]), min_checks);
    }
}

/// upstream `branch_sync_selftest.rs` S6: in a tree whose topology rules declare `multi`, `render_sub_env --topology single`
/// is exit 5 with `TOPOLOGY_RULES_MISMATCH` on stderr and writes nothing; `--topology multi` passes the guard and reaches
/// the manifest check (exit 3). The tree is a copy (the launcher, the rules file); the executables are this build's. The
/// guard reads the rules file in-process: neither path runs the 4-way predicate (`topology_parity`).
#[test]
fn render_sub_env_topology_rules_guard() {
    let s = scratch("render");
    let tree = s.0.join("tree");
    let rel = ".claude/skills/terraforming_node/scripts/render_sub_env.sh";
    let to = tree.join(rel);
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::copy(root().join(rel), &to).unwrap();
    write(
        &tree.join(".claude/rules/strategy.topology.md"),
        "# 특화헌법 픽스처\n\n**topology: multi** · layer: topology\n",
    );
    let listing = |dir: &Path| {
        let mut v: Vec<PathBuf> = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                if e.path().is_dir() {
                    stack.push(e.path());
                }
                v.push(e.path());
            }
        }
        v.sort();
        v
    };
    let before = listing(&tree);
    let absent = s.0.join("no-such-manifest.yaml");
    let render = |topology: &str| {
        Command::new("bash")
            .arg(tree.join(".claude/skills/terraforming_node/scripts/render_sub_env.sh"))
            .args([
                "--topology",
                topology,
                "--manifest",
                absent.to_str().unwrap(),
            ])
            .env("TERRAFORMING_BIN_DIR", bin_dir())
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .env_remove("TERRAFORMING_OWNER_PATH")
            .current_dir(&s.0)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let out = render("single");
    assert_eq!(out.status.code(), Some(5), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("TOPOLOGY_RULES_MISMATCH"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(listing(&tree), before, "nothing staged");
    let out = render("multi");
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    assert!(!text(&out.stderr).contains("TOPOLOGY_RULES_MISMATCH"));
}

/// `library_access --revoke --approved-by WHO --node ID --topology T` (the main withdraws a sub's library access point,
/// SKILL.md §2.7.8): drops the line of the main's `~/.ssh/authorized_keys` that ends with the marker
/// `wiki-desk-gateway:<id>` (other lines stay) and rewrites the manifest's top-level `library` block — the lines wiki-desk
/// `accessor.rs` reads with its own YAML subset parser: two-space keys, path values as JSON strings, `access_points.<id>`
/// with `identity_file`·`known_hosts` — after the rest of the manifest, which stays; stdout `{"mode": "revoke",
/// "node_id", "approved_by"}`. Without `--approved-by` it stops (exit 3) and changes nothing. The tree is a copy of the
/// launcher (the repository is found from it); `HOME` is a scratch directory.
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
    let before = (
        std::fs::read_to_string(&manifest).unwrap(),
        std::fs::read_to_string(&keys).unwrap(),
    );
    let out = la(&["--revoke", "--node", "sub", "--topology", "single"]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "no approval: {}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_eq!(
        (
            std::fs::read_to_string(&manifest).unwrap(),
            std::fs::read_to_string(&keys).unwrap()
        ),
        before
    );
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
    let doc = Json::parse(&text(&out.stdout)).unwrap();
    assert!(
        doc.same(
            &Json::parse(r#"{"mode": "revoke", "node_id": "sub", "approved_by": "reviewer"}"#)
                .unwrap()
        ),
        "{doc:?}"
    );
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

/// relay's ledgers `campaigns/<id>/relay/<ctx>.json` are rewritten whole by relay (types.md 4절 「영속 문서」 4), and keys
/// that are not relay's own — at the top, in an attempt — stay as read. `relay --supervise-step <camp> --utc T` takes one
/// supervisor step (without `--apply` it dispatches nothing): it appends to `supervisor_steps` an entry with `action`,
/// `reason` and `utc`, and the ledger's `revision` goes up by one. The tree holds copies of what relay reads (its launcher,
/// agent_control.sh for the runner table, the request schema); with no campaign_init.sh in it the campaign's lifecycle
/// is unknown and the step is a `hold`.
#[test]
fn relay_supervise_step_keeps_unknown_ledger_keys() {
    let s = scratch("relay");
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
    write(&tree.join("campaigns/ACTIVE"), "c1\n");
    let ledger = tree.join("campaigns/c1/relay/ctx-1.json");
    let original = r#"{"schema_version": 1, "context_id": "ctx-1", "campaign_id": "c1", "campaign_node": "sub", "campaign_context_kind": "cell", "campaign_cell": "cell-a", "revision": 3, "attempts": [{"attempt": 1, "status": "completed", "phase": "serve", "_attempt_note": {"k": [1, 2]}}], "_note": "kept", "_x": {"nested": true}}"#;
    write(&ledger, original);
    let out = Command::new("bash")
        .arg(tree.join(".claude/skills/terraforming_node/scripts/relay.sh"))
        .args(["--supervise-step", "c1", "--utc", "2026-11-19T03:00:00Z"])
        .env("TERRAFORMING_BIN_DIR", bin_dir())
        .env_remove("TERRAFORMING_OWNER_PATH")
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .current_dir(&s.0)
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
    let doc = Json::parse(&std::fs::read_to_string(&ledger).unwrap()).unwrap();
    let was = Json::parse(original).unwrap();
    for (key, value) in match &was {
        Json::Obj(m) => m.clone(),
        _ => unreachable!(),
    } {
        if key != "revision" {
            assert!(doc.at(&key).same(&value), "{key}: {doc:?}");
        }
    }
    assert_eq!(doc.at("revision"), &Json::Num("4".into()));
    let steps = doc.at("supervisor_steps").arr().unwrap();
    assert_eq!(steps.len(), 1, "{doc:?}");
    assert_eq!(steps[0].at("action").str(), Some("hold"), "{doc:?}");
    assert_eq!(steps[0].at("reason").kind(), "string");
    assert_eq!(steps[0].at("utc").str(), Some("2026-11-19T03:00:00Z"));
}

/// A text argument that is not UTF-8 (types.md 2절): where base already refuses it — an option with closed choices — the
/// refusal is a usage error, exit 2 with nothing on stdout; the same command line with a valid choice is not exit 2.
#[test]
fn non_utf8_choice_arguments_are_usage_errors() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;
    let s = scratch("nonutf8");
    let r = s.0.to_str().unwrap();
    for (launcher, args, option, valid) in [
        (
            "staleness_gate.sh",
            vec!["--repo", r],
            "--topology",
            "single",
        ),
    ] {
        let run = |value: &OsStr| {
            let mut all: Vec<OsString> = args.iter().map(OsString::from).collect();
            all.extend([OsString::from(option), value.to_os_string()]);
            Command::new("bash")
                .arg(skill().join("scripts").join(launcher))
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


/// The topology this checkout's constitution declares (`.claude/rules/strategy.topology.md`, `**topology: <t>**`) — the
/// one render_sub_env's guard lets through in this tree.
fn rules_topology() -> String {
    let rules = std::fs::read_to_string(root().join(".claude/rules/strategy.topology.md")).unwrap();
    let head = "**topology: ";
    let at = rules.find(head).expect("the rules' topology header") + head.len();
    rules[at..].split("**").next().unwrap().trim().to_string()
}

/// A main manifest the renderer accepts (the fields its placeholders need), for `topology`.
fn render_main_manifest(topology: &str) -> String {
    format!("topology: {topology}\ncpu_arch: \"aarch64\"\ncuda_version: \"132\"\ngpus_per_node: 1\ngpu_model: \"TEST-GPU\"\nnas_model_path: /srv/test-models\nmodel_source: nas\ninterconnect:\n  type: RoCE v2\n  hca_devices: [testhca0, testhca1]\n  gid_index: 3\n  socket_iface: testif0\n  mtu: 9000\n  bandwidth_gbps: 200\n  platform_preset: test-preset\nnodes:\n  - role: main\n    host: main.invalid\n    ssh_user: tester\n    work_dir: /srv/tester/ws\n  - role: sub\n    host: sub.invalid\n    ssh_user: tester\n    work_dir: /srv/tester/ws\n")
}

/// evs-rust-261122 b0a-sub-manifest-fix: the single bootstrap render. Without a sub manifest the render succeeds, delivers the main values
/// file (`output/single/sub_main_values.yaml`: the main facts the sub cannot measure, no secret) but never the main manifest, and writes
/// no main hardware fact into the sub's identity (the placeholders point at the sub's own manifest).
#[test]
fn render_sub_env_bootstrap_render_delivers_the_values_file_and_no_main_hardware() {
    let t = rules_topology();
    if t != "single"
        || skill()
            .join("../../../output/single/sub_manifest.yaml")
            .exists()
    {
        return;
    }
    let s = scratch("bootstrap");
    let main = s.0.join("manifest.yaml");
    write(&main, &render_main_manifest(&t));
    let o = s.0.join("out");
    let out = launch(
        &s.0,
        "render_sub_env.sh",
        &[
            "--topology",
            &t,
            "--manifest",
            main.to_str().unwrap(),
            "--out",
            o.to_str().unwrap(),
            "--no-runtime-block",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let values = std::fs::read_to_string(o.join("output/single/sub_main_values.yaml")).unwrap();
    assert!(
        values.contains("nas_model_path: /srv/test-models"),
        "{values}"
    );
    assert!(values.contains("role: sub"), "{values}");
    assert!(
        !values.contains("gpu_model"),
        "main hardware facts are not in the values file: {values}"
    );
    assert!(
        !o.join("output/single/manifest.yaml").exists(),
        "the main manifest is not delivered, and no sub manifest exists yet"
    );
    let identity = std::fs::read_to_string(o.join("CLAUDE.md")).unwrap();
    assert!(
        !identity.contains("TEST-GPU"),
        "the main's GPU model is not written into the sub identity"
    );
    assert!(identity.contains("자기 manifest 참조"));
}

/// The main's supervision command: a matching report yields the confirmation record (exit 0); a differing field is exit 1 and named;
/// a missing input is usage (exit 2). The confirmation time is an input.
#[test]
fn render_sub_env_verify_sub_assembly_confirms_by_value_comparison() {
    let s = scratch("verify");
    let main = s.0.join("manifest.yaml");
    write(
        &main,
        &render_main_manifest("single").replace(
            "    host: sub.invalid
",
            "    host: sub.invalid
    hw_verified: true
",
        ),
    );
    let report = s.0.join("report.json");
    let peer = s.0.join("peer.json");
    let summary_body = |driver: &str| {
        format!("{{\"self_role\":\"sub\",\"topology\":\"single\",\"gpus_per_node\":1,\"gpu_model\":\"SUB-GPU\",\"driver_version\":\"{driver}\",\"cuda_version\":\"132\",\"terraforming\":{{\"complete\":true,\"branch_verified\":true,\"issued_by\":\"sub\"}}}}")
    };
    let relay_report = |extra: &str| {
        format!("{{\"task_id\":\"t1\",\"context_id\":\"c1\",\"turn\":1,\"phase\":\"inspect\",\"status\":\"completed\",\"node_id\":\"sub\",\"self_verification\":{{\"checks_run\":[\"identity\"]}}{extra}}}")
    };
    // The relay stores each attempt as {attempt, control, raw_output, report}; --verify-sub-assembly takes that stored file as it is.
    let stored = |report: &str| {
        format!("{{\"attempt\":1,\"control\":{{}},\"raw_output\":\"\",\"report\":{report}}}")
    };
    let summary = |driver: &str| {
        stored(&relay_report(&format!(
            ",\"assembly_summary\":{}",
            summary_body(driver)
        )))
    };
    write(&peer, "{\"homogeneity\":{\"peer\":{\"gpu_model\":\"SUB-GPU\",\"gpus_per_node\":1,\"cuda\":\"13.2\",\"driver\":\"580.0.1\"}}}");
    let run = |extra: &[&str]| {
        let mut args = vec![
            "--verify-sub-assembly",
            report.to_str().unwrap(),
            "--manifest",
            main.to_str().unwrap(),
            "--peer-facts",
            peer.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        launch(&s.0, "render_sub_env.sh", &args)
    };
    write(&report, &summary("580.0.1"));
    let relay_schema = terraforming_main::agent_control::load_schema(
        &skill().join("sub_node/task-report.schema.json"),
    )
    .unwrap();
    let stored_file: agent_runtime_support::serde_json::Value =
        agent_runtime_support::serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    let parsed = stored_file
        .get("report")
        .expect("stored attempt has a report");
    assert_eq!(
        terraforming_main::agent_control::schema_violations(parsed, &relay_schema, "$"),
        Vec::<String>::new(),
        "the verify input is a report the relay's own schema validation accepts"
    );
    let ok = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(ok.status.code(), Some(0), "{}", text(&ok.stderr));
    let record = text(&ok.stdout);
    assert!(
        record.contains("\"confirmed_by\": \"main\"") && record.contains("2026-11-22T13:40:00Z"),
        "{record}"
    );
    write(&report, &summary("999.9.9"));
    let bad = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(bad.status.code(), Some(1), "{}", text(&bad.stderr));
    assert!(
        text(&bad.stderr).contains("driver_version"),
        "{}",
        text(&bad.stderr)
    );
    assert_eq!(
        text(&bad.stdout),
        "",
        "a mismatch produces no confirmation record"
    );
    write(&report, &summary_body("580.0.1"));
    let bare = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(
        bare.status.code(),
        Some(2),
        "a bare summary is not a stored relay attempt: {}",
        text(&bare.stderr)
    );
    assert_eq!(
        text(&bare.stdout),
        "",
        "no confirmation record for an input outside the stored shape"
    );
    write(
        &report,
        &stored(&format!(
            "{{\"assembly_summary\":{},\"task_id\":\"t1\"}}",
            summary_body("580.0.1")
        )),
    );
    let off_schema = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(
        off_schema.status.code(),
        Some(2),
        "a report missing the schema's required fields is not confirmed: {}",
        text(&off_schema.stderr)
    );
    assert_eq!(text(&off_schema.stdout), "");
    write(&report, &stored(&relay_report("")));
    let missing = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(missing.status.code(), Some(2), "{}", text(&missing.stderr));
    assert!(
        text(&missing.stderr).contains("assembly_summary"),
        "{}",
        text(&missing.stderr)
    );
    assert_eq!(
        text(&missing.stdout),
        "",
        "no confirmation record without the summary"
    );
    write(&report, &summary("580.0.1"));
    assert_eq!(
        run(&[]).status.code(),
        Some(2),
        "the confirmation time is required"
    );
}

/// The sub's manifest reaches the sub through render_sub_env (consumers.md 「영속 데이터」 manifest 줄 모양): `--topology T
/// --manifest M --sub-manifest S --out O --no-runtime-block` (the overlay only) refuses a sub manifest whose `self_role`
/// is not `sub` and writes S unchanged to `O/output/T/manifest.yaml`. Its top-level `self_role: sub` line is what
/// node_identity.sh:66 greps (`^self_role:`) and role-contract `identity.rs` reads the same way: `node_identity.sh
/// --resolve --repo O` prints `sub` — without the line its `- role: main` item (:92) would make the sub `main`. The tree
/// is this repository (the launcher finds it; T is its rules' topology); the manifests and O are in a scratch directory.
#[test]
fn render_sub_env_delivers_the_sub_manifest_self_role_line() {
    let s = scratch("submanifest");
    let t = rules_topology();
    let main = s.0.join("manifest.yaml");
    write(&main, &render_main_manifest(&t));
    let sub_text = format!("self_role: sub\ntopology: {t}\ncpu_arch: aarch64\ngpus_per_node: 1\ngpu_model: SUB-GPU\nmodel_source: managed\nnas_model_path: /srv/test-models\nterraforming:\n  complete: true\n  branch_verified: true\n  issued_by: sub\n  confirmed_by: main\n  confirmed_at: '2026-11-22T13:40:00Z'\nnodes:\n  - role: main\n    host: main.invalid\n  - role: sub\n    host: sub.invalid\n");
    let render = |sub: &Path, out: &Path| {
        launch(
            &s.0,
            "render_sub_env.sh",
            &[
                "--topology",
                &t,
                "--manifest",
                main.to_str().unwrap(),
                "--sub-manifest",
                sub.to_str().unwrap(),
                "--out",
                out.to_str().unwrap(),
                "--no-runtime-block",
            ],
        )
    };
    let delivered = |out: &Path| out.join("output").join(&t).join("manifest.yaml");
    let bad = s.0.join("sub-main.yaml");
    write(&bad, &sub_text.replace("self_role: sub", "self_role: main"));
    let out_bad = s.0.join("out-bad");
    let out = render(&bad, &out_bad);
    assert!(
        !matches!(out.status.code(), Some(0) | Some(5)),
        "{:?}: {}",
        out.status,
        text(&out.stderr)
    );
    assert!(
        !delivered(&out_bad).exists(),
        "a refused sub manifest is not delivered"
    );
    let sub = s.0.join("sub_manifest.yaml");
    write(&sub, &sub_text);
    let o = s.0.join("out");
    let out = render(&sub, &o);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let copy = std::fs::read_to_string(delivered(&o)).unwrap();
    assert_eq!(copy, sub_text, "the sub manifest is delivered as written");
    assert_eq!(
        copy.lines().find(|l| l.starts_with("self_role:")),
        Some("self_role: sub")
    );
    let resolved = Command::new("bash")
        .arg(skill().join("scripts/node_blackbox/node_identity.sh"))
        .args(["--resolve", "--repo", o.to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        (resolved.status.code(), text(&resolved.stdout).trim()),
        (Some(0), "sub"),
        "{}",
        text(&resolved.stderr)
    );
}

/// relay keeps its report check's refusal (types.md 4절 2, 거부 보존): before `relay --continue --apply --context-id <ctx>`
/// reuses a completed attempt's report (`campaigns/<id>/relay/<ctx>.reports/attempt-NN.json`, `{"report": …}`,
/// dispatch.rs:241-330) it checks the report against `sub_node/task-report.schema.json` (`additionalProperties: false` at
/// the top, `:7`, and in its objects). A key outside the schema — at the top or in `self_verification` — is a refusal:
/// exit 1, `HANDOFF_RESULT_UNAVAILABLE` on stderr, nothing on stdout, the ledger's bytes unchanged. The same report
/// without the key is reused: exit 0, stdout `action` `reuse_completed_result` with the report as stored, and the ledger
/// records `handoff_reuse`. The tree holds copies of what relay reads.
#[test]
fn relay_refuses_a_report_outside_the_task_report_schema() {
    let s = scratch("relay-report");
    let tree = s.0.join("tree");
    for rel in [
        ".claude/skills/terraforming_node/scripts/relay.sh",
        ".claude/skills/terraforming_node/scripts/agent_control.sh",
        ".claude/schemas/agent-control-request.schema.json",
        ".claude/skills/terraforming_node/sub_node/task-report.schema.json",
    ] {
        let to = tree.join(rel);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(root().join(rel), &to).unwrap();
    }
    write(&tree.join("campaigns/ACTIVE"), "c1\n");
    let ledger = tree.join("campaigns/c1/relay/ctx-1.json");
    write(
        &ledger,
        r#"{"schema_version": 1, "context_id": "ctx-1", "campaign_id": "c1", "campaign_node": "sub", "topology": "single", "revision": 2, "attempts": [{"attempt": 1, "status": "completed", "control_status": "completed", "sub_reported": true, "context_id_reported": "ctx-1", "campaign_id_reported": "c1", "report_path": "campaigns/c1/relay/ctx-1.reports/attempt-01.json", "running_services": [], "provider": "claude_code", "session_id": "s-1", "execution_started": true, "reason_codes": [], "budget_outcome": "within_budget"}]}"#,
    );
    let report = r#"{"task_id": "task-1", "context_id": "ctx-1", "turn": 1, "phase": "publish", "status": "completed", "node_id": "sub", "campaign_id": "c1", "running_services": [], "self_verification": {"checks_run": ["identity", "schema_valid"], "identity_ok": true}, "artifacts": [{"kind": "report", "path": "docs/testlog/result.md"}]}"#;
    let stored = tree.join("campaigns/c1/relay/ctx-1.reports/attempt-01.json");
    let relay = || {
        Command::new("bash")
            .arg(tree.join(".claude/skills/terraforming_node/scripts/relay.sh"))
            .args(["--continue", "--apply", "--context-id", "ctx-1"])
            .env("TERRAFORMING_BIN_DIR", bin_dir())
            .env_remove("TERRAFORMING_OWNER_PATH")
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .current_dir(&s.0)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    for (what, outside) in [
        (
            "a top-level key",
            report.replace(r#""artifacts""#, r#""extra_key": 1, "artifacts""#),
        ),
        (
            "a key in self_verification",
            report.replace(
                r#""identity_ok": true"#,
                r#""identity_ok": true, "extra_key": 1"#,
            ),
        ),
    ] {
        assert_ne!(outside, report);
        write(&stored, &format!("{{\"report\": {outside}}}\n"));
        let before = std::fs::read(&ledger).unwrap();
        let out = relay();
        assert_eq!(out.status.code(), Some(1), "{what}: {}", text(&out.stderr));
        assert!(
            text(&out.stderr).contains("HANDOFF_RESULT_UNAVAILABLE"),
            "{what}: {}",
            text(&out.stderr)
        );
        assert_eq!(text(&out.stdout), "", "{what}");
        assert_eq!(
            std::fs::read(&ledger).unwrap(),
            before,
            "{what}: the ledger is not rewritten"
        );
    }
    write(&stored, &format!("{{\"report\": {report}}}\n"));
    let out = relay();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let doc = Json::parse(&text(&out.stdout)).unwrap();
    assert_eq!(doc.at("action").str(), Some("reuse_completed_result"));
    assert!(
        doc.at("report").same(&Json::parse(report).unwrap()),
        "{doc:?}"
    );
    let led = Json::parse(&std::fs::read_to_string(&ledger).unwrap()).unwrap();
    assert_eq!(
        led.at("handoff_reuse").at("action").str(),
        Some("reuse_completed_result"),
        "{led:?}"
    );
}

/// The source text policy-predicates reads in this crate (consumers.md 「소스 본문·경로 결합」; its `claims_text` goldens are in
/// the M baseline failure set, so its gate does not show a break here): the column-0 `pub fn render_tree(` item of
/// `render_sub_env.rs` (head to the first column-0 `}`, support.rs:493-501 `rust_top_fn`) holds the exact call that renders
/// `CLAUDE.template.md` as `CLAUDE.md` (SUB_GIT_LOCAL_ONLY C2); the file names `Agent_Card.template.json` and none of
/// `signing_key`·`a2a_signing`·`trusted_keys.json`·`runtime/a2a` (A2A_IDENTITY_PROOF_FAIL_CLOSED C4); `agent_control.rs`
/// holds `role/transport mismatch` (C3); `relay.rs` and `relay/*.rs` other than `selftest.rs` hold neither
/// `serve_library_requests` nor `library_request` (LIBRARY_GROUNDING_FAIL_CLOSED C5). And upstream
/// `branch_sync_selftest.rs:490-493` finds its guard-call anchor in `render_sub_env.rs` exactly once.
#[test]
fn policy_predicate_source_tokens_of_this_crate() {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{p:?}: {e}"));
    let render = read(&src_dir.join("render_sub_env.rs"));
    let lines: Vec<&str> = render.split('\n').collect();
    let start = lines
        .iter()
        .position(|l| l.starts_with("pub fn render_tree("))
        .expect("a column-0 `pub fn render_tree(` in render_sub_env.rs");
    let end = (start..lines.len())
        .find(|&i| lines[i] == "}" || (i == start && lines[i].ends_with('}')))
        .expect("the column-0 end of render_tree");
    let tree = lines[start..=end].join("\n");
    assert!(
        tree.contains(r#"render_file("CLAUDE.template.md", "CLAUDE.md", "md", &mut produced)"#),
        "render_tree renders the sub's CLAUDE.md"
    );
    assert!(render.contains("Agent_Card.template.json"));
    for token in [
        "signing_key",
        "a2a_signing",
        "trusted_keys.json",
        "runtime/a2a",
    ] {
        assert!(!render.contains(token), "render_sub_env.rs names {token}");
    }
    assert_eq!(
        render
            .matches("    let mut mismatch = topology_rules_mismatch(ctx, &topology, None);\n")
            .count(),
        1
    );
    assert!(read(&src_dir.join("agent_control.rs")).contains("role/transport mismatch"));
    let mut relay_files = vec![src_dir.join("relay.rs")];
    let mut module: Vec<PathBuf> = std::fs::read_dir(src_dir.join("relay"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|e| e == "rs")
                && p.file_name().is_some_and(|n| n != "selftest.rs")
        })
        .collect();
    module.sort();
    assert!(!module.is_empty());
    relay_files.extend(module);
    for file in &relay_files {
        let body = read(file);
        for token in ["serve_library_requests", "library_request"] {
            assert!(!body.contains(token), "{file:?} names {token}");
        }
    }
}

/// A usage error of the parsers: exit 2 with a usage block on stderr (`usage: …`).
fn usage_error(out: &Output) -> bool {
    out.status.code() == Some(2) && text(&out.stderr).to_ascii_lowercase().contains("usage")
}

/// The consumers' options no other check runs are taken by the parser: adversarial-benchmark `campaign_write` prints
/// `relay.sh --campaign-control reslice --campaign-id <c> --node <n>` for the agent (campaign_write_cases.rs:677), and
/// sync_to_sub.sh:239·:1376-1380 runs `render_sub_env.sh --topology <t> --tracked-list <f> [--hint-write-scopes <f>]`.
/// Each line is not a usage error (a domain answer passes: relay asks for `--context-id`, exit 1; render_sub_env finds no
/// manifest, exit 3), while the same line with one of its options renamed is one, with nothing on stdout (review r2 C-N7:
/// an argument probe, not the `--help` listing). relay runs in a tree of copies; render_sub_env in this tree (its guard
/// reads the rules) with the files in a scratch directory.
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
    let t = rules_topology();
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
                &t,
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
        /// The same parsed value, object keys in any order (key order is not part of an L2 value).
        pub fn same(&self, other: &Json) -> bool {
            match (self, other) {
                (Json::Obj(a), Json::Obj(b)) => {
                    a.len() == b.len()
                        && a.iter()
                            .all(|(k, v)| b.iter().any(|(k2, v2)| k == k2 && v.same(v2)))
                }
                (Json::Arr(a), Json::Arr(b)) => {
                    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same(y))
                }
                _ => self == other,
            }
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

/// sync_to_sub's Codex sub config decision (plan_26120822_41_18 R3), run from the delivered script bytes:
/// an installed config the render reproduces or the bare template is delivered without a stop; any other installed
/// bytes stop apply (dry-run only previews) unless HITL ② accepted that exact installed hash. The A2A render carries
/// the sub profile, so an ordinary overlay keeps an installed profile instead of erasing it.
#[test]
fn sync_to_sub_codex_config_drift_guard() {
    let script = std::fs::read_to_string(
        root().join(".claude/skills/upstream-version-watch/scripts/sync_to_sub.sh"),
    )
    .unwrap();
    let start = script
        .find("codex_config_verdict() {")
        .expect("verdict function");
    let end = script[start..]
        .find("# end codex_config_verdict")
        .map(|i| start + i)
        .expect("verdict end marker");
    let function = &script[start..end];
    let (inst, rend, bare, other) = (
        "a".repeat(64),
        "b".repeat(64),
        "c".repeat(64),
        "d".repeat(64),
    );
    for (installed, accepted, dry, want) in [
        ("", "", "0", "absent"),
        (rend.as_str(), "", "0", "same"),
        (bare.as_str(), "", "0", "bare"),
        (inst.as_str(), inst.as_str(), "0", "accepted"),
        (inst.as_str(), other.as_str(), "0", "drift"),
        (inst.as_str(), "", "0", "drift"),
        (inst.as_str(), "", "1", "review"),
    ] {
        let out = Command::new("bash")
            .arg("-c")
            .arg(format!("{function}\ncodex_config_verdict \"$@\""))
            .args(["verdict", installed, &rend, &bare, accepted, dry])
            .output()
            .unwrap();
        assert_eq!(
            text(&out.stdout).trim(),
            want,
            "installed={installed} accepted={accepted} dry={dry}"
        );
    }
    // Apply runs the guard in the source preflight (before remote mutation) and maps drift to exit 5.
    let preflight = &script[script.find("preflight_topology() {").unwrap()..];
    let preflight = &preflight[..preflight.find("\n}\n").unwrap()];
    assert!(preflight.contains("assert_codex_sub_config \"$t\" 0 || return $?"));
    assert!(script.contains("STOP(CODEX_SUB_CONFIG_DRIFT)") && script.contains("    return 5\n}"));
    // The presence-only stop and the separate two-file C22 path are gone; --c22-b now means --overlay-only.
    assert!(!script.contains("C22_SUB_CONFIG_REPLACEMENT") && !script.contains("deliver_c22"));
    assert!(script.contains("--c22-b) C22_B=1; OVERLAY_ONLY=1; shift ;;"));
    // An overlay-only (or dormant single) delivery does not render the variant Dockerfile, so it needs no resolved.json.
    let render = &script[script.find("render_topology() {").unwrap()..];
    let render = &render[..render.find("\n}\n").unwrap()];
    let gate = render
        .find("if buildkit_plane_skipped \"$1\"; then")
        .expect("buildkit gate");
    assert!(gate < render.find("--resolved").expect("variant render"));
    assert!(script
        .contains("buildkit_plane_skipped() {  # $1=topology\n    [ \"$OVERLAY_ONLY\" = \"1\" ]"));
}
