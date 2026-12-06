//! What the callers of the py-boundary-guard launchers read (evs-rust-261122 c3, decision h13): the pre-commit hook
//! (`py_boundary_guard.sh check --staged-additions`) and policy-distribution (`inline_python_scan.sh`) refuse on any
//! non-zero exit, and the campaign `deps-allow` check runs `crate_allow.sh`. Observed behaviour only: exit code and
//! stdout. No external command is needed.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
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
        let p = std::env::temp_dir().join(format!("pybg-caller-{tag}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    Scratch(p)
}

/// Every launcher refuses an absent executable with exit 127 and an empty stdout (the hook fails closed on it). The probe is
/// `--help`, which each real bin answers with exit 0, so the 127 comes from the absent override and not from the bin.
#[test]
fn an_absent_executable_is_exit_127_with_nothing_on_stdout() {
    let s = scratch("absent");
    for (launcher, var) in [
        (
            ".claude/policies/runtime/py_boundary_guard.sh",
            "PY_BOUNDARY_GUARD_BIN",
        ),
        (
            ".claude/rust/py-boundary-guard/inline_python_scan.sh",
            "INLINE_PYTHON_SCAN_BIN",
        ),
        (
            ".claude/rust/py-boundary-guard/crate_allow.sh",
            "CRATE_ALLOW_BIN",
        ),
    ] {
        let path = root().join(launcher);
        assert!(path.is_file(), "{launcher}");
        let out = Command::new("bash")
            .arg(&path)
            .arg("--help")
            .env(var, "/nonexistent/evs-caller-bin")
            .current_dir(&s.0)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(127),
            "{launcher}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stdout.is_empty(), "{launcher}");
    }
}
