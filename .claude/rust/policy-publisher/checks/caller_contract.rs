//! The command line of `evidence_publisher.sh` as its callers read it (evs-rust-261122 c7, decision h11):
//! - `-h`/`--help`, before a subcommand or after one, is exit 0 with the help on stdout and stderr empty;
//! - a usage error (no subcommand, an unknown one, a required option absent, an option without its value, a value
//!   outside a closed list, an unknown option or a stray positional, a value given to `--self-test`) is exit 2 with one
//!   JSON envelope on stdout — exactly `schema_version`, `ok` false, `reason_codes` `["CLI_USAGE_ERROR"]` and a message
//!   string under that code — and stderr empty; hint-publisher `evidence/e4.rs` reads `reason_codes` and `messages`;
//! - the shapes hint-publisher `e4.rs` passes (`<subcommand> --repo-root <repo> …`, an empty `--certificate-src ""`
//!   included), the documented `record-capacity-rejection` and `--self-test` (policy-selftest `suite.rs`) get past the
//!   parser; `--opt=value` is the same invocation as `--opt value`.
//!
//! The program runs through its launcher with `--repo-root` set to a scratch directory, so the subcommands stop at
//! their first input check (nothing is written into the repository). The texts of help and messages are not fixed.
//! No network, GPU or sudo, and no clock.

use agent_runtime_support::serde_json::{self, json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn root() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).unwrap()
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound && !std::thread::panicking() {
                panic!("removing {}: {e}", self.0.display());
            }
        }
    }
}

fn scratch(tag: &str) -> Scratch {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "policy-publisher-caller-{tag}-{}-{n}",
            std::process::id()
        ));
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

/// `bash evidence_publisher.sh <args>` with this build behind the launcher, cwd = `cwd`.
fn publish(cwd: &Path, args: &[&str]) -> Output {
    Command::new("bash")
        .arg(root().join(policy_publisher::EVIDENCE_PUBLISHER_LAUNCHER.rel))
        .args(args)
        .env(
            "EVIDENCE_PUBLISHER_BIN",
            env!("CARGO_BIN_EXE_evidence_publisher"),
        )
        .env(
            "COMPLETION_GATE_BIN",
            root().join(".claude/rust/policy-gate/target/release/completion_gate"),
        )
        .current_dir(cwd)
        .output()
        .unwrap()
}

fn envelope(out: &Output, args: &[&str]) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{args:?}: stdout is not one JSON document ({e}): {}{}",
            text(&out.stdout),
            text(&out.stderr)
        )
    })
}

const SUBCOMMANDS: [&str; 8] = [
    "init",
    "append-raw",
    "set-narrative",
    "record-capacity-rejection",
    "publish-benchmark",
    "publish-lite-report",
    "set-promotion-target",
    "finalize",
];

#[test]
fn help_is_exit_0_on_stdout() {
    let s = scratch("help");
    let mut cases: Vec<Vec<&str>> = vec![vec!["-h"], vec!["--help"]];
    cases.extend(SUBCOMMANDS.iter().map(|c| vec![*c, "-h"]));
    for args in &cases {
        let out = publish(&s.0, args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            text(&out.stdout)
        );
        assert_eq!(text(&out.stderr), "", "{args:?}");
        let help = text(&out.stdout);
        assert!(help.contains("evidence_publisher.sh"), "{args:?}: {help}");
        if args.len() == 2 {
            assert!(help.contains("--topic"), "{args:?}: {help}");
        }
    }
}

#[test]
fn usage_errors_are_the_cli_usage_error_envelope() {
    let s = scratch("usage");
    let r = s.0.to_str().unwrap();
    let bad: Vec<Vec<&str>> = vec![
        vec![],
        vec!["frob"],
        vec!["--self-test=1"],
        vec!["init"],
        vec!["init", "--repo-root", r, "--topic", "t"],
        vec!["init", "--topic"],
        vec![
            "init",
            "--topic",
            "t",
            "--task-class",
            "bogus",
            "--generated-utc",
            "u",
            "--identity-json",
            "i",
        ],
        vec![
            "init",
            "--topic",
            "t",
            "--task-class",
            "harness_change",
            "--generated-utc",
            "u",
            "--identity-json",
            "i",
            "--bogus",
            "x",
        ],
        vec![
            "init",
            "--topic",
            "t",
            "--task-class",
            "harness_change",
            "--generated-utc",
            "u",
            "--identity-json",
            "i",
            "--self-test",
        ],
        vec![
            "append-raw",
            "--topic",
            "t",
            "--kind",
            "bogus",
            "--src",
            "s",
            "--recorded-utc",
            "u",
        ],
        vec!["finalize", "--topic", "t", "extra"],
    ];
    for args in &bad {
        let out = publish(&s.0, args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            text(&out.stdout)
        );
        assert_eq!(text(&out.stderr), "", "{args:?}");
        let doc = envelope(&out, args);
        let mut keys: Vec<&str> = doc
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["messages", "ok", "reason_codes", "schema_version"],
            "{args:?}"
        );
        assert_eq!(doc["ok"], false, "{args:?}");
        assert_eq!(doc["reason_codes"], json!(["CLI_USAGE_ERROR"]), "{args:?}");
        assert!(doc["messages"]["CLI_USAGE_ERROR"].is_string(), "{args:?}");
    }
}

