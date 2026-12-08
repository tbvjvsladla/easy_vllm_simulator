//! What the sync scripts and hint-publisher read from `completion_gate authorize` when the tripwires fail
//! (evs-rust-261122 c3, decision h13; callers `sync_branches.sh`, `sync_to_sub.sh`, hint-publisher `evidence/e1.rs`):
//! `authorize` runs `runtime_selftest.sh --tripwires-only` beside the program when `--repo-root` is the program's own
//! repository; a failing tripwire is a refusal (exit 2, `allowed` false, reason code `TRIPWIRE_FAILED`) and a passing one
//! is exit 0 with `allowed` true. The tripwire runner is a stub script; no network, GPU or sudo.
//!
//! The command lines (evs-rust-261122 c7, decision h11): `-h` exit 0 on stdout, a usage error exit 2 with the
//! `CLI_USAGE_ERROR` envelope whose fields the callers read, `--opt=value` = `--opt value`, and every command shape the
//! callers pass. The texts of help and messages are not fixed here.

use std::path::{Path, PathBuf};
use std::process::Command;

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
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "policy-gate-caller-{tag}-{}-{n}",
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

fn copy_tree(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), &to).unwrap();
        }
    }
}

#[test]
fn authorize_refuses_when_the_tripwires_fail_and_allows_when_they_pass() {
    for (stub, rc, allowed, refusal) in [
        ("exit 0\n", 0, "\"allowed\": true", false),
        (
            "echo '[tripwire] FAIL caller stub' >&2\nexit 1\n",
            2,
            "\"allowed\": false",
            true,
        ),
    ] {
        let s = scratch("tripwire");
        let repo = &s.0;
        copy_tree(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("checks/data/cg/fx"),
            repo,
        );
        copy_tree(
            &root().join(".claude/schemas"),
            &repo.join(".claude/schemas"),
        );
        let runtime = repo.join(".claude/policies/runtime");
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::write(runtime.join("runtime_selftest.sh"), stub).unwrap();
        let out = Command::new("bash")
            .arg("-c")
            .arg("exec -a \"$0\" \"$GATE_BIN\" \"$@\"")
            .arg(runtime.join("completion_gate.sh"))
            .args([
                "authorize",
                "--manifest",
                "a_ok.mf",
                "--mode",
                "experimental",
                "--action",
                "sync_branches",
                "--repo-root",
            ])
            .arg(repo)
            .env("GATE_BIN", env!("CARGO_BIN_EXE_completion_gate"))
            .current_dir(repo)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            out.status.code(),
            Some(rc),
            "{stdout}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(stdout.contains(allowed), "{stdout}");
        assert_eq!(stdout.contains("TRIPWIRE_FAILED"), refusal, "{stdout}");
    }
}

/// `bash <real completion_gate.sh> <args>` in `cwd` with `COMPLETION_GATE_BIN` = this build.
fn gate(cwd: &Path, args: &[&str]) -> std::process::Output {
    Command::new("bash")
        .arg(root().join(policy_gate::inputs::COMPLETION_GATE_LAUNCHER.rel))
        .args(args)
        .env("COMPLETION_GATE_BIN", env!("CARGO_BIN_EXE_completion_gate"))
        .current_dir(cwd)
        .output()
        .unwrap()
}

fn cli_fixtures() -> Scratch {
    let s = scratch("cli");
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("checks/data/cg/fx"),
        &s.0.join("fx"),
    );
    s
}

