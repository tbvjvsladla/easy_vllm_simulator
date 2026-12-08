//! `publish_install_request` without `--topology` asks the topology owner. The owner is the Rust launcher
//! `.claude/skills/terraforming_node/scripts/manifest_contract.sh`; until plan_26111717 the program looked for the deleted
//! `manifest_contract.py`, so every run without `--topology` was refused even in a complete repository.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

const OWNER_REFUSAL: &str = "manifest_contract 소유자를 찾지 못했다";

fn fixture(with_owner: bool) -> tempfile_dir::TempDir {
    let dir = tempfile_dir::TempDir::new();
    let root = dir.path();
    let bin = root.join("fixture-bin");
    std::fs::create_dir(&bin).unwrap();
    let git = bin.join("git");
    // Exercise the real branch probe with a local response for its exact argv.
    std::fs::write(
        &git,
        r#"#!/bin/sh
[ "$#" = 5 ] && [ "$1" = -C ] && [ "$2" = "$PWD" ] &&
    [ "$3" = rev-parse ] && [ "$4" = --abbrev-ref ] && [ "$5" = HEAD ] || exit 2
printf 'single-node\n'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    let scripts = root.join(".claude/skills/terraforming_node/scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    if with_owner {
        std::fs::write(scripts.join("manifest_contract.sh"), "#!/bin/bash\n").unwrap();
    }
    // the program resolves its doc-naming owner before the topology (the real file; it is only called after the topology)
    let naming = root.join(".claude/skills/wiki-desk/rust/target/release");
    std::fs::create_dir_all(&naming).unwrap();
    let real = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../wiki-desk/rust/target/release/wiki-doc-naming");
    std::fs::copy(&real, naming.join("wiki-doc-naming")).expect("built wiki-doc-naming");
    dir
}

fn run(repo: &Path) -> (i32, String) {
    let paths = std::iter::once(repo.join("fixture-bin")).chain(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>(),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_publish_install_request"))
        .env("PATH", std::env::join_paths(paths).unwrap())
        .args(["--generated-utc", "2026-08-18T05:00:00Z", "--repo"])
        .arg(repo)
        .args(["--out-dir", "out"])
        .current_dir(repo)
        .output()
        .expect("publish_install_request");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn the_rust_owner_launcher_satisfies_the_topology_owner_check() {
    let dir = fixture(true);
    let (code, stderr) = run(dir.path());
    assert_eq!(
        code, 0,
        "owner present: the request must be published without --topology: {stderr}"
    );
    assert!(
        !stderr.contains(OWNER_REFUSAL),
        "owner present but refused: {stderr}"
    );
    assert!(
        !stderr.contains("No module named"),
        "Python import wording must be gone: {stderr}"
    );
}

#[test]
fn a_repository_without_the_owner_is_still_refused_explicitly() {
    let dir = fixture(false);
    let (code, stderr) = run(dir.path());
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains(OWNER_REFUSAL), "{stderr}");
    assert!(stderr.contains("manifest_contract.sh"), "{stderr}");
}

/// Minimal self-cleaning temporary directory (no extra crate).
mod tempfile_dir {
    use std::path::{Path, PathBuf};
    pub struct TempDir(PathBuf);
    impl TempDir {
        pub fn new() -> Self {
            let base = std::env::temp_dir();
            let pid = std::process::id();
            for n in 0u32.. {
                let p = base.join(format!("install-request-owner-{pid}-{n}"));
                if std::fs::create_dir(&p).is_ok() {
                    return TempDir(p);
                }
            }
            unreachable!()
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
