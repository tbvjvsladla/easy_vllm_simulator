//! What `upstream-version-watch/scripts/closing_sequence.sh` reads from `hint catalog classify --index I --rc R`
//! (`read -r rc n` on its stdout, evs-rust-261122 c3): for `--rc 0` the second field is the number of `object: absent-local`
//! rows, `0` included; an unreadable index leaves it empty ("cannot classify" is not "0 absent"); for any other rc there is
//! no second field. The first field is the exit code the derive reports for a remote-only tag, and the exit is 0 in every
//! case. The launcher `scripts/hint.sh` runs with `HINT_BIN` = this build; no git, no network.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound && !std::thread::panicking() {
                panic!("cannot remove {}: {e}", self.0.display());
            }
        }
    }
}

fn scratch(tag: &str) -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("hint-caller-{tag}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    Scratch(std::fs::canonicalize(&p).unwrap())
}

/// `bash scripts/hint.sh <args>` with `HINT_BIN` = this build (the consumers' form).
fn hint(cwd: &Path, args: &[&str]) -> Output {
    let skill = std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap();
    Command::new("bash")
        .arg(skill.join("scripts/hint.sh"))
        .args(args)
        .env("HINT_BIN", env!("CARGO_BIN_EXE_hint"))
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn catalog_classify_fields_for_the_closing_sequence() {
    let s = scratch("classify");
    let index = s.0.join("index.json");
    let classify = |rc: &str| {
        let repo = s.0.to_str().unwrap();
        let out = hint(
            &s.0,
            &[
                "--repo",
                repo,
                "catalog",
                "classify",
                "--index",
                index.to_str().unwrap(),
                "--rc",
                rc,
            ],
        );
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    std::fs::write(
        &index,
        r#"{"schema": 5, "hints": [{"tag": "hint/0.31.0/m-one/gb10-x/r1", "object": "present"}]}"#,
    )
    .unwrap();
    let none = classify("0");
    assert_eq!(none.len(), 2, "rc 0 gives the code and the count: {none:?}");
    let missing = none[0].clone();
    assert!(
        missing.parse::<u8>().is_ok_and(|code| code > 0),
        "the first field is a non-zero exit code: {missing}"
    );
    assert_eq!(none[1], "0", "no absent row is the count 0");

    std::fs::write(
        &index,
        r#"{"schema": 5, "hints": [{"tag": "hint/0.31.0/m-one/gb10-x/r1", "object": "absent-local"}, {"tag": "hint/0.30.0/o/h100/r2"}]}"#,
    )
    .unwrap();
    assert_eq!(classify("0"), [missing.clone(), "1".to_string()]);
    assert_eq!(
        classify("1").as_slice(),
        std::slice::from_ref(&missing),
        "a non-zero rc has no count field"
    );

    std::fs::remove_file(&index).unwrap();
    assert_eq!(
        classify("0"),
        [missing],
        "an unreadable index leaves the count field empty"
    );
}