#[test]
fn caller_shapes_get_past_the_parser() {
    let s = scratch("shapes");
    let r = s.0.to_str().unwrap();
    let u = "2026-01-01T00:00:00Z";
    let shapes: Vec<Vec<&str>> = vec![
        vec![
            "init",
            "--repo-root",
            r,
            "--topic",
            "t",
            "--task-class",
            "full_benchmark",
            "--generated-utc",
            u,
            "--identity-json",
            "i.json",
            "--benchmark-mode",
            "full",
            "--benchmark-verdict",
            "PASS",
        ],
        vec![
            "init",
            "--repo-root",
            r,
            "--topic",
            "t",
            "--task-class",
            "hint_map_only",
            "--generated-utc",
            u,
            "--identity-json",
            "i.json",
            "--benchmark-mode",
            "lite",
            "--benchmark-verdict",
            "PASS",
            "--downgrade-from",
            "full_benchmark",
            "--downgrade-reason",
            "run_failed",
        ],
        vec![
            "append-raw",
            "--repo-root",
            r,
            "--topic",
            "t",
            "--kind",
            "simlog",
            "--src",
            "s",
            "--recorded-utc",
            u,
            "--dest-name",
            "d",
        ],
        vec![
            "set-narrative",
            "--repo-root",
            r,
            "--topic",
            "t",
            "--kind",
            "devlog",
            "--narrative-file",
            "n.md",
            "--author",
            "hint.sh(evidence.drive_publisher)",
            "--generated-utc",
            u,
        ],
        vec![
            "record-capacity-rejection",
            "--repo-root",
            r,
            "--topic",
            "t",
            "--gate-evidence-src",
            "g",
            "--reason",
            "x",
            "--recorded-utc",
            u,
        ],
        vec![
            "publish-benchmark",
            "--repo-root",
            r,
            "--topic",
            "t",
            "--verdict",
            "PASS",
            "--generated-utc",
            u,
            "--bench-report-src",
            "b.md",
            "--certificate-src",
            "c.yaml",
            "--verdict-json-src",
            "v.json",
        ],
        vec![
            "publish-lite-report",
            "--repo-root",
            r,
            "--topic",
            "t",
            "--generated-utc",
            u,
            "--bench-report-src",
            "b.md",
            "--certificate-src",
            "",
        ],
        vec![
            "set-promotion-target",
            "--repo-root",
            r,
            "--topic",
            "t",
            "--tag",
            "hint/x",
            "--topology",
            "single",
            "--anchor",
            "a",
            "--generated-utc",
            u,
        ],
        vec![
            "finalize",
            "--repo-root",
            r,
            "--topic",
            "t",
            "--pii-scan-json",
            "p.json",
            "--runtime-json",
            "rt.json",
        ],
    ];
    for args in &shapes {
        let out = publish(&s.0, args);
        let doc = envelope(&out, args);
        assert_ne!(
            doc["reason_codes"],
            json!(["CLI_USAGE_ERROR"]),
            "{args:?}: {doc}"
        );
        let eq: Vec<String> = args[1..]
            .chunks(2)
            .map(|kv| {
                if kv.len() == 2 {
                    format!("{}={}", kv[0], kv[1])
                } else {
                    kv[0].to_string()
                }
            })
            .collect();
        let mut eq_args: Vec<&str> = vec![args[0]];
        eq_args.extend(eq.iter().rev().map(String::as_str));
        let again = publish(&s.0, &eq_args);
        assert_eq!(again.status.code(), out.status.code(), "{eq_args:?}");
        assert_eq!(text(&again.stdout), text(&out.stdout), "{eq_args:?}");
    }
}

#[test]
fn self_test_is_exit_0() {
    let s = scratch("self-test");
    let out = publish(&s.0, &["--self-test"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
}
