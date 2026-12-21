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

/// A repository holding only `hints/index.json` with one hint of model `m-one` under `tag`; `match` is gitless, so it
/// answers under the empty `PATH`, and its stdout names the tag of the repository it was pointed at.
fn index_repo(tag: &str) -> EmptyPathDir {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("hint-usage-repo-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    std::fs::create_dir(p.join("hints")).unwrap();
    let hint = format!(
        r#"{{"tag": "{tag}", "vllm": "0.31.0", "model": "m-one", "arch": "gb10", "recipe": "r1", "brief": "b", "grammar": "g"}}"#
    );
    std::fs::write(
        p.join(hintlib::core::REL_INDEX),
        format!(r#"{{"schema": 5, "hints": [{hint}]}}"#),
    )
    .unwrap();
    EmptyPathDir(p)
}

#[test]
fn repo_equals_value_reaches_the_subcommand_like_the_spaced_form() {
    let p = empty_path_dir("eq");
    let a = index_repo("hint/0.31.0/m-one/gb10-a/r1");
    let b = index_repo("hint/0.31.0/m-one/gb10-b/r1");
    let run = |repo_args: &[&str]| {
        let mut args = repo_args.to_vec();
        args.extend(["match", "--vllm", "0.31.0", "--model", "m-one", "--json"]);
        hint(&p.0, &args)
    };
    for (repo, own, other) in [(&a, "gb10-a", "gb10-b"), (&b, "gb10-b", "gb10-a")] {
        let dir = repo.0.to_str().unwrap();
        let spaced = run(&["--repo", dir]);
        let joined = run(&[&format!("--repo={dir}")]);
        assert_eq!(
            spaced.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&spaced.stderr)
        );
        assert_eq!(
            joined.status.code(),
            spaced.status.code(),
            "{}",
            String::from_utf8_lossy(&joined.stderr)
        );
        assert_eq!(
            joined.stdout, spaced.stdout,
            "`--repo=V` and `--repo V` answer the same"
        );
        let stdout = String::from_utf8_lossy(&joined.stdout);
        assert!(
            stdout.contains(own),
            "the answer names the repository given: {stdout}"
        );
        assert!(
            !stdout.contains(other),
            "the answer does not name the other repository: {stdout}"
        );
    }
}

#[test]
fn a_usage_error_is_exit_2_with_nothing_on_stdout() {
    let p = empty_path_dir("err");
    let cases: &[&[&str]] = &[
        &[],
        &["bogus"],
        &["--bogus"],
        &["publish"],
        &["catalog"],
        &["--repo"],
        &["--repo=.", "bogus"],
        &["--c"],
        &["match", "--vllm", "0.31.0", "--model", "m-one", "--repo=."],
        &[
            "continue",
            "--generated-utc",
            "2026-01-02T00:00:00Z",
            "--approved-by",
        ],
        &[
            "continue",
            "--generated-utc",
            "2026-01-02T00:00:00Z",
            "--approved-utc",
        ],
    ];
    for args in cases {
        let out = hint(&p.0, args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.stdout.is_empty(),
            "{args:?}: a usage error prints nothing on stdout"
        );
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
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.stderr.is_empty(),
            "{args:?}: help prints nothing on stderr"
        );
        assert!(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .any(|line| line.starts_with("Usage:")),
            "{args:?}"
        );
    }
}

#[test]
fn in_process_cli_captures_help_and_usage_errors() {
    for (argv, code) in [
        (&["catalog", "derive", "-h"][..], 0),
        (&["catalog", "bad-verb"][..], 2),
    ] {
        let args: Vec<String> = argv.iter().map(|arg| (*arg).to_owned()).collect();
        let (status, stdout, stderr) = hintlib::io::capture(|| hintlib::cli::main(&args));
        assert_eq!(status, code, "{argv:?}");
        if code == 0 {
            assert!(stderr.is_empty(), "{stderr}");
            assert!(
                stdout.contains("Usage:") && stdout.contains("--generated-kst"),
                "{stdout}"
            );
        } else {
            assert!(stdout.is_empty(), "{stdout}");
            assert!(stderr.contains("bad-verb"), "{stderr}");
        }
    }
}
