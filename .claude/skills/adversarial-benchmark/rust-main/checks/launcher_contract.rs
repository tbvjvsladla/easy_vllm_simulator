//! Contract checks of `terraforming_node/scripts/turn_budget.sh` and the `turn_budget` bin it starts (moved with the bin from
//! sweep_stop's `contract_checks_campaign`, plan_26120905 X3): what its consumers read (runtime-support/contract/consumers.tsv
//! `turn_budget` rows, native callers in terraforming rust-main) —
//! - the launcher honours `TURN_BUDGET_BIN` and `TURN_BUDGET_VALIDATE_ONLY=1`, refuses an absent executable with exit 127 and
//!   nothing on stdout, exports `TURN_BUDGET_OWNER_PATH` (= its own path unless the caller set it) and passes the arguments
//!   through unchanged;
//! - `--self-test` is exit 0 with `[PASS]` lines and no `[FAIL]` line; `--caps` prints `{max_turns, timeout_seconds, source}`;
//!   a declaration prints the declared values; a refused declaration is exit 1 with nothing on stdout; a usage error is exit 2.
//!
//! Values (L2) and exit codes, option names (L1) are fixed; message texts are not (L3).
use agent_runtime_support::serde_json::Value;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const LAUNCHER: &str = ".claude/skills/terraforming_node/scripts/turn_budget.sh";
const PLUMBING: &[&str] = &["TURN_BUDGET_BIN", "TURN_BUDGET_VALIDATE_ONLY", "TURN_BUDGET_OWNER_PATH"];

/// The repository root (this crate is `.claude/skills/adversarial-benchmark/rust-main/`).
fn root() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")).unwrap()
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(tag: &str) -> Scratch {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("adversarial-main-launcher-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    Scratch(std::fs::canonicalize(&p).unwrap())
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// An executable script written by `install -m 0755` in a child process (avoids ETXTBSY from a still-open write handle).
fn write_exe(path: &Path, body: &str) {
    let source = path.with_extension("install-source");
    std::fs::write(&source, body).unwrap();
    let st = Command::new("install").arg("-m").arg("0755").arg(&source).arg(path).stdin(Stdio::null()).status().unwrap();
    assert!(st.success(), "install {}", path.display());
}

/// `bash <launcher> <args>` in `cwd` with stdin closed, no inherited plumbing and the given environment.
fn bash(args: &[&str], cwd: &Path, env: &[(&str, &OsStr)]) -> Output {
    let mut cmd = Command::new("bash");
    cmd.arg(root().join(LAUNCHER)).args(args).current_dir(cwd).stdin(Stdio::null());
    for name in PLUMBING {
        cmd.env_remove(name);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

fn assert_rc(out: &Output, rc: i32, what: &str) {
    assert_eq!(
        out.status.code(),
        Some(rc),
        "{what}\nstdout:\n{}\nstderr:\n{}",
        text(&out.stdout),
        text(&out.stderr)
    );
}

fn env_value<'a>(dump: &'a str, key: &str) -> Option<&'a str> {
    dump.lines().find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix('=')))
}

fn names_option(listing: &str, opt: &str) -> bool {
    let part = |c: u8| c.is_ascii_alphanumeric() || c == b'-' || c == b'_';
    let b = listing.as_bytes();
    listing.match_indices(opt).any(|(at, _)| {
        let end = at + opt.len();
        (at == 0 || !part(b[at - 1])) && (end == b.len() || !part(b[end]))
    })
}

fn bin() -> &'static OsStr {
    OsStr::new(env!("CARGO_BIN_EXE_turn_budget"))
}

