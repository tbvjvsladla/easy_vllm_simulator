//! What the callers of the policy-selftest launchers read (evs-rust-261122 c3, decision h13): the pre-commit hook runs
//! `runtime_selftest.sh --tripwires-only` and refuses the commit on any non-zero exit; harness_verify (stage 2) and
//! policy-distribution run `runtime_selftest.sh` without arguments and read exit 0 / non-zero. Observed behaviour only:
//! exit codes and stdout. The launchers need nothing but bash; no network, GPU or sudo.
//!
//! The command lines (evs-rust-261122 c7, decision h11): `-h` exit 0 on stdout, a usage error exit 2 on stderr,
//! `--opt=value` = `--opt value`, and the shapes the callers pass (`--tripwires-only`, `--self-test`,
//! `--root R --tripwire`, `--root R --inventory OUT --files …`, `--repo R [--format json|text]`).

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
        let p = std::env::temp_dir().join(format!(
            "policy-selftest-caller-{tag}-{}-{n}",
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

/// `bash <launcher> <args>` in `cwd`, the override variable set to `bin`.
fn launch(launcher: &Path, var: &str, bin: &str, cwd: &Path, args: &[&str]) -> Output {
    Command::new("bash")
        .arg(launcher)
        .args(args)
        .env(var, bin)
        // A temporary directory may live inside the campaign checkout.
        .env("GIT_CEILING_DIRECTORIES", cwd.parent().unwrap())
        .current_dir(cwd)
        .output()
        .unwrap()
}

/// The hook fails closed on an absent executable: each launcher answers exit 127 with nothing on stdout, so a missing
/// build can never read as "tripwires passed".
#[test]
fn an_absent_executable_is_exit_127_with_nothing_on_stdout() {
    let s = scratch("absent");
    for (rel, var) in [
        (RUNTIME_REL, "RUNTIME_SELFTEST_BIN"),
        (ANTIPATTERN_REL, "ANTIPATTERN_SCAN_BIN"),
        (LINT_REL, "CONSTITUTION_LINT_BIN"),
    ] {
        let launcher = root().join(rel);
        assert!(launcher.is_file(), "{rel}");
        let out = launch(
            &launcher,
            var,
            "/nonexistent/bin",
            &s.0,
            &["--tripwires-only"],
        );
        assert_eq!(out.status.code(), Some(127), "{rel}: {}", text(&out.stderr));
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
    let out = launch(
        &launcher,
        "RUNTIME_SELFTEST_BIN",
        env!("CARGO_BIN_EXE_runtime_selftest"),
        &s.0,
        &[],
    );
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    let err = text(&out.stderr);
    assert!(
        err.lines()
            .any(|l| l.starts_with("runtime_selftest: regression suite failed: ")),
        "{err}"
    );
    assert!(!err.contains("Traceback"), "{err}");
}

/// `constitution_lint.sh --help` is exit 0 and its usage line names the launcher.
#[test]
fn the_lint_help_names_its_launcher() {
    let s = scratch("lint-help");
    let out = launch(
        &root().join(LINT_REL),
        "CONSTITUTION_LINT_BIN",
        env!("CARGO_BIN_EXE_constitution_lint"),
        &s.0,
        &["--help"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let help = text(&out.stdout);
    assert!(
        help.contains("  bash .claude/policies/runtime/constitution_lint.sh [--repo .]"),
        "{help}"
    );
    assert!(!help.contains("python3"), "{help}");
}

fn runtime(cwd: &Path, args: &[&str]) -> Output {
    launch(
        &root().join(RUNTIME_REL),
        "RUNTIME_SELFTEST_BIN",
        env!("CARGO_BIN_EXE_runtime_selftest"),
        cwd,
        args,
    )
}

fn antipattern(cwd: &Path, args: &[&str]) -> Output {
    launch(
        &root().join(ANTIPATTERN_REL),
        "ANTIPATTERN_SCAN_BIN",
        env!("CARGO_BIN_EXE_antipattern_scan"),
        cwd,
        args,
    )
}

fn lint(cwd: &Path, args: &[&str]) -> Output {
    launch(
        &root().join(LINT_REL),
        "CONSTITUTION_LINT_BIN",
        env!("CARGO_BIN_EXE_constitution_lint"),
        cwd,
        args,
    )
}

/// Help is exit 0 on stdout with stderr empty; a usage error (unknown option, a value given to a flag, an option
/// without its value, a value outside a closed list, a stray positional) is exit 2 with the message on stderr and
/// nothing on stdout. The texts are not fixed (evs-rust-261122 c7, decision h11).
#[test]
fn help_is_exit_0_and_usage_errors_are_exit_2_on_stderr() {
    let s = scratch("usage");
    type Run = fn(&Path, &[&str]) -> Output;
    let progs: [(&str, Run); 3] = [
        ("runtime_selftest", runtime),
        ("antipattern_scan", antipattern),
        ("constitution_lint", lint),
    ];
    for (name, run) in progs {
        for args in [&["-h"][..], &["--help"]] {
            let out = run(&s.0, args);
            assert_eq!(
                out.status.code(),
                Some(0),
                "{name} {args:?}: {}",
                text(&out.stderr)
            );
            assert!(!out.stdout.is_empty(), "{name} {args:?}");
            assert_eq!(text(&out.stderr), "", "{name} {args:?}");
        }
    }
    let bad: [(&str, Run, &[&str]); 9] = [
        ("runtime_selftest", runtime, &["--bogus"]),
        ("runtime_selftest", runtime, &["--tripwires-only", "extra"]),
        ("runtime_selftest", runtime, &["--tripwires-only=1"]),
        ("antipattern_scan", antipattern, &["--bogus", "x"]),
        ("antipattern_scan", antipattern, &["--files", "a", "--root"]),
        ("antipattern_scan", antipattern, &["--tripwire=1"]),
        ("constitution_lint", lint, &["--format", "yaml"]),
        ("constitution_lint", lint, &["--repo"]),
        ("constitution_lint", lint, &["extra"]),
    ];
    for (name, run, args) in bad {
        let out = run(&s.0, args);
        assert_eq!(out.status.code(), Some(2), "{name} {args:?}");
        assert_eq!(text(&out.stdout), "", "{name} {args:?}");
        assert!(!out.stderr.is_empty(), "{name} {args:?}");
    }
}

/// The pre-commit hook and completion_gate run `runtime_selftest.sh --tripwires-only`: outside a canonical checkout the
/// tripwires are skipped (exit 0, the reason on stderr), never a usage error.
#[test]
fn tripwires_only_is_accepted() {
    let s = scratch("tw");
    let launcher = s.0.join(RUNTIME_REL);
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::copy(root().join(RUNTIME_REL), &launcher).unwrap();
    let out = launch(
        &launcher,
        "RUNTIME_SELFTEST_BIN",
        env!("CARGO_BIN_EXE_runtime_selftest"),
        &s.0,
        &["--tripwires-only"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("[tripwire] SKIPPED"),
        "{}",
        text(&out.stderr)
    );
}

/// `antipattern_scan.sh` without an action (`--self-test`, `--tripwire`, `--inventory`) prints its help on stdout and
/// is exit 2; `--opt=value` is `--opt value` in any order; `--files` with no value before another option is an empty
/// list, which `--tripwire` reads as "nothing to scan" (not "the staged files") and `--inventory` as "every harness
/// file" (here: a scratch root outside git, so exit 1).
#[test]
fn antipattern_scan_options() {
    let s = scratch("ap-opts");
    std::fs::write(s.0.join("a.sh"), "X=\"${X:-4321}\"\n").unwrap();
    let r = s.0.to_str().unwrap();
    let none = antipattern(&s.0, &["--root", r]);
    assert_eq!(none.status.code(), Some(2));
    assert!(!none.stdout.is_empty());
    let (one, two, all) = (
        s.0.join("one.jsonl"),
        s.0.join("two.jsonl"),
        s.0.join("all.jsonl"),
    );
    let (one_s, two_s, all_s) = (
        one.to_str().unwrap(),
        two.to_str().unwrap(),
        all.to_str().unwrap(),
    );
    let eq_root = format!("--root={r}");
    let eq_inv = format!("--inventory={two_s}");
    for args in [
        vec!["--root", r, "--inventory", one_s, "--files", "a.sh"],
        vec!["--files", "a.sh", eq_inv.as_str(), eq_root.as_str()],
    ] {
        let out = antipattern(&s.0, &args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
    let a = std::fs::read_to_string(&one).unwrap();
    assert!(a.contains("\"shell-default\""), "{a}");
    assert_eq!(a, std::fs::read_to_string(&two).unwrap());
    let every = antipattern(&s.0, &["--root", r, "--files", "--inventory", all_s]);
    assert_eq!(every.status.code(), Some(1), "{}", text(&every.stderr));
    assert!(
        text(&every.stderr).contains("git ls-files"),
        "{}",
        text(&every.stderr)
    );
    let real = root();
    let nothing = antipattern(
        &s.0,
        &["--root", real.to_str().unwrap(), "--files", "--tripwire"],
    );
    assert_eq!(nothing.status.code(), Some(0), "{}", text(&nothing.stderr));
}

/// policy-distribution runs `antipattern_scan.sh --self-test` and `constitution_lint.sh --self-test` and reads exit 0.
#[test]
fn self_tests_are_exit_0() {
    let s = scratch("self-tests");
    for (name, out) in [
        ("antipattern_scan", antipattern(&s.0, &["--self-test"])),
        ("constitution_lint", lint(&s.0, &["--self-test"])),
    ] {
        assert_eq!(
            out.status.code(),
            Some(0),
            "{name}: {}{}",
            text(&out.stdout),
            text(&out.stderr)
        );
    }
}

/// closing_sequence.sh runs `constitution_lint.sh --repo <repo>`; `--repo=R --format=json` is `--repo R --format json`.
#[test]
fn constitution_lint_caller_shapes() {
    let s = scratch("lint-shapes");
    std::fs::write(s.0.join("CLAUDE.md"), "# c\n").unwrap();
    let r = s.0.to_str().unwrap();
    let text_out = lint(&s.0, &["--repo", r]);
    assert_eq!(
        text_out.status.code(),
        Some(0),
        "{}",
        text(&text_out.stderr)
    );
    assert!(
        text(&text_out.stdout).starts_with("[constitution_lint]"),
        "{}",
        text(&text_out.stdout)
    );
    let eq_repo = format!("--repo={r}");
    let (a, b) = (
        lint(&s.0, &["--repo", r, "--format", "json"]),
        lint(&s.0, &["--format=json", eq_repo.as_str()]),
    );
    assert_eq!(a.status.code(), Some(0));
    assert_eq!(text(&a.stdout), text(&b.stdout));
    assert!(text(&a.stdout).starts_with('{'), "{}", text(&a.stdout));
}

/// `antipattern_scan.sh --inventory`: a shell default past u64 is written as its digits, a trivial one is not listed,
/// and a `.py` file (no tracked `.py` remains) has no inventory rows.
#[test]
fn the_inventory_lists_shell_defaults_and_no_python_rows() {
    let s = scratch("inventory");
    std::fs::write(
        s.0.join("a.sh"),
        "X=\"${X:-123456789012345678901234567890}\"\nY=\"${Y:-4321}\"\nZ=\"${Z:-8}\"\n",
    )
    .unwrap();
    std::fs::write(
        s.0.join("b.py"),
        "BIG = 123456789012345678901234567890\nV = \"1.2.3\"\n",
    )
    .unwrap();
    let inv = s.0.join("inv.jsonl");
    let root_arg = s.0.to_str().unwrap();
    let args = [
        "--root",
        root_arg,
        "--inventory",
        inv.to_str().unwrap(),
        "--files",
        "a.sh",
        "b.py",
    ];
    let out = launch(
        &root().join(ANTIPATTERN_REL),
        "ANTIPATTERN_SCAN_BIN",
        env!("CARGO_BIN_EXE_antipattern_scan"),
        &s.0,
        &args,
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let body = std::fs::read_to_string(&inv).unwrap();
    let defaults: Vec<&str> = body
        .lines()
        .filter(|l| l.contains("\"shell-default\""))
        .collect();
    assert_eq!(defaults.len(), 2, "{body}");
    assert!(
        defaults[0].contains("\"line\": 1, ")
            && defaults[0].contains("\"value\": 123456789012345678901234567890, "),
        "{body}"
    );
    assert!(
        defaults[1].contains("\"line\": 2, ") && defaults[1].contains("\"value\": 4321, "),
        "{body}"
    );
    assert!(
        body.lines().all(|l| l.starts_with("{\"file\": \"a.sh\", ")),
        "{body}"
    );
}
