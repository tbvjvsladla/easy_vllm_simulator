//! code_table_scan (h30): the real tree passes, the planted self-test fails every negative case, and the bin run on
//! throwaway git repositories built from `checks/data/code_table/` keeps the committed-baseline ratchet, the input
//! errors (exit 2) and the launcher codes (127 missing, 126 not executable). No clock is read: scratch directories are
//! named by pid and a counter.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_code_table_scan")
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

const LAUNCHER: &str = ".claude/policies/runtime/code_table_scan.sh";

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(tag: &str) -> Scratch {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ctscan-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Scratch(dir)
}

fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("checks/data/code_table")
            .join(name),
    )
    .unwrap()
}

fn write(dir: &Path, rel: &str, body: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

const PLACED: [(&str, &str); 15] = [
    ("codes.tsv", ".claude/rules/codes.tsv"),
    ("reason_families.tsv", ".claude/rules/reason_families.tsv"),
    (
        "allowlist.tsv",
        ".claude/rust/py-boundary-guard/code_table_allowlist.tsv",
    ),
    (
        "exec_map.tsv",
        ".claude/rust/py-boundary-guard/code_table_exec_map.tsv",
    ),
    (
        "consumers.tsv",
        ".claude/rust/runtime-support/contract/consumers.tsv",
    ),
    (
        "consumers.md",
        ".claude/rust/runtime-support/contract/consumers.md",
    ),
    ("types.md", ".claude/rust/runtime-support/contract/types.md"),
    ("Cargo.toml", "fx/Cargo.toml"),
    ("main.rs", "fx/src/main.rs"),
    ("lib.rs", "fx/src/lib.rs"),
    ("tool.sh", "fx/scripts/tool.sh"),
    ("cli.ts", "fx/web/cli.ts"),
    ("data.json", "fx/data.json"),
    ("x.schema.json", "fx/x.schema.json"),
    ("frozen.json", "fx/frozen/rec.json"),
];

/// A git repository holding the planted base tree at the real paths, committed once.
fn planted(tag: &str) -> Scratch {
    let s = scratch(tag);
    git(&s.0, &["init", "-q"]);
    for (name, rel) in PLACED {
        write(&s.0, rel, &fixture(name));
    }
    git(&s.0, &["add", "-A"]);
    git(&s.0, &["commit", "-q", "-m", "base"]);
    s
}

fn check(dir: &Path) -> Output {
    git(dir, &["add", "-A"]);
    Command::new(bin())
        .args(["check", "--repo"])
        .arg(dir)
        .output()
        .unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn replace(dir: &Path, rel: &str, from: &str, to: &str) {
    let p = dir.join(rel);
    let body = std::fs::read_to_string(&p).unwrap();
    assert!(body.contains(from), "{rel} holds {from:?}");
    std::fs::write(p, body.replacen(from, to, 1)).unwrap();
}

#[test]
fn the_real_tree_passes() {
    let out = Command::new(bin())
        .args(["check", "--repo"])
        .arg(root())
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout {}\nstderr {}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert!(
        text(&out.stdout).starts_with("[code_table_scan] PASS "),
        "{}",
        text(&out.stdout)
    );
}

#[test]
fn the_self_test_fails_every_negative_case() {
    let out = Command::new(bin()).arg("--self-test").output().unwrap();
    let stdout = text(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout {stdout}\nstderr {}",
        text(&out.stderr)
    );
    assert!(stdout.contains("CASE base tree: PASS"), "{stdout}");
    for tag in [
        "EXIT-NOT-IN-TABLE",
        "VALUE-NOT-IN-TABLE",
        "ALLOW-STALE",
        "EXIT-UNMAPPED",
        "ALLOW-GREW-WITHOUT-REF",
        "TABLE-FORMAT",
        "VALUE-RETIRED",
        "RETIRED-IN-PATTERN",
        "EXIT-RETIRED",
        "TABLE-CASE-DUP",
        "DOC-MARKER-MISSING",
        "CONSUMER-EXIT-UNRESOLVED",
        "TABLE-CLASH-NEW-WITHOUT-REF",
        "TABLE-CLASH-GREW",
        "MAP-STALE",
        "FAMILY-FORMAT",
    ] {
        assert!(
            stdout.contains(&format!("× {tag})")),
            "{tag} missing from\n{stdout}"
        );
    }
    assert_eq!(
        stdout.lines().filter(|l| l.starts_with("CASE ")).count(),
        32,
        "{stdout}"
    );
}

#[test]
fn the_planted_tree_passes_and_a_value_outside_the_table_fails() {
    let s = planted("value");
    let out = check(&s.0);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    write(&s.0, "fx/data.json", &fixture("data_unknown.json"));
    let out = check(&s.0);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    assert!(
        text(&out.stdout).starts_with("VALUE-NOT-IN-TABLE fx/data.json:"),
        "{}",
        text(&out.stdout)
    );
}

#[test]
fn a_grown_count_needs_an_approval_ref_against_head() {
    let s = planted("grow");
    write(&s.0, "fx/scripts/tool.sh", &fixture("tool_grew.sh"));
    let allow = ".claude/rust/py-boundary-guard/code_table_allowlist.tsv";
    replace(
        &s.0,
        allow,
        "fx/scripts/tool.sh\texit-dynamic\t1\tchild code passed on · evs-rust-261122:h30",
        "fx/scripts/tool.sh\texit-dynamic\t2\tone more child code",
    );
    let out = check(&s.0);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    assert!(
        text(&out.stdout).starts_with("ALLOW-GREW-WITHOUT-REF "),
        "{}",
        text(&out.stdout)
    );
    replace(
        &s.0,
        allow,
        "one more child code",
        "one more child code · evs-rust-261122:h99",
    );
    let out = check(&s.0);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stdout));
    git(&s.0, &["commit", "-q", "-m", "grown with a ref"]);
    let out = check(&s.0);
    assert_eq!(
        out.status.code(),
        Some(0),
        "the committed row is the new baseline: {}",
        text(&out.stdout)
    );
}

