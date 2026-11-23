//! What an agent running `verify_distribution.sh` reads from it (evs-rust-261122 c3, decision h13; named in workflow.md
//! and the adversarial-benchmark SKILL.md): a failing checkout is exit 1 with one JSON report on stdout whose `verdict`
//! is FAIL, and `--json-out PATH` writes that same report to PATH. Observed behaviour only; no external command.

use std::path::{Path, PathBuf};
use std::process::Command;

const LAUNCHER_REL: &str = ".claude/policies/runtime/verify_distribution.sh";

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

/// A scratch checkout holding a copy of the launcher and the two files the run reads before its first check
/// (`.dockerignore`, terraforming_node SKILL.md); everything else is absent, so the checks that need it fail.
fn failing_checkout() -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("policy-distribution-caller-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    let s = Scratch(std::fs::canonicalize(&p).unwrap());
    let launcher = s.0.join(LAUNCHER_REL);
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::copy(root().join(LAUNCHER_REL), &launcher).unwrap();
    std::fs::write(s.0.join(".dockerignore"), "").unwrap();
    let skill = s.0.join(".claude/skills/terraforming_node/SKILL.md");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    std::fs::write(skill, "").unwrap();
    s
}

#[test]
fn a_failing_checkout_is_exit_1_with_the_fail_report_on_stdout_and_in_json_out() {
    let s = failing_checkout();
    let report = s.0.join("report.json");
    let out = Command::new("bash")
        .arg(s.0.join(LAUNCHER_REL))
        .args(["--json-out", report.to_str().unwrap()])
        .env("VERIFY_DISTRIBUTION_BIN", env!("CARGO_BIN_EXE_verify_distribution"))
        .current_dir(&s.0)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("\"verdict\": \"FAIL\""), "{stdout}");
    let written = std::fs::read_to_string(&report).unwrap();
    assert_eq!(written.trim_end(), stdout.trim_end(), "--json-out holds the report printed on stdout");
}