#[test]
fn launcher_override_validate_only_and_absent_executable() {
    let s = scratch("launcher");
    assert!(root().join(LAUNCHER).is_file(), "{LAUNCHER}");
    let absent = OsStr::new("/nonexistent/contract-check/bin");
    let out = bash(&["--help"], &s.0, &[("TURN_BUDGET_BIN", absent)]);
    assert_rc(&out, 127, "absent executable");
    assert!(out.stdout.is_empty(), "stdout of an absent executable");
    let one = OsStr::new("1");
    let out = bash(&[], &s.0, &[("TURN_BUDGET_BIN", bin()), ("TURN_BUDGET_VALIDATE_ONLY", one)]);
    assert_rc(&out, 0, "TURN_BUDGET_VALIDATE_ONLY");
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "availability check has no output");
    let out = bash(&[], &s.0, &[("TURN_BUDGET_BIN", absent), ("TURN_BUDGET_VALIDATE_ONLY", one)]);
    assert_rc(&out, 127, "TURN_BUDGET_VALIDATE_ONLY with an absent executable");
}

#[test]
fn launcher_exports_owner_path_and_passes_arguments() {
    let s = scratch("exports");
    let stub = s.0.join("stub.sh");
    write_exe(&stub, "#!/bin/sh\nenv\nfor a in \"$@\"; do printf 'ARG:%s\\n' \"$a\"; done\n");
    let owner = root().join(LAUNCHER).to_str().unwrap().to_string();
    let out = bash(
        &["--x", "a b"],
        &s.0,
        &[("TURN_BUDGET_BIN", stub.as_os_str()), ("TURN_BUDGET_VALIDATE_ONLY", OsStr::new("0"))],
    );
    assert_rc(&out, 0, "stub run");
    let dump = text(&out.stdout);
    assert_eq!(env_value(&dump, "TURN_BUDGET_OWNER_PATH"), Some(owner.as_str()));
    assert_eq!(env_value(&dump, "TURN_BUDGET_VALIDATE_ONLY"), None, "a value other than 1 is not handed on");
    let args: Vec<&str> = dump.lines().filter_map(|l| l.strip_prefix("ARG:")).collect();
    assert_eq!(args, ["--x", "a b"], "arguments");
    let out = bash(
        &[],
        &s.0,
        &[("TURN_BUDGET_BIN", stub.as_os_str()), ("TURN_BUDGET_OWNER_PATH", OsStr::new("/caller/owner"))],
    );
    assert_rc(&out, 0, "stub run with a caller owner");
    assert_eq!(env_value(&text(&out.stdout), "TURN_BUDGET_OWNER_PATH"), Some("/caller/owner"));
}

#[test]
fn self_test_caps_and_declaration() {
    let s = scratch("turn-budget");
    let run = |args: &[&str]| bash(args, &s.0, &[("TURN_BUDGET_BIN", bin())]);
    let json = |out: &Output| -> Value {
        agent_runtime_support::serde_json::from_str(&text(&out.stdout)).expect("stdout is one JSON document")
    };
    let out = run(&["--self-test"]);
    assert_rc(&out, 0, "--self-test");
    let so = text(&out.stdout);
    assert!(so.contains("[PASS]") && !so.contains("[FAIL]"), "{so}");

    let out = run(&["--caps"]);
    assert_rc(&out, 0, "--caps");
    let doc = json(&out);
    assert!(doc["max_turns"].is_number() && doc["timeout_seconds"].is_number() && doc["source"].is_string(), "{doc}");

    let out = run(&["--max-turns", "10", "--timeout-seconds", "600", "--source", "contract"]);
    assert_rc(&out, 0, "declaration");
    let doc = json(&out);
    assert_eq!(doc["max_turns"].to_string(), "10");
    assert_eq!(doc["timeout_seconds"].to_string(), "600");
    assert_eq!(doc["source"].as_str(), Some("contract"));

    for args in [
        &["--max-turns", "10", "--timeout-seconds", "600"][..],
        &["--max-turns", "0", "--timeout-seconds", "600", "--source", "x"],
    ] {
        let out = run(args);
        assert_rc(&out, 1, "refused declaration");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
    let out = run(&["--max-turns", "abc", "--source", "x"]);
    assert_rc(&out, 2, "usage");
    assert!(out.stdout.is_empty());
    let out = run(&["--help"]);
    assert_rc(&out, 0, "--help");
    let help = text(&out.stdout);
    for opt in ["--max-turns", "--timeout-seconds", "--source", "--caps", "--self-test"] {
        assert!(names_option(&help, opt), "turn_budget option {opt}");
    }
}
