//! What `harness_verify` (stage 3, `policy-audit/src/harness.rs`) reads from the three predicate launchers
//! (evs-rust-261122 c3, decision h13; h11 for the one entry point that takes options): each launcher run without
//! arguments is exit 0 on the checkout and exit 1 on a root without the owners it reads, so a missing owner can never
//! read as a pass. The command line is clap's: `-h` is exit 0 with the usage on stdout, an unknown option (and for
//! `claim_predicates` a `--clause` without a value) is exit 2 with nothing on stdout; `--clause ID` and `--clause=ID`
//! are the same.
//! No external command is needed; the launchers run this build's executables.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CLAIM: (&str, &str, &str) = (
    ".claude/policies/predicates/claim_predicates.sh",
    "CLAIM_PREDICATES_BIN",
    env!("CARGO_BIN_EXE_claim_predicates"),
);
const COMPANION: (&str, &str, &str) = (
    ".claude/policies/predicates/companion_predicate.sh",
    "COMPANION_PREDICATE_BIN",
    env!("CARGO_BIN_EXE_companion_predicate"),
);
const PATCH: (&str, &str, &str) = (
    ".claude/policies/predicates/runtime_patch_predicate.sh",
    "RUNTIME_PATCH_PREDICATE_BIN",
    env!("CARGO_BIN_EXE_runtime_patch_predicate"),
);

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

fn empty_root() -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "policy-predicates-caller-{}-{n}",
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

/// `bash <launcher> <args>` with the override = this build, cwd = the checkout; `judged` = `POLICY_PREDICATES_REPO`
/// (None: unset, the launcher's own checkout is judged).
fn launch(l: (&str, &str, &str), args: &[&str], judged: Option<&Path>) -> Output {
    let mut c = Command::new("bash");
    c.arg(root().join(l.0))
        .args(args)
        .env(l.1, l.2)
        .env_remove("POLICY_PREDICATES_REPO")
        .current_dir(root());
    if let Some(r) = judged {
        c.env("POLICY_PREDICATES_REPO", r);
    }
    c.output().unwrap()
}

#[test]
fn every_launcher_is_exit_1_on_a_root_without_its_owners() {
    let s = empty_root();
    for l in [CLAIM, COMPANION, PATCH] {
        let out = launch(l, &[], Some(&s.0));
        assert_eq!(
            out.status.code(),
            Some(1),
            "{}: {}",
            l.0,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let out = launch(CLAIM, &[], Some(&s.0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"verdict\": \"FAIL\""));
}

/// The companion and runtime-patch suites pass on the checkout (a passing run prints nothing; the exit code is the answer).
#[test]
fn the_companion_suites_pass_on_the_checkout() {
    for l in [COMPANION, PATCH] {
        let out = launch(l, &[], None);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}\nstderr:\n{}",
            l.0,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn every_launcher_answers_help_with_usage_on_stdout_and_exit_0() {
    for l in [CLAIM, COMPANION, PATCH] {
        for flag in ["-h", "--help"] {
            let out = launch(l, &[flag], None);
            assert_eq!(out.status.code(), Some(0), "{} {flag}", l.0);
            assert!(
                String::from_utf8_lossy(&out.stdout).contains("Usage:"),
                "{} {flag}",
                l.0
            );
        }
    }
}

#[test]
fn every_launcher_answers_an_unknown_option_with_exit_2_and_nothing_on_stdout() {
    for l in [CLAIM, COMPANION, PATCH] {
        let out = launch(l, &["--bogus"], None);
        assert_eq!(out.status.code(), Some(2), "{}", l.0);
        assert!(out.stdout.is_empty(), "{}", l.0);
    }
}

#[test]
fn claim_predicates_clause_without_a_value_is_exit_2_with_nothing_on_stdout() {
    let out = launch(CLAIM, &["--clause"], None);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
}

/// `--clause ID` and `--clause=ID` run only that clause: on a root without the owners both fail with the same verdict,
/// which names that clause; on the checkout two clauses given with both spellings pass.
#[test]
fn claim_predicates_clause_option_takes_a_separate_or_an_attached_value() {
    let s = empty_root();
    let id = "KV_ABSOLUTE_CLAMP_PORTABILITY.C1";
    let separate = launch(CLAIM, &["--clause", id], Some(&s.0));
    let attached = launch(
        CLAIM,
        &["--clause=KV_ABSOLUTE_CLAMP_PORTABILITY.C1"],
        Some(&s.0),
    );
    assert_eq!(
        separate.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&separate.stderr)
    );
    assert_eq!(attached.status.code(), separate.status.code());
    assert_eq!(attached.stdout, separate.stdout);
    assert!(String::from_utf8_lossy(&separate.stdout).contains(id));
    let both = launch(
        CLAIM,
        &["--clause", id, "--clause=KV_ABSOLUTE_CLAMP_PORTABILITY.C2"],
        None,
    );
    assert_eq!(
        both.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&both.stdout)
    );
}