fn stdout_json(out: &std::process::Output) -> agent_runtime_support::serde_json::Value {
    agent_runtime_support::serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not one JSON document ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

fn keys(doc: &agent_runtime_support::serde_json::Value) -> Vec<String> {
    let mut k: Vec<String> = doc
        .as_object()
        .expect("a JSON object")
        .keys()
        .cloned()
        .collect();
    k.sort();
    k
}

const VERIFY_ENVELOPE: &[&str] = &[
    "certificate",
    "checked_evidence",
    "eligible_for_promotion",
    "exit_code",
    "identity",
    "messages",
    "reason_codes",
    "schema_version",
    "state",
    "task_class",
];
const AUTHORIZE_ENVELOPE: &[&str] = &[
    "action",
    "allowed",
    "authorization_state",
    "exit_code",
    "identity",
    "messages",
    "mode",
    "propagation_scope",
    "reason_codes",
    "schema_version",
    "task_class",
];

/// A usage error: exit 2, nothing on stderr, one `CLI_USAGE_ERROR` envelope on stdout with `exit_code` 2 and a message
/// string under the code. The text of the message is not fixed.
fn assert_usage_envelope(out: &std::process::Output, fields: &[&str], args: &[&str]) {
    assert_eq!(
        out.status.code(),
        Some(2),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "", "{args:?}");
    let doc = stdout_json(out);
    assert_eq!(keys(&doc), fields, "{args:?}");
    assert_eq!(
        doc["reason_codes"],
        agent_runtime_support::serde_json::json!(["CLI_USAGE_ERROR"]),
        "{args:?}"
    );
    assert_eq!(doc["exit_code"], 2, "{args:?}");
    assert!(doc["messages"]["CLI_USAGE_ERROR"].is_string(), "{args:?}");
    if fields == AUTHORIZE_ENVELOPE {
        assert_eq!(doc["allowed"], false, "{args:?}");
        assert!(doc["mode"].is_null() && doc["action"].is_null(), "{args:?}");
    }
}

/// `-h`/`--help` before the subcommand and after either subcommand: exit 0, the help on stdout, stderr empty.
#[test]
fn completion_gate_help_is_exit_0_on_stdout() {
    let s = cli_fixtures();
    for args in [
        &["-h"][..],
        &["--help"],
        &["verify", "-h"],
        &["verify", "--help"],
        &["authorize", "-h"],
        &["authorize", "--help"],
    ] {
        let out = gate(&s.0, args);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert_eq!(String::from_utf8_lossy(&out.stderr), "", "{args:?}");
        let help = String::from_utf8_lossy(&out.stdout);
        assert!(help.contains("completion_gate.sh"), "{args:?}: {help}");
        if args[0] == "authorize" {
            assert!(
                help.contains("--action") && help.contains("--mode"),
                "{help}"
            );
        }
    }
}

/// An absent executable behind the launcher is exit 127 with nothing on stdout (the sync scripts read that as "gate
/// unreadable") and a stderr that names the build script; no other program starts.
#[test]
fn completion_gate_launcher_without_its_executable_names_the_build() {
    let s = cli_fixtures();
    let out = Command::new("bash")
        .arg(root().join(policy_gate::inputs::COMPLETION_GATE_LAUNCHER.rel))
        .arg("--help")
        .env("COMPLETION_GATE_BIN", s.0.join("absent/completion_gate"))
        .current_dir(&s.0)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(127));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("build_rust_packages.sh"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Usage errors before a subcommand, in `verify`, and unknown arguments anywhere are the verify-shaped envelope; every
/// other error in `authorize` (a required option absent, a value outside the closed lists, an option without its value)
/// is the authorize-shaped one. The sync scripts call `authorize` without `--manifest`/`--mode` when their own caller
/// gave none and print the envelope they get.
#[test]
fn completion_gate_usage_errors_are_the_cli_usage_error_envelope() {
    let s = cli_fixtures();
    let verify_shaped: [&[&str]; 7] = [
        &[],
        &["frob"],
        &["verify"],
        &["verify", "--manifest"],
        &["verify", "--manifest", "fx/m_harness.mf", "--bogus", "x"],
        &["verify", "--manifest", "fx/m_harness.mf", "extra"],
        &[
            "authorize",
            "--manifest",
            "fx/a_ok.mf",
            "--mode",
            "experimental",
            "--action",
            "sync_branches",
            "extra",
        ],
    ];
    for args in verify_shaped {
        assert_usage_envelope(&gate(&s.0, args), VERIFY_ENVELOPE, args);
    }
    let repo = s.0.to_str().unwrap();
    let authorize_shaped: [&[&str]; 6] = [
        &[
            "authorize",
            "--action",
            "sync_branches",
            "--repo-root",
            repo,
        ],
        &[
            "authorize",
            "--action",
            "sync_to_sub",
            "--repo-root",
            repo,
            "--manifest",
            "fx/a_ok.mf",
        ],
        &["authorize", "--manifest", "fx/a_ok.mf"],
        &[
            "authorize",
            "--manifest",
            "fx/a_ok.mf",
            "--mode",
            "bad",
            "--action",
            "sync_to_sub",
        ],
        &[
            "authorize",
            "--manifest",
            "fx/a_ok.mf",
            "--mode",
            "experimental",
            "--action",
            "push",
        ],
        &[
            "authorize",
            "--manifest",
            "fx/a_ok.mf",
            "--mode",
            "experimental",
            "--action",
        ],
    ];
    for args in authorize_shaped {
        assert_usage_envelope(&gate(&s.0, args), AUTHORIZE_ENVELOPE, args);
    }
}

/// The command shapes the callers pass (sync_branches.sh: `--action --repo-root --manifest --mode`; sync_to_sub.sh the
/// same with `sync_to_sub`; hint-publisher e1: `--manifest --mode promotion --action --repo-root`; evidence_publisher
/// finalize and the regression suite: `verify --manifest M --repo-root R`) are accepted in any option order, and
/// `--opt=value` is the same invocation as `--opt value`: identical stdout and exit code.
#[test]
fn completion_gate_caller_shapes_and_equals_form_are_one_invocation() {
    let s = cli_fixtures();
    let same = |a: &[&str], b: &[&str]| {
        let (x, y) = (gate(&s.0, a), gate(&s.0, b));
        assert_eq!(x.status.code(), y.status.code(), "{a:?} vs {b:?}");
        assert_eq!(
            String::from_utf8_lossy(&x.stdout),
            String::from_utf8_lossy(&y.stdout),
            "{a:?} vs {b:?}"
        );
        let doc = stdout_json(&x);
        assert_ne!(
            doc["reason_codes"],
            agent_runtime_support::serde_json::json!(["CLI_USAGE_ERROR"]),
            "{a:?}"
        );
    };
    same(
        &[
            "verify",
            "--manifest",
            "fx/m_harness.mf",
            "--repo-root",
            "fx",
        ],
        &["verify", "--repo-root=fx", "--manifest=fx/m_harness.mf"],
    );
    for action in [
        "sync_branches",
        "sync_to_sub",
        "hint_finalize",
        "hint_verify",
        "hint_push",
    ] {
        for mode in ["experimental", "promotion"] {
            let hint_e1 = [
                "authorize",
                "--manifest",
                "fx/a_ok.mf",
                "--mode",
                mode,
                "--action",
                action,
                "--repo-root",
                "fx",
            ];
            let sync = [
                "authorize",
                "--action",
                action,
                "--repo-root",
                "fx",
                "--manifest",
                "fx/a_ok.mf",
                "--mode",
                mode,
            ];
            let eq_mode = format!("--mode={mode}");
            let eq_action = format!("--action={action}");
            let equals = [
                "authorize",
                "--manifest=fx/a_ok.mf",
                eq_mode.as_str(),
                eq_action.as_str(),
                "--repo-root=fx",
            ];
            same(&hint_e1, &sync);
            same(&hint_e1, &equals);
        }
    }
}

/// `doc_naming.sh`: `-h` is exit 0 with the help on stdout; an unknown option or a value given to the `--self-test`
/// flag is exit 2 with the message on stderr and nothing on stdout; no argument is exit 2 with the help on stderr;
/// `--self-test` (policy-distribution `doc_naming_shim_selftest`) is exit 0 with its PASS line.
#[test]
fn doc_naming_command_line() {
    let launcher = root().join(policy_gate::inputs::DOC_NAMING_LAUNCHER.rel);
    let run = |args: &[&str]| {
        Command::new("bash")
            .arg(&launcher)
            .args(args)
            .env("DOC_NAMING_BIN", env!("CARGO_BIN_EXE_doc_naming"))
            .output()
            .unwrap()
    };
    for args in [&["-h"][..], &["--help"]] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("--self-test"),
            "{args:?}"
        );
        assert_eq!(String::from_utf8_lossy(&out.stderr), "", "{args:?}");
    }
    for args in [&["--bogus"][..], &["--self-test=1"], &["extra"]] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "", "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
    let none = run(&[]);
    assert_eq!(none.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&none.stdout), "");
    assert!(String::from_utf8_lossy(&none.stderr).contains("--self-test"));
    let st = run(&["--self-test"]);
    assert_eq!(
        st.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&st.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&st.stdout),
        "[doc_naming shim] self-test PASS\n"
    );
}

/// `doc_naming.sh` in a tree without the bench naming launcher: exit 1, one stderr line that names the program, what
/// failed and the launcher path it looked for; nothing on stdout.
#[test]
fn doc_naming_without_its_bench_owner_names_the_missing_launcher() {
    let s = scratch("doc-naming");
    let launcher = s.0.join(policy_gate::inputs::DOC_NAMING_LAUNCHER.rel);
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::copy(
        root().join(policy_gate::inputs::DOC_NAMING_LAUNCHER.rel),
        &launcher,
    )
    .unwrap();
    let out = Command::new("bash")
        .arg(&launcher)
        .env("DOC_NAMING_BIN", env!("CARGO_BIN_EXE_doc_naming"))
        .env_remove("BENCH_REPORTING_API_LAUNCHER")
        .current_dir(&s.0)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    let want = format!(
        "doc_naming: cannot load the naming sources: ImportError: doc_naming: bench naming SSOT missing at {}",
        s.0.join(".claude/skills/adversarial-benchmark/scripts/bench_reporting_api.sh").display()
    );
    assert!(err.starts_with(&want), "{err}");
    assert!(!err.contains("Traceback"), "{err}");
}
