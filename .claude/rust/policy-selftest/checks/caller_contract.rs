//! What the callers of the policy-selftest launchers read (evs-rust-261122 c3, decision h13): the pre-commit hook runs
//! `runtime_selftest.sh --tripwires-only` and refuses the commit on any non-zero exit; harness_verify (stage 2) and
//! policy-distribution run `runtime_selftest.sh` without arguments and read exit 0 / non-zero. Observed behaviour only:
//! exit codes and stdout. The launchers need nothing but bash; no network, GPU or sudo.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const RUNTIME_REL: &str = ".claude/policies/runtime/runtime_selftest.sh";
const ANTIPATTERN_REL: &str = ".claude/policies/runtime/antipattern_scan.sh";
const LINT_REL: &str = ".claude/policies/runtime/constitution_lint.sh";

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
        let p = std::env::temp_dir().join(format!("policy-selftest-caller-{tag}-{}-{n}", std::process::id()));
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

/// `bash <launcher> <args>` in `cwd`, the override variable set to `bin`.
fn launch(launcher: &Path, var: &str, bin: &str, cwd: &Path, args: &[&str]) -> Output {
    Command::new("bash")
        .arg(launcher)
        .args(args)
        .env(var, bin)
        .current_dir(cwd)
        .output()
        .unwrap()
}

/// The hook fails closed on an absent executable: each launcher answers exit 2 with nothing on stdout, so a missing
/// build can never read as "tripwires passed".
#[test]
fn an_absent_executable_is_exit_2_with_nothing_on_stdout() {
    let s = scratch("absent");
    for (rel, var) in [
        (RUNTIME_REL, "RUNTIME_SELFTEST_BIN"),
        (ANTIPATTERN_REL, "ANTIPATTERN_SCAN_BIN"),
        (LINT_REL, "CONSTITUTION_LINT_BIN"),
    ] {
        let launcher = root().join(rel);
        assert!(launcher.is_file(), "{rel}");
        let out = launch(&launcher, var, "/nonexistent/bin", &s.0, &["--tripwires-only"]);
        assert_eq!(out.status.code(), Some(2), "{rel}: {}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "", "{rel}");
    }
}

/// harness_verify stage 2 and policy-distribution run the regression suite with no arguments: outside a full checkout
/// (a directory holding only a copy of the launcher) the answer is exit 1, never a silent pass.
#[test]
fn the_regression_suite_fails_closed_outside_a_checkout() {
    let s = scratch("suite");
    let launcher = s.0.join(RUNTIME_REL);
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::copy(root().join(RUNTIME_REL), &launcher).unwrap();
    let out = launch(&launcher, "RUNTIME_SELFTEST_BIN", env!("CARGO_BIN_EXE_runtime_selftest"), &s.0, &[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    let err = text(&out.stderr);
    assert!(err.lines().any(|l| l.starts_with("runtime_selftest: regression suite failed: ")), "{err}");
    assert!(!err.contains("Traceback"), "{err}");
}

/// `constitution_lint.sh --help` is exit 0 and its usage line names the launcher.
#[test]
fn the_lint_help_names_its_launcher() {
    let s = scratch("lint-help");
    let out = launch(&root().join(LINT_REL), "CONSTITUTION_LINT_BIN", env!("CARGO_BIN_EXE_constitution_lint"), &s.0, &["--help"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let help = text(&out.stdout);
    assert!(help.contains("  bash .claude/policies/runtime/constitution_lint.sh [--repo .]"), "{help}");
    assert!(!help.contains("python3"), "{help}");
}

/// `antipattern_scan.sh --inventory`: a shell default past u64 is written as its digits, a trivial one is not listed,
/// and a `.py` file (no tracked `.py` remains) has no inventory rows.
#[test]
fn the_inventory_lists_shell_defaults_and_no_python_rows() {
    let s = scratch("inventory");
    std::fs::write(s.0.join("a.sh"), "X=\"${X:-123456789012345678901234567890}\"\nY=\"${Y:-4321}\"\nZ=\"${Z:-8}\"\n").unwrap();
    std::fs::write(s.0.join("b.py"), "BIG = 123456789012345678901234567890\nV = \"1.2.3\"\n").unwrap();
    let inv = s.0.join("inv.jsonl");
    let root_arg = s.0.to_str().unwrap();
    let args = ["--root", root_arg, "--inventory", inv.to_str().unwrap(), "--files", "a.sh", "b.py"];
    let out = launch(&root().join(ANTIPATTERN_REL), "ANTIPATTERN_SCAN_BIN", env!("CARGO_BIN_EXE_antipattern_scan"), &s.0, &args);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let body = std::fs::read_to_string(&inv).unwrap();
    let defaults: Vec<&str> = body.lines().filter(|l| l.contains("\"shell-default\"")).collect();
    assert_eq!(defaults.len(), 2, "{body}");
    assert!(defaults[0].contains("\"line\": 1, ") && defaults[0].contains("\"value\": 123456789012345678901234567890, "), "{body}");
    assert!(defaults[1].contains("\"line\": 2, ") && defaults[1].contains("\"value\": 4321, "), "{body}");
    assert!(body.lines().all(|l| l.starts_with("{\"file\": \"a.sh\", ")), "{body}");
}
