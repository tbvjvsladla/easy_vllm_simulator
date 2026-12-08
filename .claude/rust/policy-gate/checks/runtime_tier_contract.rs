//! Where `completion_gate verify` applies the runtime tier (evs-rust-261122 c10-policy-gate-defects):
//! a harness_change that served nothing (no `runtime` block, no `conditions.actual_trial`) is not judged at the runtime
//! tier and goes on to the evidence tier with the informational reason code `RUNTIME_TIER_NOT_APPLICABLE`; every other
//! shape keeps `PRE_RUNTIME_NOT_HEALTHY`. The harness_change class never reaches promotion, so `authorize --mode
//! promotion` stays closed. The manifests are written into a scratch repository; no network, GPU or sudo, no clock.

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
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "policy-gate-runtime-tier-{tag}-{}-{n}",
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

const IDENTITY: &str = r#"{"model":"m","gpu":"NVIDIA GB10","vllm":"0.31.0","quant":"nvfp4","topology":"single","tp":1}"#;
const HARNESS_EVIDENCE: &str = r#""evidence":{"plan":{"path":"docs/plan.md"},"devlog":{"path":"docs/devlog.md"},"testlog":{"path":"docs/testlog.md"}},"pii_scan":{"passed":true,"scanned_paths":["docs/plan.md","docs/devlog.md","docs/testlog.md"]}"#;

/// A scratch repository holding the fixture documents and one manifest named `m.json`.
fn repo_with(manifest_tail: &str, task_class: &str) -> Scratch {
    let s = scratch("repo");
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("checks/data/cg/fx"),
        &s.0,
    );
    let manifest = format!(
        r#"{{"schema_version":1,"identity":{IDENTITY},"task_class":"{task_class}",{manifest_tail}}}"#
    );
    std::fs::write(s.0.join("m.json"), manifest).unwrap();
    s
}

fn gate(repo: &Path, args: &[&str]) -> Output {
    Command::new("bash")
        .arg(root().join(policy_gate::inputs::COMPLETION_GATE_LAUNCHER.rel))
        .env("COMPLETION_GATE_BIN", env!("CARGO_BIN_EXE_completion_gate"))
        .args(args)
        .arg("--manifest")
        .arg(repo.join("m.json"))
        .arg("--repo-root")
        .arg(repo)
        .current_dir(repo)
        .output()
        .unwrap()
}

fn field(stdout: &str, key: &str) -> String {
    let line = stdout
        .lines()
        .find(|l| l.trim_start().starts_with(&format!("\"{key}\":")))
        .unwrap_or_else(|| panic!("no {key}: {stdout}"));
    line.trim()
        .trim_start_matches(&format!("\"{key}\":"))
        .trim()
        .trim_end_matches(',')
        .to_string()
}

fn reason_codes(stdout: &str) -> Vec<String> {
    let at = stdout
        .find("\"reason_codes\": [")
        .unwrap_or_else(|| panic!("no reason_codes: {stdout}"));
    let rest = &stdout[at + "\"reason_codes\": [".len()..];
    let body = &rest[..rest.find(']').unwrap()];
    let mut codes: Vec<String> = body
        .split(',')
        .map(|c| c.trim().trim_matches('"').to_string())
        .filter(|c| !c.is_empty())
        .collect();
    codes.sort();
    codes
}

fn verify(repo: &Path) -> (Option<i32>, String) {
    let out = gate(repo, &["verify"]);
    (out.status.code(), String::from_utf8(out.stdout).unwrap())
}

#[test]
fn a_harness_change_that_served_nothing_skips_the_runtime_tier() {
    let s = repo_with(HARNESS_EVIDENCE, "harness_change");
    let (rc, so) = verify(&s.0);
    assert_eq!(rc, Some(1), "{so}");
    assert_eq!(field(&so, "state"), "\"evidence-complete\"", "{so}");
    assert_eq!(
        reason_codes(&so),
        [
            "PROMOTION_REQUIRES_FULL_BENCHMARK_CLASS",
            "RUNTIME_TIER_NOT_APPLICABLE"
        ],
        "{so}"
    );
}

#[test]
fn an_actual_trial_without_a_runtime_block_is_still_not_healthy() {
    let s = repo_with(
        &format!(r#""conditions":{{"actual_trial":true}},{HARNESS_EVIDENCE}"#),
        "harness_change",
    );
    let (rc, so) = verify(&s.0);
    assert_eq!(rc, Some(1), "{so}");
    assert_eq!(field(&so, "state"), "null", "{so}");
    assert_eq!(reason_codes(&so), ["PRE_RUNTIME_NOT_HEALTHY"], "{so}");
}

#[test]
fn a_runtime_block_is_judged_even_when_empty() {
    let s = repo_with(
        &format!(r#""runtime":{{}},{HARNESS_EVIDENCE}"#),
        "harness_change",
    );
    let (_, so) = verify(&s.0);
    assert_eq!(reason_codes(&so), ["PRE_RUNTIME_NOT_HEALTHY"], "{so}");
}

#[test]
fn a_minor_patch_without_a_runtime_block_keeps_the_runtime_tier() {
    let tail = r#""evidence":{"verification":{"path":"docs/testlog.md"},"commit":{"path":"docs/devlog.md"}},"pii_scan":{"passed":true,"scanned_paths":["docs/testlog.md","docs/devlog.md"]}"#;
    let s = repo_with(tail, "minor_patch");
    let (rc, so) = verify(&s.0);
    assert_eq!(rc, Some(1), "{so}");
    assert_eq!(field(&so, "state"), "null", "{so}");
    assert_eq!(reason_codes(&so), ["PRE_RUNTIME_NOT_HEALTHY"], "{so}");
}

#[test]
fn promotion_stays_closed_for_a_harness_change_that_served_nothing() {
    let a_ok = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("checks/data/cg/fx/a_ok.mf"),
    )
    .unwrap();
    let approval = &a_ok[a_ok.find("\"execution_approval\"").unwrap()..a_ok.rfind('}').unwrap()];
    let tail = format!("{HARNESS_EVIDENCE},{approval}");
    let s = repo_with(&tail, "harness_change");
    let out = gate(
        &s.0,
        &[
            "authorize",
            "--mode",
            "promotion",
            "--action",
            "sync_to_sub",
        ],
    );
    let so = String::from_utf8(out.stdout).unwrap();
    assert_eq!(field(&so, "allowed"), "false", "{so}");
    assert!(so.contains("PROMOTION_GATE_NOT_ELIGIBLE"), "{so}");
}
