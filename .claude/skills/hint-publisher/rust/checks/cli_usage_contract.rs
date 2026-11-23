//! What a caller of `hint` reads from its command line: a usage error is exit 2 with nothing on stdout, `-h` in any
//! spelling is exit 0 with the help text on stdout, and `--repo` may be written `--repo=V` before the subcommand.
//! The executable runs with an empty `PATH` (no git, no docker, no network): these answers come before any work.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn hint(path_dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hint"))
        .args(args)
        .env_clear()
        .env("PATH", path_dir)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// An empty directory used as the whole `PATH`; removed when dropped, a removal error other than "already gone" fails the test.
struct EmptyPathDir(PathBuf);

impl Drop for EmptyPathDir {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound && !std::thread::panicking() {
                panic!("cannot remove {}: {e}", self.0.display());
            }
        }
    }
}

fn empty_path_dir(tag: &str) -> EmptyPathDir {
    let p = std::env::temp_dir().join(format!("hint-usage-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&p).unwrap();
    EmptyPathDir(p)
}

#[test]
fn a_usage_error_is_exit_2_with_nothing_on_stdout() {
    let p = empty_path_dir("err");
    let cases: [&[&str]; 8] = [
        &[],
        &["bogus"],
        &["--bogus"],
        &["publish"],
        &["catalog"],
        &["--repo"],
        &["--repo=.", "bogus"],
        &["--c"],
    ];
    for args in cases {
        let out = hint(&p.0, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        assert!(out.stdout.is_empty(), "{args:?}: a usage error prints nothing on stdout");
    }
}

#[test]
fn help_in_every_spelling_is_exit_0_on_stdout() {
    let p = empty_path_dir("help");
    let cases: [&[&str]; 6] = [
        &["-h"],
        &["--help"],
        &["--he"],
        &["publish", "-h"],
        &["catalog", "derive", "-h"],
        &["--repo=/nonexistent", "lint", "-h"],
    ];
    for args in cases {
        let out = hint(&p.0, args);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stdout).starts_with("usage:"), "{args:?}");
    }
}