#[test]
fn clash_pending_count_is_capped_at_head_and_replacements_need_a_ref() {
    let s = planted("clash");
    let table = ".claude/rules/codes.tsv";
    let body = std::fs::read_to_string(s.0.join(table)).unwrap();
    write(
        &s.0,
        table,
        &format!("{body}exec\texit\ttool.sh\t8\tnew clash\tclash-pending\tc99-fixture\t-\t-\n"),
    );
    let out = check(&s.0);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    assert!(
        text(&out.stdout).contains("TABLE-CLASH-GREW "),
        "{}",
        text(&out.stdout)
    );
    replace(
        &s.0,
        table,
        "shell exit 5 waiting for its cell\tclash-pending",
        "shell exit 5 resolved\tfixed",
    );
    let out = check(&s.0);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    assert!(
        text(&out.stdout).starts_with("TABLE-CLASH-NEW-WITHOUT-REF "),
        "{}",
        text(&out.stdout)
    );
    replace(
        &s.0,
        table,
        "c99-fixture\t-\t-\n",
        "c99-fixture\t-\tevs-rust-261122:h99\n",
    );
    assert_eq!(check(&s.0).status.code(), Some(0));
}

#[test]
fn input_errors_exit_2() {
    for args in [
        &[][..],
        &["bogus"][..],
        &["check", "--repo"][..],
        &["--self-test", "x"][..],
    ] {
        let out = Command::new(bin()).args(args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
    let s = planted("input");
    write(
        &s.0,
        ".claude/rust/py-boundary-guard/code_table_allowlist.tsv",
        "fx/a.sh\texit-dynamic\tmany\twhy\n",
    );
    let out = check(&s.0);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("count must be a positive integer"),
        "{}",
        text(&out.stderr)
    );
    let s = planted("header");
    write(&s.0, ".claude/rules/codes.tsv", "scope\tkind\n");
    assert_eq!(check(&s.0).status.code(), Some(2));
}

#[test]
fn the_launcher_reports_a_missing_or_unrunnable_executable() {
    let s = scratch("launcher");
    let bash = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join("bash"))
        .find(|p| p.is_file())
        .expect("bash on PATH");
    let run = |bin: &Path| {
        Command::new(&bash)
            .arg(root().join(LAUNCHER))
            .arg("--self-test")
            .env("CODE_TABLE_SCAN_BIN", bin)
            .env("PATH", &s.0)
            .output()
            .unwrap()
    };
    assert_eq!(run(&s.0.join("absent")).status.code(), Some(127));
    write(&s.0, "not-elf", "#!/bin/sh\n");
    assert_eq!(
        run(&s.0.join("not-elf")).status.code(),
        Some(126),
        "a regular file that is not executable"
    );
    let script = s.0.join("not-elf");
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&script, perms).unwrap();
    assert_eq!(
        run(&script).status.code(),
        Some(126),
        "an executable that is not an ELF"
    );
    let out = run(Path::new(bin()));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
}
