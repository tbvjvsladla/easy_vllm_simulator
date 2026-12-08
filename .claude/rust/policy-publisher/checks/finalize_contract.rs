//! What `evidence_publisher finalize` hands its callers (evs-rust-261122 c10-policy-gate-defects):
//! - a harness_change publication finalized without `--runtime-json` is not judged at the runtime tier: no
//!   `PRE_RUNTIME_NOT_HEALTHY`, a non-null `state`, a written work manifest, and the publisher does not invent a
//!   `runtime` block;
//! - a failed library ingest is reported on stderr with the whole stderr of the ingest command (the cause line comes
//!   first and diagnostic detail follows it), and the gate JSON on stdout and the exit code come out as they would without the
//!   failure (registry LIBRARY_GROUNDING_FAIL_CLOSED C4: an ingest failure never blocks publication).
//!
//! The program runs for real through its launcher with `--repo-root` set to a scratch directory. The ingest command is
//! a stand-in wiki-desk launcher in the scratch root.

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
            "policy-publisher-finalize-{tag}-{}-{n}",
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

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn gate_bin() -> PathBuf {
    let p = root().join(".claude/rust/policy-gate/target/release/completion_gate");
    assert!(
        p.is_file(),
        "the built repository's completion_gate is required: {}",
        p.display()
    );
    p
}

fn publish(cwd: &Path, args: &[&str]) -> Output {
    Command::new("bash")
        .arg(root().join(policy_publisher::EVIDENCE_PUBLISHER_LAUNCHER.rel))
        .args(args)
        .env(
            "EVIDENCE_PUBLISHER_BIN",
            env!("CARGO_BIN_EXE_evidence_publisher"),
        )
        .env("COMPLETION_GATE_BIN", gate_bin())
        .current_dir(cwd)
        .output()
        .unwrap()
}

const CAUSE: &str = "INGEST_CAUSE_MARKER_계약 파일은 정확히 하나여야 한다";

/// A stand-in launcher with the cause on the first stderr line and a long diagnostic.
const FAILING_CLI: &str = r#"
[[ $1 == wiki-desk && $2 == sync && $3 == --apply && $4 == --root ]] || exit 2
printf '%s\n' 'Error: INGEST_CAUSE_MARKER_계약 파일은 정확히 하나여야 한다' >&2
for ((i=0; i<40; i++)); do printf 'diagnostic %d: fixture detail\n' "$i" >&2; done
exit 1
"#;

fn harness_publication(tag: &str) -> Scratch {
    let s = scratch(tag);
    write(
        &s.0.join("identity.json"),
        r#"{"model": "m", "gpu": "GB10", "vllm": "0.0.0", "quant": null, "topology": "single", "tp": 1}"#,
    );
    let r = s.0.to_str().unwrap();
    let out = publish(
        &s.0,
        &[
            "init",
            "--repo-root",
            r,
            "--topic",
            "h1",
            "--task-class",
            "harness_change",
            "--generated-utc",
            "2026-01-01T00:00:00Z",
            "--identity-json",
            "identity.json",
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    s
}

fn finalize(s: &Scratch) -> Output {
    publish(
        &s.0,
        &[
            "finalize",
            "--repo-root",
            s.0.to_str().unwrap(),
            "--topic",
            "h1",
        ],
    )
}

#[test]
fn a_harness_change_without_runtime_json_is_not_judged_at_the_runtime_tier() {
    let s = harness_publication("noruntime");
    let out = finalize(&s);
    let so = String::from_utf8_lossy(&out.stdout);
    assert!(!so.contains("PRE_RUNTIME_NOT_HEALTHY"), "{so}");
    assert!(so.contains("RUNTIME_TIER_NOT_APPLICABLE"), "{so}");
    assert!(!so.contains("\"state\": null"), "{so}");
    let manifest =
        std::fs::read_to_string(s.0.join("docs/_evidence/h1.work-manifest.json")).unwrap();
    assert!(
        !manifest.contains("\"runtime\""),
        "the publisher must not invent a runtime block: {manifest}"
    );
}

#[test]
fn a_failed_ingest_reports_the_whole_stderr_and_does_not_block_publication() {
    let plain = harness_publication("ingest-plain");
    let expected = finalize(&plain);

    let s = harness_publication("ingest-fail");
    write(
        &s.0.join(".claude/skills/wiki-desk/rust/launch.sh"),
        FAILING_CLI,
    );
    let out = finalize(&s);
    let se = String::from_utf8_lossy(&out.stderr);
    assert!(se.contains("입고 실패(rc=1)"), "{se}");
    assert!(
        se.contains(CAUSE),
        "the cause line is first in the stderr and must survive: {se}"
    );
    assert!(
        se.contains("diagnostic 39"),
        "the whole stderr is carried: {se}"
    );
    assert_eq!(out.status.code(), expected.status.code());
    assert_eq!(
        out.stdout, expected.stdout,
        "the gate JSON does not depend on the ingest"
    );
}
