//! What the sync scripts and hint-publisher read from `completion_gate authorize` when the tripwires fail
//! (evs-rust-261122 c3, decision h13; callers `sync_branches.sh`, `sync_to_sub.sh`, hint-publisher `evidence/e1.rs`):
//! `authorize` runs `runtime_selftest.sh --tripwires-only` beside the program when `--repo-root` is the program's own
//! repository; a failing tripwire is a refusal (exit 2, `allowed` false, reason code `TRIPWIRE_FAILED`) and a passing one
//! is exit 0 with `allowed` true. The tripwire runner is a stub script; no network, GPU or sudo.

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
        let p = std::env::temp_dir().join(format!("policy-gate-caller-{tag}-{}-{n}", std::process::id()));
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
        ("echo '[tripwire] FAIL caller stub' >&2\nexit 1\n", 2, "\"allowed\": false", true),
    ] {
        let s = scratch("tripwire");
        let repo = &s.0;
        copy_tree(&Path::new(env!("CARGO_MANIFEST_DIR")).join("checks/data/cg/fx"), repo);
        copy_tree(&root().join(".claude/schemas"), &repo.join(".claude/schemas"));
        let runtime = repo.join(".claude/policies/runtime");
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::write(runtime.join("runtime_selftest.sh"), stub).unwrap();
        let out = Command::new("bash")
            .arg("-c")
            .arg("exec -a \"$0\" \"$GATE_BIN\" \"$@\"")
            .arg(runtime.join("completion_gate.sh"))
            .args(["authorize", "--manifest", "a_ok.mf", "--mode", "experimental", "--action", "sync_branches", "--repo-root"])
            .arg(repo)
            .env("GATE_BIN", env!("CARGO_BIN_EXE_completion_gate"))
            .current_dir(repo)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(rc), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
        assert!(stdout.contains(allowed), "{stdout}");
        assert_eq!(stdout.contains("TRIPWIRE_FAILED"), refusal, "{stdout}");
    }
}

/// `doc_naming.sh` in a tree without the bench naming launcher: exit 1, one stderr line that names the program, what
/// failed and the launcher path it looked for; nothing on stdout.
#[test]
fn doc_naming_without_its_bench_owner_names_the_missing_launcher() {
    let s = scratch("doc-naming");
    let launcher = s.0.join(".claude/policies/runtime/doc_naming.sh");
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::copy(root().join(".claude/policies/runtime/doc_naming.sh"), &launcher).unwrap();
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
