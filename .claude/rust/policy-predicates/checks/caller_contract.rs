//! What `harness_verify` (stage 3, `policy-audit/src/harness.rs`) reads from the three predicate launchers
//! (evs-rust-261122 c3, decision h13; h11 for the one entry point that takes options): each launcher run without
//! arguments is exit 0 on the checkout and exit 1 on a root without the owners it reads, so a missing owner can never
//! read as a pass; `claim_predicates` answers an unknown option or a missing value with exit 2 and nothing on stdout.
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
        let p = std::env::temp_dir().join(format!("policy-predicates-caller-{}-{n}", std::process::id()));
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
        assert_eq!(out.status.code(), Some(1), "{}: {}", l.0, String::from_utf8_lossy(&out.stderr));
    }
    let out = launch(CLAIM, &[], Some(&s.0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"verdict\": \"FAIL\""));
}

/// The companion and runtime-patch suites pass on the checkout; the stderr summary `Ran <n> tests` shows that cases ran
/// (an exit 0 of a suite that ran nothing is a failure).
#[test]
fn the_companion_suites_pass_on_the_checkout_having_run_cases() {
    for l in [COMPANION, PATCH] {
        let out = launch(l, &[], None);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{}\nstderr:\n{stderr}", l.0);
        let ran: usize = stderr
            .lines()
            .find_map(|line| line.strip_prefix("Ran ")?.split(' ').next()?.parse().ok())
            .unwrap_or_else(|| panic!("{}: no `Ran <n> tests` line:\n{stderr}", l.0));
        assert!(ran >= 1, "{}: no case ran", l.0);
    }
}

#[test]
fn claim_predicates_usage_errors_are_exit_2_with_nothing_on_stdout() {
    for args in [&["--bogus"][..], &["--clause"], &["--clause=KV_ABSOLUTE_CLAMP_PORTABILITY.C1"]] {
        let out = launch(CLAIM, args, None);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}
