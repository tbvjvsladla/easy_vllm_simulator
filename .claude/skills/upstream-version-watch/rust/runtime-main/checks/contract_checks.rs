//! Contract checks of the main-only upstream-runtime programs (plan 26111805 「보존 계약」, cell c21b; split from the
//! sub-delivered crate's checks by plan_26120905 X3). What their consumers read (runtime-support/contract/consumers.tsv
//! rows of these bins) —
//! - the launchers `layer_ledger.sh`·`push_branches.sh`·`selftest_branch_sync.sh`·`native_multinode_serve.sh` honour
//!   `EASY_VLLM_UPSTREAM_RUNTIME_MAIN_ROOT` and refuse an absent executable; the documents and consumers name subcommands
//!   and long options; policy-distribution's `--help` loop and self-tests need exit 0;
//! - closing_sequence.sh·sync_branches.sh: `layer_ledger` subcommands, JSON on stdout, plain lines, exit codes
//!   (`validate` 0 `valid` / 5 `rejected`, `divergence` 0 `clean` / 5 `diverged`), and `append`·`merge` keep the ledger's
//!   unknown keys and keep a `null` key apart from an absent one;
//! - `selftest_branch_sync`: the source lines it reads in the tree (terraforming `render_sub_env.rs`, hint `catalog.rs`);
//! - closing_sequence.sh: `push_branches --repo --remote --branch…` exit 0 / non-zero;
//! - closing_sequence.sh ⑥: the note after a non-zero sync_to_sub by its exit code (sync_to_sub's `PUSH_TRANSPORT_EXIT`, the
//!   `exit 7` of `assert_sub_origin_zero`), run byte for byte from the script — its class words are checked, because the
//!   defect it fixes was a note that named a normal block a failure (review r1-c82-B1);
//! - sync_to_sub.sh: the main's ELFs it delivers to the sub (`SUB_ELF_REL`, `SUB_ELF_NAMES`) and runs there — `sub_runner`
//!   `prune-empty-dirs`·`validate-names`·`retirement-scan` (argv, stdin, stdout lines, exit codes; policy-distribution's
//!   source tokens), `regen_build_patches_src modules-kind|modules-files` and `unbundle|verify --root`; the main's
//!   `native_multinode_serve`: `native_remote -` (base64 JSON request on stdin, the eleven operations, result keys,
//!   refusals).
//!
//! The delivered programs these consumers drive are the sibling crate's node-built ELFs (`rust/runtime/target/release`,
//! built first by `build_rust_packages.sh`). The bins run for real in scratch directories and throwaway local git
//! repositories (a "remote" is a bare repository on disk). Values (L2) and exit codes, option names, line shapes and
//! codes (L1) are fixed; message texts are not (L3).
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use json::Json;

/// `.claude/skills/upstream-version-watch` (this crate is its `rust/runtime-main/`).
fn skill() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap()
}

/// The repository root (`.claude/skills/upstream-version-watch` → three levels up).
fn root() -> PathBuf {
    skill().join("../../..").canonicalize().unwrap()
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(tag: &str) -> Scratch {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let p = std::env::temp_dir().join(format!(
        "upstream-contract-{tag}-{}-{n}",
        std::process::id()
    ));
    std::fs::create_dir_all(&p).unwrap();
    Scratch(std::fs::canonicalize(&p).unwrap())
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.email=contract@example.invalid",
            "-c",
            "user.name=contract",
            "-c",
            "commit.gpgSign=false",
        ])
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
    text(&out.stdout)
}

/// The launchers (repository-relative) and the bin each one starts (`target/release/<bin>` of the runtime root).
const LAUNCHERS: [(&str, &str); 5] = [
    // its ELF is the sibling crate's (put on a sub by the main); the launcher is the main's (plan_26120905 X3)
    (
        ".claude/skills/upstream-version-watch/scripts/native_wheelhouse.sh",
        "native_wheelhouse",
    ),
    (
        ".claude/skills/upstream-version-watch/scripts/layer_ledger.sh",
        "layer_ledger",
    ),
    (
        ".claude/skills/upstream-version-watch/scripts/native_multinode_serve.sh",
        "native_multinode_serve",
    ),
    (
        ".claude/skills/upstream-version-watch/scripts/push_branches.sh",
        "push_branches",
    ),
    (
        ".claude/skills/upstream-version-watch/scripts/selftest_branch_sync.sh",
        "selftest_branch_sync",
    ),
];

/// This build's executable of a launcher's bin.
fn exe(bin: &str) -> PathBuf {
    match bin {
        "layer_ledger" => PathBuf::from(env!("CARGO_BIN_EXE_layer_ledger")),
        "native_multinode_serve" => PathBuf::from(env!("CARGO_BIN_EXE_native_multinode_serve")),
        "push_branches" => PathBuf::from(env!("CARGO_BIN_EXE_push_branches")),
        "selftest_branch_sync" => PathBuf::from(env!("CARGO_BIN_EXE_selftest_branch_sync")),
        other => sub_built(other),
    }
}

/// The sibling crate's node-built ELF (`rust/runtime/target/release/<bin>`): these checks run the sub-delivered programs
/// the main-only consumers call (`inline_json`, the ELFs sync_to_sub.sh delivers). They are built by
/// `build_rust_packages.sh` before this crate; an absent one is a failed check, never a skipped one.
fn sub_built(bin: &str) -> PathBuf {
    let p = skill().join("rust/runtime/target/release").join(bin);
    assert!(p.is_file(), "{} is not built: build the sibling crate rust/runtime first", p.display());
    p
}

/// The sub-delivered bins the checks below call besides their own launchers.
const SUB_BINS: [&str; 4] = ["inline_json", "regen_build_patches_src", "sub_runner", "native_remote"];

/// A runtime root (both `EASY_VLLM_UPSTREAM_RUNTIME_ROOT` and `EASY_VLLM_UPSTREAM_RUNTIME_MAIN_ROOT`) whose
/// `target/release/<bin>` are this build's executables and the sibling crate's `SUB_BINS`.
fn runtime_root(s: &Scratch) -> PathBuf {
    let rt = s.0.join("runtime");
    let rel = rt.join("target/release");
    std::fs::create_dir_all(&rel).unwrap();
    for (_, bin) in LAUNCHERS {
        std::os::unix::fs::symlink(exe(bin), rel.join(bin)).unwrap();
    }
    for bin in SUB_BINS {
        std::os::unix::fs::symlink(sub_built(bin), rel.join(bin)).unwrap();
    }
    rt
}

/// `bash <launcher> <args>` with the runtime root override and the given stdin.
fn launch_in(rt: &Path, cwd: &Path, launcher: &str, args: &[&str], stdin: Option<&str>) -> Output {
    use std::io::Write;
    let mut c = Command::new("bash");
    c.arg(root().join(launcher))
        .args(args)
        .env("EASY_VLLM_UPSTREAM_RUNTIME_ROOT", rt)
        .env("EASY_VLLM_UPSTREAM_RUNTIME_MAIN_ROOT", rt)
        .current_dir(cwd);
    c.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    if let Some(input) = stdin {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    child.wait_with_output().unwrap()
}

fn launch(rt: &Path, cwd: &Path, launcher: &str, args: &[&str]) -> Output {
    launch_in(rt, cwd, launcher, args, None)
}

fn scripts(name: &str) -> String {
    format!(".claude/skills/upstream-version-watch/scripts/{name}")
}

/// An empty `EASY_VLLM_UPSTREAM_RUNTIME_ROOT` is exit 2 and a missing executable is exit 127.
/// Both leave stdout empty. A root holding the build starts the binary.
#[test]
fn launchers_and_the_runtime_root_override() {
    let s = scratch("launch");
    let rt = runtime_root(&s);
    let empty_root = s.0.join("empty-root");
    std::fs::create_dir_all(&empty_root).unwrap();
    for (launcher, _) in LAUNCHERS {
        assert!(root().join(launcher).is_file(), "{launcher}");
        for (bad, expected) in [(Path::new(""), 2), (empty_root.as_path(), 127)] {
            let out = launch(bad, &s.0, launcher, &["--help"]);
            assert_eq!(
                out.status.code(),
                Some(expected),
                "{launcher} with runtime root {bad:?}"
            );
            assert_eq!(text(&out.stdout), "", "{launcher}");
        }
        if launcher.ends_with("/selftest_branch_sync.sh") {
            continue; // no help: a self-test driver
        }
        let out = launch(&rt, &s.0, launcher, &["--help"]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{launcher} --help: {}",
            text(&out.stderr)
        );
    }
}

/// The subcommands and long options the consumers and the documents name are part of the parser: `--help` (of the
/// launcher, or of the subcommand) is exit 0 and lists them.
#[test]
fn documented_subcommands_and_long_options() {
    let s = scratch("argv");
    let rt = runtime_root(&s);
    let table: [(&str, &[&str], &[&str]); 6] = [
        ("native_wheelhouse.sh", &[], &["build", "verify", "--self-test"]),
        (
            "layer_ledger.sh",
            &[],
            &[
                "sync-point",
                "divergence",
                "validate",
                "append",
                "merge",
                "emit-skeleton",
                "entry-id",
                "evidence-rels",
                "utc-to-kst",
                "--repo",
                "--branch",
                "--counterpart",
                "--ledger-ref",
                "--entry-file",
                "--from-ref",
                "--cwd",
                "--manifest",
                "--self-test",
            ],
        ),
        (
            "native_multinode_serve.sh",
            &[],
            &["up", "down", "client", "--self-test"],
        ),
        (
            "native_multinode_serve.sh",
            &["up"],
            &["--cell", "--run-id", "--apply", "--source-cell"],
        ),
        (
            "native_multinode_serve.sh",
            &["down"],
            &["--cell", "--run-id", "--apply"],
        ),
        (
            "push_branches.sh",
            &[],
            &["--repo", "--remote", "--branch", "--dry-run", "--self-test"],
        ),
    ];
    for (launcher, sub, options) in table {
        let mut args: Vec<&str> = sub.to_vec();
        args.push("--help");
        let out = launch(&rt, &s.0, &scripts(launcher), &args);
        let help = format!("{}{}", text(&out.stdout), text(&out.stderr));
        assert_eq!(out.status.code(), Some(0), "{launcher} {sub:?}: {help}");
        for o in options {
            assert!(
                help.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                    .any(|w| w == *o),
                "{launcher} {sub:?} lacks {o}:\n{help}"
            );
        }
    }
    for launcher in ["layer_ledger.sh", "push_branches.sh", "native_multinode_serve.sh"] {
        let out = launch(&rt, &s.0, &scripts(launcher), &["--bogus-option"]);
        assert_eq!(
            (out.status.code(), text(&out.stdout).as_str()),
            (Some(2), ""),
            "{launcher} --bogus-option"
        );
    }
}

/// The check lines of a self-test's merged output: (`[PASS] …` or `PASS …` lines, `[FAIL] …` or `FAIL …` lines).
fn check_lines(out: &str) -> (usize, usize) {
    let starts = |l: &str, word: &str| {
        l.starts_with(&format!("[{word}]")) || l.starts_with(&format!("{word} "))
    };
    let lines: Vec<&str> = out.lines().map(str::trim_start).collect();
    (
        lines.iter().filter(|l| starts(l, "PASS")).count(),
        lines.iter().filter(|l| starts(l, "FAIL")).count(),
    )
}

/// policy-distribution runs these self-tests through the launchers and needs exit 0; smoke_clone.sh also greps the
/// merged output of `render_dockerfile.sh --self-test` for `self-test OK|render` (case-insensitive). A self-test that
/// prints one line per check keeps at least the checks it has at base (the second column; 0 = it prints no check lines)
/// and prints no failed check — a shrunken self-test still exits 0, so its exit code alone would not show it.
#[test]
fn consumer_self_tests_pass() {
    let s = scratch("selftest");
    let rt = runtime_root(&s);
    for (launcher, min_checks) in [
        (scripts("layer_ledger.sh"), 0),
        (scripts("push_branches.sh"), 0),
    ] {
        let out = launch(&rt, &s.0, &launcher, &["--self-test"]);
        let merged = format!("{}{}", text(&out.stdout), text(&out.stderr));
        assert_eq!(
            out.status.code(),
            Some(0),
            "{launcher} --self-test:\n{merged}"
        );
        let (passed, failed) = check_lines(&merged);
        assert!(passed >= min_checks && failed == 0, "{launcher} --self-test: {passed} passed (base {min_checks}), {failed} failed:\n{merged}");
        if launcher.ends_with("render_dockerfile.sh") {
            let low = merged.to_lowercase();
            assert!(
                low.contains("self-test ok") || low.contains("render"),
                "{merged}"
            );
        }
    }
}

/// A repository with the two branch lines, the ledger and the files the layer judge reads.
fn ledger_repo(s: &Scratch) -> PathBuf {
    let repo = s.0.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "single-node"]);
    write(&repo.join("a.txt"), "a\n");
    write(
        &repo.join(".claude/policies/branch_layer_ledger.json"),
        "{\"schema_version\": 1, \"entries\": []}\n",
    );
    let sync = repo.join(".claude/skills/upstream-version-watch/scripts/sync_branches.sh");
    std::fs::create_dir_all(sync.parent().unwrap()).unwrap();
    std::fs::copy(skill().join("scripts/sync_branches.sh"), &sync).unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "base"]);
    git(&repo, &["branch", "multi-node"]);
    repo
}

/// A closing-sequence entry an author has filled in: every required field, one classification row.
const FILLED_ENTRY: &str = r#"{"entry_id": "sync-202611180300", "utc": "2026-11-18T03:00:00Z", "departure": "single-node", "departure_commit": "0123456789abcdef0123456789abcdef01234567", "approved_by": "reviewer", "approved_utc": "2026-11-18T03:10:00Z", "_reach": "multi-node vs HEAD", "classification": [{"file": "a.txt", "verdict": "common_promote", "reason": "shared text", "provenance": "agent-judged"}]}"#;

/// `layer_ledger` (closing_sequence.sh, sync_branches.sh):
/// - `sync-point` and `divergence` print one JSON object on stdout; messages stay on stderr. sync_branches.sh:521-548 runs
///   `divergence --repo --branch --counterpart --ledger-ref`, reads it through `inline_json divergence-summary` (status,
///   basis, base, sync_point.status, absorbed) and goes on only on `clean`: a branch whose counterpart is the same commit
///   is exit 0 and `clean`.
/// - closing_sequence.sh:137 runs the launcher itself (no `bash`) as `validate --entry-file F` and stops on non-zero: the
///   skeleton `emit-skeleton` prints, its `<FILL…>` placeholders left, is exit 5 with `status` `rejected` and the problems;
///   an entry with every field filled is exit 0 with `valid`. `entry-id` and `utc-to-kst` print one plain line.
#[test]
fn layer_ledger_closing_sequence_subcommands() {
    use std::os::unix::fs::PermissionsExt;
    let s = scratch("ledger");
    let rt = runtime_root(&s);
    let repo = ledger_repo(&s);
    let r = repo.to_str().unwrap();
    let ll = |args: &[&str]| launch(&rt, &repo, &scripts("layer_ledger.sh"), args);
    let out = ll(&[
        "sync-point",
        "--repo",
        r,
        "--branch",
        "single-node",
        "--counterpart",
        "multi-node",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_eq!(
        Json::parse(&text(&out.stdout)).unwrap().at("status").kind(),
        "string"
    );
    let out = ll(&[
        "divergence",
        "--repo",
        r,
        "--branch",
        "single-node",
        "--counterpart",
        "multi-node",
        "--ledger-ref",
        "multi-node",
    ]);
    let doc = Json::parse(&text(&out.stdout))
        .unwrap_or_else(|e| panic!("{e}: {}{}", text(&out.stdout), text(&out.stderr)));
    assert_eq!(out.status.code(), Some(0), "{doc:?} {}", text(&out.stderr));
    assert_eq!(doc.at("status").str(), Some("clean"), "{doc:?}");
    assert_eq!(doc.at("basis").kind(), "string");
    assert!(
        matches!(doc.at("base").kind(), "string" | "null"),
        "{doc:?}"
    );
    assert_eq!(doc.at("sync_point").at("status").kind(), "string");
    if let Some(a) = doc.get("absorbed") {
        assert!(matches!(a, Json::Arr(_) | Json::Obj(_)), "{a:?}");
    }
    let line = launch_in(
        &rt,
        &repo,
        &scripts("inline_json.sh"),
        &["divergence-summary"],
        Some(&text(&out.stdout)),
    );
    let summary = text(&line.stdout);
    let fields: Vec<&str> = summary.trim_end_matches('\n').split('\t').collect();
    assert_eq!(fields.len(), 5, "{summary:?}");
    assert_eq!(fields[0], "clean");
    assert_eq!(Some(fields[1]), doc.at("basis").str());
    assert_eq!(Some(fields[3]), doc.at("sync_point").at("status").str());
    // emit-skeleton: the entry fields closing_sequence.sh's author fills, placeholders `<FILL…>` in them
    let out = ll(&[
        "emit-skeleton",
        "--repo",
        r,
        "--branch",
        "single-node",
        "--counterpart",
        "multi-node",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    let skeleton = text(&out.stdout);
    let doc = Json::parse(&skeleton).unwrap();
    for key in [
        "entry_id",
        "utc",
        "departure",
        "departure_commit",
        "approved_by",
        "approved_utc",
    ] {
        assert_eq!(doc.at(key).kind(), "string", "{key}");
    }
    assert_eq!(doc.at("departure").str(), Some("single-node"));
    assert!(doc.at("utc").str().unwrap().starts_with("<FILL"), "{doc:?}");
    doc.at("classification").arr().unwrap();
    // validate, run as closing_sequence.sh runs it: the launcher is executable
    let launcher = root().join(scripts("layer_ledger.sh"));
    assert_ne!(
        std::fs::metadata(&launcher).unwrap().permissions().mode() & 0o111,
        0,
        "closing_sequence.sh executes {launcher:?}"
    );
    let validate = |entry: &Path| {
        let out = Command::new(&launcher)
            .args(["validate", "--entry-file", entry.to_str().unwrap()])
            .env("EASY_VLLM_UPSTREAM_RUNTIME_ROOT", &rt)
            .current_dir(&repo)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let doc = Json::parse(&text(&out.stdout))
            .unwrap_or_else(|e| panic!("{e}: {}{}", text(&out.stdout), text(&out.stderr)));
        (out.status.code(), doc)
    };
    let raw = s.0.join("skeleton.json");
    write(&raw, &skeleton);
    let (rc, doc) = validate(&raw);
    assert_eq!(rc, Some(5), "{doc:?}");
    assert_eq!(doc.at("status").str(), Some("rejected"));
    assert!(!doc.at("problems").strs().is_empty());
    let entry = s.0.join("entry.json");
    write(&entry, FILLED_ENTRY);
    let (rc, doc) = validate(&entry);
    assert_eq!(rc, Some(0), "{doc:?}");
    assert_eq!(doc.at("status").str(), Some("valid"));
    assert!(doc.at("problems").strs().is_empty());
    for sub in ["entry-id", "utc-to-kst"] {
        let out = ll(&[sub, "--entry-file", entry.to_str().unwrap()]);
        let so = text(&out.stdout);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{sub}: {so}{}",
            text(&out.stderr)
        );
        assert_eq!(so.lines().count(), 1, "{sub}: {so:?}");
    }
    assert_eq!(ll(&["no-such-subcommand"]).status.code(), Some(2));
}

/// The ledger's one writer (types.md 4절 「영속 문서」 4, consumers.md 「영속 데이터」): `append --repo R --entry-file F`
/// (closing_sequence.sh:154, exit 0 `appended`) and `merge --repo R --from-ref REF` (closing_sequence.sh:268, exit 0
/// `merged`) rewrite the whole file, and keys outside the schema — at the top, in an entry, in a classification row, like
/// the ledger's `_reach`·`_execution_note`·`_note`·`_approval_source` — stay as they were read.
#[test]
fn layer_ledger_append_and_merge_keep_unknown_keys() {
    let s = scratch("ledger-keys");
    let rt = runtime_root(&s);
    let repo = ledger_repo(&s);
    let r = repo.to_str().unwrap();
    let ledger = repo.join(".claude/policies/branch_layer_ledger.json");
    let prior = r#"{"entry_id": "sync-202611010000", "utc": "2026-11-01T00:00:00Z", "departure": "multi-node", "departure_commit": "1111111111111111111111111111111111111111", "approved_by": "reviewer", "approved_utc": "2026-11-01T00:10:00Z", "_reach": "r", "_execution_note": "by hand", "_note": "n", "classification": [{"file": "b.txt", "verdict": "branch_only", "reason": "local", "provenance": "agent-judged", "_row_note": [1, 2]}]}"#;
    let other = r#"{"entry_id": "sync-202611050000", "utc": "2026-11-05T00:00:00Z", "departure": "multi-node", "departure_commit": "2222222222222222222222222222222222222222", "approved_by": "reviewer", "approved_utc": "2026-11-05T00:10:00Z", "_approval_source": "chat", "classification": [{"file": "c.txt", "verdict": "common_promote", "reason": "shared", "provenance": "agent-judged"}]}"#;
    // the counterpart branch carries one more entry for merge
    git(&repo, &["checkout", "-q", "multi-node"]);
    write(
        &ledger,
        &format!(
            r#"{{"schema_version": 1, "_ledger_note": {{"kept": true}}, "entries": [{prior}, {other}]}}"#
        ),
    );
    git(&repo, &["commit", "-qam", "ledger on multi-node"]);
    git(&repo, &["checkout", "-q", "single-node"]);
    write(
        &ledger,
        &format!(
            r#"{{"schema_version": 1, "_ledger_note": {{"kept": true}}, "entries": [{prior}]}}"#
        ),
    );
    let entry = s.0.join("entry.json");
    write(&entry, FILLED_ENTRY);
    let ll = |args: &[&str]| launch(&rt, &repo, &scripts("layer_ledger.sh"), args);
    let read = || Json::parse(&std::fs::read_to_string(&ledger).unwrap()).unwrap();
    let entry_by_id = |doc: &Json, id: &str| {
        doc.at("entries")
            .arr()
            .unwrap()
            .iter()
            .find(|e| e.at("entry_id").str() == Some(id))
            .cloned()
            .unwrap_or_else(|| panic!("{id}"))
    };
    let out = ll(&[
        "append",
        "--repo",
        r,
        "--entry-file",
        entry.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_eq!(
        Json::parse(&text(&out.stdout)).unwrap().at("status").str(),
        Some("appended")
    );
    let doc = read();
    assert!(
        doc.at("_ledger_note")
            .same(&Json::parse(r#"{"kept": true}"#).unwrap()),
        "{doc:?}"
    );
    assert!(
        entry_by_id(&doc, "sync-202611010000").same(&Json::parse(prior).unwrap()),
        "the earlier entry is unchanged: {doc:?}"
    );
    assert!(
        entry_by_id(&doc, "sync-202611180300").same(&Json::parse(FILLED_ENTRY).unwrap()),
        "the appended entry, `_reach` with it: {doc:?}"
    );
    let out = ll(&["merge", "--repo", r, "--from-ref", "multi-node"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    let res = Json::parse(&text(&out.stdout)).unwrap();
    assert_eq!(res.at("status").str(), Some("merged"));
    assert_eq!(res.at("added"), &Json::Num("1".into()));
    let doc = read();
    assert!(
        doc.at("_ledger_note")
            .same(&Json::parse(r#"{"kept": true}"#).unwrap()),
        "{doc:?}"
    );
    assert_eq!(doc.at("entries").arr().unwrap().len(), 3);
    assert!(
        entry_by_id(&doc, "sync-202611010000").same(&Json::parse(prior).unwrap()),
        "{doc:?}"
    );
    assert!(
        entry_by_id(&doc, "sync-202611050000").same(&Json::parse(other).unwrap()),
        "the merged entry, `_approval_source` with it: {doc:?}"
    );
    assert!(
        entry_by_id(&doc, "sync-202611180300").same(&Json::parse(FILLED_ENTRY).unwrap()),
        "{doc:?}"
    );
}

/// closing_sequence.sh: `push_branches --repo R --remote X --branch A --branch B` pushes the named branches (exit 0) and is
/// non-zero when a branch cannot be pushed; a local bare repository stands for the remote.
#[test]
fn push_branches_to_a_local_remote() {
    let s = scratch("push");
    let rt = runtime_root(&s);
    let repo = ledger_repo(&s);
    let bare = s.0.join("remote.git");
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare"]);
    git(&repo, &["remote", "add", "fx", bare.to_str().unwrap()]);
    let r = repo.to_str().unwrap();
    let out = launch(
        &rt,
        &repo,
        &scripts("push_branches.sh"),
        &[
            "--repo",
            r,
            "--remote",
            "fx",
            "--branch",
            "single-node",
            "--branch",
            "multi-node",
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    let heads = git(
        &bare,
        &["for-each-ref", "--format=%(refname)", "refs/heads"],
    );
    assert_eq!(
        heads.lines().collect::<Vec<_>>(),
        ["refs/heads/multi-node", "refs/heads/single-node"]
    );
    let out = launch(
        &rt,
        &repo,
        &scripts("push_branches.sh"),
        &["--repo", r, "--remote", "fx", "--branch", "no-such-branch"],
    );
    assert_ne!(out.status.code(), Some(0));
}

fn sha256_of(path: &Path) -> String {
    let out = Command::new("sha256sum")
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    text(&out.stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

/// sync_to_sub.sh: `regen_build_patches_src modules-kind --manifest P` (exit 0 = script modules), `modules-files
/// --manifest P` (one file name per line, then `PROVENANCE.json`), `verify --root R` (exit 0 / non-zero on a changed
/// payload) and `bundle --root R --out F` (the last stdout line is the bundle's sha256) on the main; on the sub, the
/// delivered ELF's `unbundle --root --bundle --expect-sha256` and `verify --root`.
#[test]
fn regen_build_patches_src_delivery_subcommands() {
    let s = scratch("regen");
    let rt = runtime_root(&s);
    let rb = |args: &[&str]| launch(&rt, &s.0, &scripts("regen_build_patches_src.sh"), args);
    // script modules
    let modules = s.0.join("modules");
    write(&modules.join("10-first.sh"), "echo one\n");
    write(&modules.join("20-second.sh"), "echo two\n");
    let (a, b) = (
        sha256_of(&modules.join("10-first.sh")),
        sha256_of(&modules.join("20-second.sh")),
    );
    write(
        &modules.join("PROVENANCE.json"),
        &format!(
            r#"{{"source": {{"repo": "example/vllm", "ref": "v0"}}, "source_payload": {{"kind": "script-modules", "modules_sha256": {{"20-second.sh": "{b}", "10-first.sh": "{a}"}}}}}}"#
        ),
    );
    let prov = modules.join("PROVENANCE.json");
    assert_eq!(
        rb(&["modules-kind", "--manifest", prov.to_str().unwrap()])
            .status
            .code(),
        Some(0)
    );
    let out = rb(&["modules-files", "--manifest", prov.to_str().unwrap()]);
    assert_eq!(
        (out.status.code(), text(&out.stdout).as_str()),
        (Some(0), "10-first.sh\n20-second.sh\nPROVENANCE.json\n")
    );
    let out = rb(&["verify", "--root", modules.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    // a files-map payload
    let fm = s.0.join("filesmap");
    write(&fm.join("files/a/x.py"), "x = 1\n");
    let x = sha256_of(&fm.join("files/a/x.py"));
    write(
        &fm.join("PROVENANCE.json"),
        &format!(
            r#"{{"source": {{"repo": "example/vllm", "ref": "v0"}}, "files": {{"a/x.py": "{x}"}}, "counts": {{"files": 1}}}}"#
        ),
    );
    let fprov = fm.join("PROVENANCE.json");
    assert_ne!(
        rb(&["modules-kind", "--manifest", fprov.to_str().unwrap()])
            .status
            .code(),
        Some(0)
    );
    let out = rb(&["verify", "--root", fm.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let bundle = s.0.join("out/bundle.tar.gz");
    let out = rb(&[
        "bundle",
        "--root",
        fm.to_str().unwrap(),
        "--out",
        bundle.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let last = text(&out.stdout)
        .lines()
        .last()
        .unwrap_or_default()
        .to_string();
    assert_eq!(
        last,
        sha256_of(&bundle),
        "the last stdout line is the bundle's sha256"
    );
    // the sub side (sync_to_sub.sh:1475-1494, the delivered ELF in the sub work tree, paths relative to it): `unbundle
    // --root R --bundle B --expect-sha256 S` lays the payload out and verifies it, `verify --root R` checks it again; a
    // bundle that is not the expected sha256 is refused and the payload stays
    let (work, rel) = sub_work_tree(&s);
    let port = "output/single/source_port";
    write(
        &work.join(port).join("PROVENANCE.json"),
        &std::fs::read_to_string(&fprov).unwrap(),
    );
    let remote_bundle = work.join(port).join("bundle.tar.gz");
    std::fs::copy(&bundle, &remote_bundle).unwrap();
    let rb_sub = |args: &[&str]| sub_call(&work, &rel, "regen_build_patches_src", args, None);
    let out = rb_sub(&[
        "unbundle",
        "--root",
        port,
        "--bundle",
        remote_bundle.to_str().unwrap(),
        "--expect-sha256",
        &last,
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        std::fs::read_to_string(work.join(port).join("files/a/x.py")).unwrap(),
        "x = 1\n"
    );
    assert_eq!(rb_sub(&["verify", "--root", port]).status.code(), Some(0));
    let wrong = "0".repeat(64);
    assert_ne!(
        rb_sub(&[
            "unbundle",
            "--root",
            port,
            "--bundle",
            remote_bundle.to_str().unwrap(),
            "--expect-sha256",
            &wrong
        ])
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        std::fs::read_to_string(work.join(port).join("files/a/x.py")).unwrap(),
        "x = 1\n"
    );
    write(&fm.join("files/a/x.py"), "x = 2\n");
    assert_ne!(
        rb(&["verify", "--root", fm.to_str().unwrap()])
            .status
            .code(),
        Some(0)
    );
    assert_ne!(
        rb(&[
            "bundle",
            "--root",
            fm.to_str().unwrap(),
            "--out",
            bundle.to_str().unwrap()
        ])
        .status
        .code(),
        Some(0)
    );
}

/// The value of `NAME="…"` and the words of `NAME=(…)` (comment after `#` dropped) on their sync_to_sub.sh lines.
fn sync_to_sub_assignment(name: &str) -> String {
    let body = std::fs::read_to_string(skill().join("scripts/sync_to_sub.sh")).unwrap();
    let line = body
        .lines()
        .find(|l| l.starts_with(&format!("{name}=")))
        .unwrap_or_else(|| panic!("sync_to_sub.sh lacks {name}="));
    let value = &line[name.len() + 1..];
    let value = value.split(" #").next().unwrap().trim_end();
    value
        .trim_matches('"')
        .trim_start_matches('(')
        .trim_end_matches(')')
        .to_string()
}

/// This build's executable of a delivered sub-node ELF.
fn sub_elf(bin: &str) -> PathBuf {
    assert!(SUB_BINS.contains(&bin), "no delivered bin {bin}");
    sub_built(bin)
}

/// A sub work tree as sync_to_sub.sh leaves it: the main's ELFs `SUB_ELF_NAMES` under `SUB_ELF_REL` (the consumer's
/// own values, fixed here: the main's `native_multinode_serve` runs `<work_dir>/SUB_REMOTE_REL`).
fn sub_work_tree(s: &Scratch) -> (PathBuf, String) {
    let rel = sync_to_sub_assignment("SUB_ELF_REL");
    assert_eq!(
        rel,
        ".claude/skills/upstream-version-watch/rust/runtime/target/release"
    );
    let names = sync_to_sub_assignment("SUB_ELF_NAMES");
    assert_eq!(
        names.split_whitespace().collect::<Vec<_>>(),
        [
            "sub_runner",
            "regen_build_patches_src",
            "inline_json",
            "native_remote"
        ]
    );
    assert_eq!(
        upstream_runtime_main::native_multinode::SUB_REMOTE_REL,
        format!("{rel}/native_remote")
    );
    let work = s.0.join("sub-work");
    let dir = work.join(&rel);
    std::fs::create_dir_all(&dir).unwrap();
    for name in names.split_whitespace() {
        std::os::unix::fs::symlink(sub_elf(name), dir.join(name)).unwrap();
    }
    (work, rel)
}

/// The sub-side call of sync_to_sub.sh (`sub_runner_run`, `sub_run`): `cd '<SUB_WORK_DIR>' && '<SUB_ELF_REL>/<bin>' <args>`
/// in a shell, stdin given (`/dev/null` when none), stdout and stderr apart.
fn sub_call(work: &Path, rel: &str, bin: &str, args: &[&str], stdin: Option<&str>) -> Output {
    use std::io::Write;
    let mut c = Command::new("bash");
    c.arg("-c")
        .arg(format!("cd '{}' && '{rel}/{bin}' \"$@\"", work.display()))
        .arg("sub-call")
        .args(args);
    c.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    if let Some(input) = stdin {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    child.wait_with_output().unwrap()
}

/// The non-empty lines of an output, sorted (the walks print in directory order).
fn line_set(out: &str) -> Vec<String> {
    let mut v: Vec<String> = out
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    v.sort();
    v
}

/// sync_to_sub.sh runs the delivered `sub_runner` on the sub (:886-891, :1090, :1111, :2001):
/// - `prune-empty-dirs ROOT SKIP POST` (SKIP·POST `:`-joined names): removes every empty directory below ROOT, deepest
///   first, except under a SKIP top entry and below a POST top directory; stdout one removed path (relative to ROOT) per
///   line, nothing when none; exit 0, 9 when a removal fails; a ROOT that is not a directory is exit 0 with nothing.
/// - `validate-names ROOT SKIP POST`: stdout one path per line whose name holds a byte ≤ 0x20 or 0x7f (outside the SKIP
///   top entries, not below the subdirectories of a POST top directory); nothing when every name is clean; exit 0.
/// - `retirement-scan STALE`, stdin the active surface (paths relative to the work tree, one per line): stdout first line
///   the number of regular files it classified, then one `<path>:<line number>:<line>` per reference to STALE that is not
///   the owner path `.claude/skills/upstream-version-watch/<STALE>` (Rust `checks/` fixtures are
///   counted, not read); an empty list or a symbolic link in it is exit 1.
/// - a wrong argument count is exit 2. policy-distribution `checks.rs:735-739` matches three tokens of the source.
#[test]
fn sub_runner_delivered_subcommands() {
    use std::os::unix::fs::PermissionsExt;
    let s = scratch("subrunner");
    let (work, rel) = sub_work_tree(&s);
    let sr = |args: &[&str], stdin: Option<&str>| sub_call(&work, &rel, "sub_runner", args, stdin);
    let root = work.join("output/single");
    let r = root.to_str().unwrap();
    let (skip, post) = ("manifest.yaml:cache", "build_patches:build_patches_src");
    for d in [
        "a/b/c",
        "a/keep",
        "empty_top",
        "cache/tmp",
        "build_patches/sub",
        "build_patches_src/x/y",
    ] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    write(&root.join("a/keep/file.txt"), "x\n");
    let out = sr(&["prune-empty-dirs", r, skip, post], None);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(line_set(&text(&out.stdout)), ["a/b", "a/b/c", "empty_top"]);
    for (d, kept) in [
        ("a/b", false),
        ("empty_top", false),
        ("a/keep", true),
        ("cache/tmp", true),
        ("build_patches/sub", true),
        ("build_patches_src/x/y", true),
    ] {
        assert_eq!(root.join(d).is_dir(), kept, "{d}");
    }
    let out = sr(&["prune-empty-dirs", r, skip, post], None);
    assert_eq!(
        (out.status.code(), line_set(&text(&out.stdout))),
        (Some(0), Vec::<String>::new())
    );
    let out = sr(
        &[
            "prune-empty-dirs",
            work.join("output/absent").to_str().unwrap(),
            skip,
            post,
        ],
        None,
    );
    assert_eq!(
        (out.status.code(), text(&out.stdout).as_str()),
        (Some(0), "")
    );
    assert_eq!(
        sr(&["prune-empty-dirs", r, skip], None).status.code(),
        Some(2)
    );
    // a removal the file system refuses (a read-only parent; the check runs where this process cannot write it either)
    let locked = root.join("locked");
    std::fs::create_dir_all(locked.join("inner")).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let refused = std::fs::create_dir(locked.join("probe")).is_err();
    let out = refused.then(|| sr(&["prune-empty-dirs", r, skip, post], None));
    // writable again before any assertion: a failing one leaves nothing the scratch cleanup cannot remove
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _ = std::fs::remove_dir(locked.join("probe"));
    if let Some(out) = out {
        assert_eq!(out.status.code(), Some(9), "{}", text(&out.stderr));
    }

    // validate-names
    write(&root.join("ok.txt"), "x\n");
    write(&root.join("bad name.txt"), "x\n");
    write(&root.join("tab\there/inner name"), "x\n");
    write(&root.join("cache/skipped name"), "x\n");
    write(&root.join("build_patches/top level.sh"), "x\n");
    write(&root.join("build_patches/sub/below post"), "x\n");
    std::fs::create_dir_all(root.join("build_patches/dir name")).unwrap();
    let out = sr(&["validate-names", r, skip, post], None);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        line_set(&text(&out.stdout)),
        [
            "bad name.txt",
            "build_patches/top level.sh",
            "tab\there",
            "tab\there/inner name"
        ]
    );
    let clean = work.join("output/multi");
    write(&clean.join("a/b.txt"), "x\n");
    let out = sr(
        &["validate-names", clean.to_str().unwrap(), skip, post],
        None,
    );
    assert_eq!(
        (out.status.code(), line_set(&text(&out.stdout))),
        (Some(0), Vec::<String>::new())
    );
    let out = sr(
        &[
            "validate-names",
            work.join("output/absent").to_str().unwrap(),
            skip,
            post,
        ],
        None,
    );
    assert_eq!(
        (out.status.code(), text(&out.stdout).as_str()),
        (Some(0), "")
    );
    assert_eq!(sr(&["validate-names", r], None).status.code(), Some(2));

    // retirement-scan
    let stale = "scripts/old_tool.sh";
    write(
        &work.join("docs/a.md"),
        "intro\nsee scripts/old_tool.sh here\n",
    );
    write(
        &work.join("docs/crlf.md"),
        "x\r\nrun scripts/old_tool.sh\r\n",
    );
    write(&work.join("docs/owner.md"), "canonical .claude/skills/upstream-version-watch/scripts/old_tool.sh\nalso ./.claude/skills/upstream-version-watch/scripts/old_tool.sh\n");
    write(
        &work.join("docs/other.md"),
        "scripts/old_tool.sh.bak xscripts/old_tool.sh\n",
    );
    write(
        &work.join(".claude/rust/policy-gate/checks/t.rs"),
        "// scripts/old_tool.sh\n",
    );
    std::fs::create_dir_all(work.join("docs/dir")).unwrap();
    let list = "docs/a.md\ndocs/crlf.md\ndocs/owner.md\ndocs/other.md\n.claude/rust/policy-gate/checks/t.rs\ndocs/absent.md\ndocs/dir\n";
    let out = sr(&["retirement-scan", stale], Some(list));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let so = text(&out.stdout);
    let mut lines = so.lines();
    assert_eq!(lines.next(), Some("5"), "{so:?}");
    let mut hits: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
    hits.sort();
    assert_eq!(
        hits,
        [
            "docs/a.md:2:see scripts/old_tool.sh here",
            "docs/crlf.md:2:run scripts/old_tool.sh"
        ]
    );
    let out = sr(
        &["retirement-scan", stale],
        Some("docs/owner.md\ndocs/other.md\n"),
    );
    assert_eq!(
        (out.status.code(), line_set(&text(&out.stdout))),
        (Some(0), vec!["2".to_string()])
    );
    let out = sr(&["retirement-scan", stale], Some("\n"));
    assert_eq!(
        out.status.code(),
        Some(1),
        "an empty surface list is a derivation failure"
    );
    std::os::unix::fs::symlink(work.join("docs/a.md"), work.join("docs/link.md")).unwrap();
    let out = sr(
        &["retirement-scan", stale],
        Some("docs/a.md\ndocs/link.md\n"),
    );
    assert_eq!(out.status.code(), Some(1), "a symbolic link in the surface");
    // the renderer that declares the retired paths (`RETIREMENT_DECLARING_OWNERS`, a closed list of exact paths,
    // sub_runner.rs:113-125): counted, not read — and both are files of this tree, since a renamed owner loses its
    // exemption and sync_to_sub.sh stops on the hit (consumers.md 「소스 본문·경로 결합」, "W만")
    let owners = [
        ".claude/skills/terraforming_node/rust-main/src/render_sub_env.rs",
        ".claude/skills/terraforming_node/rust-main/src/render_sub_env/selftest.rs",
    ];
    for owner in owners {
        assert!(crate::root().join(owner).is_file(), "{owner}");
        write(&work.join(owner), "excludes scripts/old_tool.sh\n");
    }
    let out = sr(
        &["retirement-scan", stale],
        Some(&format!("{}\n{}\ndocs/a.md\n", owners[0], owners[1])),
    );
    let so = text(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        so.lines().collect::<Vec<_>>(),
        ["3", "docs/a.md:2:see scripts/old_tool.sh here"],
        "{so:?}"
    );
    assert_eq!(sr(&["retirement-scan"], Some(list)).status.code(), Some(2));
    assert_eq!(sr(&["no-such-subcommand"], None).status.code(), Some(2));

    let source =
        std::fs::read_to_string(skill().join("rust/runtime/src/bin/sub_runner.rs")).unwrap();
    for token in [
        "let owner = format!(",
        "while lo > 0 && is_chars(cs[lo - 1])",
        "if token != owner",
    ] {
        assert!(
            source.contains(token),
            "policy-distribution matches {token:?} in sub_runner.rs"
        );
    }
}

/// Standard base64 (with padding) of a request, as the main's `Ssh` runner sends it.
fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                A[(n >> (18 - 6 * i)) as usize & 63] as char
            } else {
                '='
            });
        }
    }
    out
}

/// A JSON string literal.
fn js(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The main's `native_multinode_serve` drives its sub through the delivered `native_remote` (native_multinode.rs:739-760,
/// `native_multinode/remote.rs`): `ssh … '<SUB_WORK_DIR>/<SUB_REMOTE_REL> -'` with stdin one base64 line of a JSON object —
/// the call's own keys and `op`·`root`·`run_id` (the root's last name)·`marker`·`created_by`. One request is one
/// operation; exit 0 with the result object on stdout, or a refusal: non-zero with nothing on stdout and the reason on
/// stderr (the main carries its tail). The eleven operations of the main's allowlist all answer here, every one of them
/// on this machine and below a scratch root: `init`·`put`·`text`·`exists`·`remove_owned_tree` on the owned root (the
/// marker file guards every mutating one), `run`·`start`·`stop` on short local programs, `tree` on this process,
/// `gpu`·`ports` on stand-in `nvidia-smi`·`ss` programs on `PATH`. Result keys: `ok`; `rc`·`out`·`err`; the identity
/// `node`·`role`·`pid`·`pgid`·`starttime`·`log_rel`; `node`·`role`·`pid`·`term_status`·`starttime_match`; `text`;
/// `processes` (rows `pid`·`ppid`·`pgid`·`starttime`·`argv`, or the GPU lines); `ports`; `exists`.
#[test]
fn native_remote_stdin_request_protocol() {
    use std::os::unix::fs::PermissionsExt;
    use upstream_runtime_main::native_multinode::{CREATED_BY, MARKER, SUB_REMOTE_REL};
    let s = scratch("remote");
    let (work, _) = sub_work_tree(&s);
    let runs = s.0.join("runs");
    let root = runs.join("run-20261119");
    let rs = root.to_str().unwrap();
    let stand_in = s.0.join("stand-in");
    std::fs::create_dir_all(&stand_in).unwrap();
    for (name, body) in [
        ("nvidia-smi", "#!/bin/sh\nprintf '4242, vllm, 1024\\n'\n"),
        ("ss", "#!/bin/sh\nprintf 'LISTEN 0 4096 127.0.0.1:8000 0.0.0.0:*\\nLISTEN 0 128 [::]:22 [::]:*\\n'\n"),
    ] {
        // the executable file is created by `install`, not by this process: a file this process wrote could still be
        // open for writing in a child another check thread is forking, and executing it would fail with ETXTBSY
        let source = s.0.join(format!("{name}.body"));
        write(&source, body);
        let st = Command::new("install").arg("-m").arg("0755").arg(&source).arg(stand_in.join(name)).stdin(Stdio::null()).status().unwrap();
        assert!(st.success(), "install {name}");
    }
    let call_raw = |stdin: &str, path: Option<&Path>| {
        use std::io::Write;
        let mut c = Command::new(work.join(SUB_REMOTE_REL));
        c.arg("-");
        if let Some(p) = path {
            c.env("PATH", p);
        }
        c.current_dir(&s.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let request = |root: &str, fields: &str| {
        let run_id = Path::new(root).file_name().unwrap().to_str().unwrap();
        let sep = if fields.is_empty() { "" } else { ", " };
        format!(
            r#"{{{fields}{sep}"root": {}, "run_id": {}, "marker": {}, "created_by": {}}}"#,
            js(root),
            js(run_id),
            js(MARKER),
            js(CREATED_BY)
        )
    };
    let send = |root: &str, fields: &str, path: Option<&Path>| {
        call_raw(&base64(request(root, fields).as_bytes()), path)
    };
    let ok = |fields: &str| {
        let out = send(rs, fields, None);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{fields}: {}",
            text(&out.stderr)
        );
        Json::parse(&text(&out.stdout))
            .unwrap_or_else(|e| panic!("{fields}: {e}: {}", text(&out.stdout)))
    };
    let refused = |out: Output, what: &str| {
        assert!(
            matches!(out.status.code(), Some(c) if c != 0),
            "{what}: {:?}",
            out.status
        );
        assert_eq!(text(&out.stdout), "", "{what}");
        assert!(
            !text(&out.stderr).trim().is_empty(),
            "{what}: a reason on stderr"
        );
    };
    let is_ok = |doc: &Json| {
        assert!(
            doc.same(&Json::parse(r#"{"ok": true}"#).unwrap()),
            "{doc:?}"
        )
    };

    assert!(ok(r#""op": "exists""#).same(&Json::parse(r#"{"exists": false}"#).unwrap()));
    is_ok(&ok(r#""op": "init", "ensure_parent": true"#));
    assert!(root.join(MARKER).is_file());
    refused(
        send(rs, r#""op": "init", "ensure_parent": true"#, None),
        "init of an existing root",
    );
    assert!(ok(r#""op": "exists""#).same(&Json::parse(r#"{"exists": true}"#).unwrap()));
    is_ok(&ok(&format!(
        r#""op": "put", "rel": "bin/tool.sh", "data": {}, "mode": 493"#,
        js(&base64(b"hello\n"))
    )));
    assert_eq!(
        std::fs::read_to_string(root.join("bin/tool.sh")).unwrap(),
        "hello\n"
    );
    assert_eq!(
        std::fs::metadata(root.join("bin/tool.sh"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    refused(
        send(
            rs,
            &format!(
                r#""op": "put", "rel": "bin/tool.sh", "data": {}, "mode": 493"#,
                js(&base64(b"x"))
            ),
            None,
        ),
        "put over a file",
    );
    assert!(ok(r#""op": "text", "rel": "bin/tool.sh""#)
        .same(&Json::parse(r#"{"text": "hello\n"}"#).unwrap()));
    refused(
        send(rs, r#""op": "text", "rel": "../outside""#, None),
        "a path escaping the root",
    );
    refused(
        send(rs, r#""op": "text", "rel": "/etc/hostname""#, None),
        "an absolute path",
    );
    let doc = ok(
        r#""op": "run", "argv": ["sh", "-c", "printf out; printf err >&2; exit 3"], "timeout": 30"#,
    );
    assert!(
        doc.same(&Json::parse(r#"{"rc": 3, "out": "out", "err": "err"}"#).unwrap()),
        "{doc:?}"
    );
    let me = std::process::id().to_string();
    let doc = ok(&format!(r#""op": "tree", "pids": [{me}], "pgids": []"#));
    let rows = doc.at("processes").arr().unwrap();
    assert!(
        rows.iter().any(|r| r.at("pid") == &Json::Num(me.clone())),
        "{doc:?}"
    );
    for row in rows {
        assert_eq!(row.keys().len(), 5, "{row:?}");
        for (key, kind) in [
            ("pid", "number"),
            ("ppid", "number"),
            ("pgid", "number"),
            ("starttime", "string"),
            ("argv", "string"),
        ] {
            assert_eq!(row.at(key).kind(), kind, "{key}");
        }
    }
    // start a short-lived local program in its own session, then stop it by its identity
    let identity = ok(
        r#""op": "start", "argv": ["sleep", "30"], "log_rel": "logs/sleep.log", "role": "probe", "node": "sub""#,
    );
    assert_eq!(identity.keys().len(), 6, "{identity:?}");
    for (key, kind) in [
        ("node", "string"),
        ("role", "string"),
        ("pid", "number"),
        ("pgid", "number"),
        ("starttime", "string"),
        ("log_rel", "string"),
    ] {
        assert_eq!(identity.at(key).kind(), kind, "{key}");
    }
    assert_eq!(
        (
            identity.at("node").str(),
            identity.at("role").str(),
            identity.at("log_rel").str()
        ),
        (Some("sub"), Some("probe"), Some("logs/sleep.log"))
    );
    assert!(root.join("logs/sleep.log").is_file());
    let row = |j: &Json| match j {
        Json::Obj(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, v)| format!(
                    "{}: {}",
                    js(k),
                    match v {
                        Json::Str(t) => js(t),
                        Json::Num(n) => n.clone(),
                        other => panic!("{other:?}"),
                    }
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => panic!("{other:?}"),
    };
    let doc = ok(&format!(
        r#""op": "stop", "identity": {}, "wait": 10, "pid_only": false"#,
        row(&identity)
    ));
    assert_eq!(doc.keys().len(), 5, "{doc:?}");
    assert_eq!(doc.at("pid"), identity.at("pid"));
    assert_eq!(doc.at("term_status").str(), Some("term-exited"), "{doc:?}");
    assert_eq!(doc.at("starttime_match"), &Json::Bool(true));
    let doc = ok(
        r#""op": "stop", "identity": {"node": "sub", "role": "gone", "pid": 2147483647, "pgid": 2147483647, "starttime": "1"}, "wait": 1"#,
    );
    assert_eq!(doc.at("term_status").str(), Some("already-gone"), "{doc:?}");
    // gpu and ports read their host tools from PATH: stand-ins here
    let out = send(rs, r#""op": "gpu""#, Some(&stand_in));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(Json::parse(&text(&out.stdout))
        .unwrap()
        .same(&Json::parse(r#"{"processes": ["4242, vllm, 1024"]}"#).unwrap()));
    let out = send(rs, r#""op": "ports""#, Some(&stand_in));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(Json::parse(&text(&out.stdout))
        .unwrap()
        .same(&Json::parse(r#"{"ports": [22, 8000]}"#).unwrap()));
    let empty_path = s.0.join("empty-path");
    std::fs::create_dir_all(&empty_path).unwrap();
    refused(
        send(rs, r#""op": "gpu""#, Some(&empty_path)),
        "gpu without its tool",
    );
    // the owned-root guard: a wrong marker, a root whose name is not the run id
    write(&runs.join("other/").join(MARKER), "{}\n");
    refused(
        send(
            runs.join("other").to_str().unwrap(),
            &format!(
                r#""op": "put", "rel": "x", "data": {}, "mode": 420"#,
                js(&base64(b"x"))
            ),
            None,
        ),
        "a wrong marker",
    );
    let mismatched = request(rs, r#""op": "remove_owned_tree""#)
        .replace("\"run_id\": \"run-20261119\"", "\"run_id\": \"run-other\"");
    refused(
        call_raw(&base64(mismatched.as_bytes()), None),
        "a root that is not the run id",
    );
    assert!(root.is_dir());
    is_ok(&ok(r#""op": "remove_owned_tree""#));
    assert!(!root.exists());
    assert!(ok(r#""op": "exists""#).same(&Json::parse(r#"{"exists": false}"#).unwrap()));
    // requests the runner refuses: an operation outside the allowlist, a request that is not base64 or not JSON, a
    // missing request key
    refused(
        send(rs, r#""op": "rm_rf""#, None),
        "an operation outside the allowlist",
    );
    refused(call_raw("not base64 !!\n", None), "not base64");
    refused(call_raw(&base64(b"not json"), None), "not JSON");
    refused(
        call_raw(
            &base64(br#"{"op": "exists", "run_id": "x", "marker": "m", "created_by": "c"}"#),
            None,
        ),
        "no root",
    );
}

/// sync_branches.sh:526-541 stops with exit 9 only on `diverged` (the one block before the common layer is overwritten): in a
/// ledger repository where the target branch alone carries a common-layer commit (a file under `.claude/rules`, an
/// `ALLOWLIST` entry of the copied sync_branches.sh), `divergence --repo R --branch <target> --counterpart <source>
/// --ledger-ref <source>` is exit 5, `status` `diverged`, `diverged` true and that file in `files`, and `inline_json
/// divergence-summary` prints `diverged` in its first field (the field the consumer's `case` reads). The other direction —
/// the counterpart misses nothing the target would lose — stays `clean`, exit 0.
#[test]
fn layer_ledger_divergence_diverged_on_a_target_only_common_change() {
    let s = scratch("ledger-div");
    let rt = runtime_root(&s);
    let repo = ledger_repo(&s);
    let r = repo.to_str().unwrap();
    write(
        &repo.join(".claude/rules/common.md"),
        "a rule the counterpart never received\n",
    );
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "target-only common-layer change"]);
    let divergence = |branch: &str, counterpart: &str| {
        let out = launch(
            &rt,
            &repo,
            &scripts("layer_ledger.sh"),
            &[
                "divergence",
                "--repo",
                r,
                "--branch",
                branch,
                "--counterpart",
                counterpart,
                "--ledger-ref",
                counterpart,
            ],
        );
        let so = text(&out.stdout);
        let doc = Json::parse(&so).unwrap_or_else(|e| panic!("{e}: {so}{}", text(&out.stderr)));
        let line = launch_in(
            &rt,
            &repo,
            &scripts("inline_json.sh"),
            &["divergence-summary"],
            Some(&so),
        );
        (out.status.code(), doc, text(&line.stdout))
    };
    let (rc, doc, summary) = divergence("single-node", "multi-node");
    assert_eq!(rc, Some(5), "{doc:?}");
    assert_eq!(doc.at("status").str(), Some("diverged"), "{doc:?}");
    assert_eq!(doc.at("diverged"), &Json::Bool(true));
    assert_eq!(doc.at("files").strs(), [".claude/rules/common.md"]);
    assert_eq!(doc.at("basis").kind(), "string");
    assert_eq!(doc.at("sync_point").at("status").kind(), "string");
    let fields: Vec<&str> = summary.trim_end_matches('\n').split('\t').collect();
    assert_eq!(fields.len(), 5, "{summary:?}");
    assert_eq!(fields[0], "diverged", "{summary:?}");
    assert_eq!(Some(fields[1]), doc.at("basis").str());
    assert_eq!(Some(fields[3]), doc.at("sync_point").at("status").str());
    let (rc, doc, summary) = divergence("multi-node", "single-node");
    assert_eq!(rc, Some(0), "{doc:?}");
    assert_eq!(doc.at("status").str(), Some("clean"), "{doc:?}");
    assert!(summary.starts_with("clean\t"), "{summary:?}");
}

/// A ledger entry whose `_note` key holds `null`, and the entry without that key (the same id otherwise).
const NULL_NOTE_ENTRY: &str = r#"{"entry_id": "sync-202611010000", "utc": "2026-11-01T00:00:00Z", "departure": "multi-node", "departure_commit": "1111111111111111111111111111111111111111", "approved_by": "reviewer", "approved_utc": "2026-11-01T00:10:00Z", "_note": null, "classification": [{"file": "b.txt", "verdict": "common_promote", "reason": "shared", "provenance": "agent-judged", "_row_note": null}]}"#;
const NO_NOTE_ENTRY: &str = r#"{"entry_id": "sync-202611010000", "utc": "2026-11-01T00:00:00Z", "departure": "multi-node", "departure_commit": "1111111111111111111111111111111111111111", "approved_by": "reviewer", "approved_utc": "2026-11-01T00:10:00Z", "classification": [{"file": "b.txt", "verdict": "common_promote", "reason": "shared", "provenance": "agent-judged", "_row_note": null}]}"#;

/// types.md 4절 3 (b): a key that holds `null` and a key that is absent are not folded into one. `layer_ledger` compares
/// entries with their key sets (`layer_ledger.rs:106-121` `jeq`), so an entry with `"_note": null` and the same entry
/// without `_note` are two different entries: `append` of the one onto a ledger holding the other is a refusal (exit 5,
/// `rejected`, the file unchanged), `append` of the same bytes again is `already-recorded` (exit 0); and `append`·`merge`
/// write both shapes back as they were read (the `null` stays, the absent key stays absent).
#[test]
fn layer_ledger_keeps_null_apart_from_absent() {
    let s = scratch("ledger-null");
    let rt = runtime_root(&s);
    let repo = ledger_repo(&s);
    let r = repo.to_str().unwrap();
    let ledger = repo.join(".claude/policies/branch_layer_ledger.json");
    let merged_in = r#"{"entry_id": "sync-202611050000", "utc": "2026-11-05T00:00:00Z", "departure": "multi-node", "departure_commit": "2222222222222222222222222222222222222222", "approved_by": "reviewer", "approved_utc": "2026-11-05T00:10:00Z", "_execution_note": null, "classification": []}"#;
    git(&repo, &["checkout", "-q", "multi-node"]);
    write(
        &ledger,
        &format!(r#"{{"schema_version": 1, "entries": [{NO_NOTE_ENTRY}, {merged_in}]}}"#),
    );
    git(&repo, &["commit", "-qam", "ledger on multi-node"]);
    git(&repo, &["checkout", "-q", "single-node"]);
    write(
        &ledger,
        &format!(r#"{{"schema_version": 1, "_top": null, "entries": [{NULL_NOTE_ENTRY}]}}"#),
    );
    let ll = |args: &[&str]| launch(&rt, &repo, &scripts("layer_ledger.sh"), args);
    let append = |entry: &str| {
        let file = s.0.join("append.json");
        write(&file, entry);
        let out = ll(&[
            "append",
            "--repo",
            r,
            "--entry-file",
            file.to_str().unwrap(),
        ]);
        let doc = Json::parse(&text(&out.stdout))
            .unwrap_or_else(|e| panic!("{e}: {}{}", text(&out.stdout), text(&out.stderr)));
        (out.status.code(), doc)
    };
    let entries = || {
        let doc = Json::parse(&std::fs::read_to_string(&ledger).unwrap()).unwrap();
        doc.at("entries").arr().unwrap().to_vec()
    };
    let before = std::fs::read(&ledger).unwrap();
    let (rc, doc) = append(NO_NOTE_ENTRY);
    assert_eq!(rc, Some(5), "the key-less entry is another entry: {doc:?}");
    assert_eq!(doc.at("status").str(), Some("rejected"));
    assert_eq!(
        std::fs::read(&ledger).unwrap(),
        before,
        "a refusal writes nothing"
    );
    let (rc, doc) = append(NULL_NOTE_ENTRY);
    assert_eq!(rc, Some(0), "{doc:?}");
    assert_eq!(doc.at("status").str(), Some("already-recorded"));
    let (rc, doc) = append(FILLED_ENTRY);
    assert_eq!((rc, doc.at("status").str()), (Some(0), Some("appended")));
    let top = || Json::parse(&std::fs::read_to_string(&ledger).unwrap()).unwrap();
    assert_eq!(top().at("_top"), &Json::Null, "a top-level null stays");
    let out = ll(&["merge", "--repo", r, "--from-ref", "multi-node"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_eq!(
        Json::parse(&text(&out.stdout)).unwrap().at("added"),
        &Json::Num("1".into())
    );
    assert_eq!(top().at("_top"), &Json::Null);
    let all = entries();
    assert_eq!(all.len(), 3, "{all:?}");
    let by_id = |id: &str| {
        all.iter()
            .find(|e| e.at("entry_id").str() == Some(id))
            .unwrap_or_else(|| panic!("{id}: {all:?}"))
    };
    assert!(
        by_id("sync-202611010000").same(&Json::parse(NULL_NOTE_ENTRY).unwrap()),
        "`_note: null` stays a key with null: {all:?}"
    );
    assert!(
        by_id("sync-202611050000").same(&Json::parse(merged_in).unwrap()),
        "the merged entry keeps its null: {all:?}"
    );
    assert!(
        by_id("sync-202611180300").same(&Json::parse(FILLED_ENTRY).unwrap()),
        "{all:?}"
    );
}

/// The source lines `selftest_branch_sync` (`branch_sync_selftest.rs`) reads in the repository it checks — a reading only
/// the worker's run makes (consumers.md 「소스 본문·경로 결합」, "W만") — hold in this tree: the files it needs are there
/// (`:1152-1158`), terraforming `render_sub_env.rs` holds its guard-call anchor exactly once (`:490-493`), and
/// hint-publisher `catalog.rs` declares `pub const EXIT_LOCAL_TAG_OBJECT_MISSING … = <n>;` with an integer it can read
/// (`:761-768`). A cell that moves or rewrites one of these lines changes this reader in the same cell.
#[test]
fn selftest_branch_sync_source_anchors_in_the_tree() {
    for rel in [
        ".claude/skills/upstream-version-watch/scripts/sync_to_sub.sh",
        ".claude/skills/upstream-version-watch/scripts/sync_branches.sh",
        ".claude/skills/upstream-version-watch/scripts/layer_ledger.sh",
        ".claude/skills/upstream-version-watch/rust/runtime-main/src/layer_ledger.rs",
        ".claude/skills/upstream-version-watch/scripts/closing_sequence.sh",
        ".claude/policies/runtime/topology_parity.sh",
        ".claude/skills/terraforming_node/scripts/render_sub_env.sh",
        ".claude/policies/runtime/completion_gate.sh",
        ".claude/skills/hint-publisher/scripts/hint.sh",
        ".claude/skills/hint-publisher/rust/src/catalog.rs",
        ".claude/skills/hint-publisher/scripts/render_bench_section.sh",
        "hints/vocab.json",
    ] {
        assert!(
            root().join(rel).is_file(),
            "selftest_branch_sync needs {rel}"
        );
    }
    let render = std::fs::read_to_string(
        root().join(".claude/skills/terraforming_node/rust-main/src/render_sub_env.rs"),
    )
    .unwrap();
    assert_eq!(
        render
            .matches("    let mut mismatch = topology_rules_mismatch(ctx, &topology, None);\n")
            .count(),
        1,
        "the guard-call anchor of render_sub_env.rs"
    );
    let catalog =
        std::fs::read_to_string(root().join(".claude/skills/hint-publisher/rust/src/catalog.rs"))
            .unwrap();
    let exit_missing: Option<i32> = catalog.lines().find_map(|l| {
        l.trim_start()
            .strip_prefix("pub const EXIT_LOCAL_TAG_OBJECT_MISSING")
            .and_then(|r| r.split_once('='))
            .and_then(|(_, v)| v.split(';').next())
            .and_then(|v| v.trim().parse().ok())
    });
    assert!(
        exit_missing.is_some_and(|code| code > 0),
        "{exit_missing:?}"
    );
}

/// The definition `NAME() {` … the first line that is exactly `}` of a deployed script under `scripts/`, byte for byte
/// (the rule of `branch_sync_selftest.rs` `extract_shell`: the head starts a line, no stand-in rewrite).
fn shell_function(script: &str, name: &str) -> String {
    let body = std::fs::read_to_string(skill().join("scripts").join(script)).unwrap();
    let head = format!("{name}() {{\n");
    let start = body
        .match_indices(&head)
        .map(|(i, _)| i)
        .find(|&i| i == 0 || body.as_bytes()[i - 1] == b'\n')
        .unwrap_or_else(|| panic!("{script} lacks {name}()"));
    let mut end = start;
    for line in body[start..].split_inclusive('\n') {
        end += line.len();
        if line == "}\n" {
            return body[start..end].to_string();
        }
    }
    panic!("{script}: {name}() is not closed by a line `}}`");
}

/// closing_sequence.sh ⑥ (review r1-c82-B1, plan_26112012 §6, workflow.md §막힘 3분류): after a non-zero sync_to_sub the
/// note names the cause by the exit code, and the sequence goes on (record and proceed; its own exit code is untouched) —
/// - the push-transport block (`PUSH_TRANSPORT_EXIT`, read from sync_to_sub.sh, not written again) is a normal block
///   whose delivery stays: rebuild, then reinstall (§2.5.1), neither a failure nor converged by the next B1;
/// - 7 is the origin-zero attestation (`assert_sub_origin_zero`, D12). The closing sequence writes 7 by hand, so this
///   check holds it to the only `exit 7`s of sync_to_sub.sh; the next B1 does not converge it either;
/// - any other code keeps the old line byte for byte; the call site hands the sync's own rc to the note.
///
/// The function runs byte for byte under `set -euo pipefail`, as the last command of an `||` list like the call site.
#[test]
fn closing_sequence_sub_propagation_note_by_exit_code() {
    let closing = std::fs::read_to_string(skill().join("scripts/closing_sequence.sh")).unwrap();
    assert_eq!(
        closing
            .matches("--branch \"$TOPO\" --apply \\\n            || sub_propagation_note \"$?\"\n")
            .count(),
        1,
        "the ⑥ call site hands the rc of sync_to_sub to the note"
    );
    let sync = std::fs::read_to_string(skill().join("scripts/sync_to_sub.sh")).unwrap();
    let origin = shell_function("sync_to_sub.sh", "assert_sub_origin_zero");
    assert_eq!(origin.matches("exit 7;").count(), 2, "{origin}");
    let code_exit_7: usize = sync
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .map(|l| l.matches("exit 7").count())
        .sum();
    assert_eq!(
        code_exit_7, 2,
        "an `exit 7` of sync_to_sub.sh outside assert_sub_origin_zero"
    );
    assert_eq!(sync_to_sub_assignment("PUSH_TRANSPORT_EXIT"), "13");
    let note = shell_function("closing_sequence.sh", "sub_propagation_note");
    let s = scratch("closing-note");
    let run = |subsync: &Path, rc: i32| -> String {
        let script = format!(
            "set -euo pipefail\nSUBSYNC='{}'\n{note}( exit {rc} ) || sub_propagation_note \"$?\"\necho continued\n",
            subsync.display()
        );
        let out = Command::new("bash")
            .arg("-c")
            .arg(&script)
            .current_dir(&s.0)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "rc {rc}: {}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "continued\n", "rc {rc}: the sequence goes on");
        text(&out.stderr)
    };
    let old = "[closing]   ⚠ 서브 전파 실패 — 기재하고 진행(서브는 다음 B1 이 수렴시킨다)\n";
    let real = skill().join("scripts/sync_to_sub.sh");
    let err = run(&real, 13);
    for want in [
        "정상 차단 — 서브 재빌드(build_rust_packages.sh) 뒤 재장착(§2.5.1)",
        "exit 13",
        "배달된 내용은 남았고 실패가 아니다",
        "다음 B1 도 같은 차단",
    ] {
        assert!(err.contains(want), "rc 13 lacks {want:?}: {err}");
    }
    assert!(!err.contains("수렴") && !err.contains("서브 전파 실패"), "rc 13: {err}");
    let err = run(&real, 7);
    for want in [
        "exit 7",
        "원격 0 확증 실패",
        "D12",
        "이번 배달은 남지 않았다",
        "다음 B1 도 같은 자리에서 멈춘다",
    ] {
        assert!(err.contains(want), "rc 7 lacks {want:?}: {err}");
    }
    assert!(!err.contains("수렴") && !err.contains("서브 전파 실패"), "rc 7: {err}");
    for rc in [1, 2, 5, 11, 12] {
        assert_eq!(run(&real, rc), old, "rc {rc} keeps the old line");
    }
    // The block code is sync_to_sub.sh's: a stand-in that declares 14 moves the normal block to 14, and 13 is then plain.
    let stand_in = s.0.join("sync_to_sub.sh");
    write(&stand_in, "PUSH_TRANSPORT_EXIT=14\n");
    assert!(
        run(&stand_in, 14).contains("서브 전파 정상 차단"),
        "rc 14 under PUSH_TRANSPORT_EXIT=14"
    );
    assert_eq!(run(&stand_in, 13), old, "rc 13 when the declared block code is 14");
}

/// A small RFC 8259 reader for the contract checks: the fixed surface is the parsed value (L2), so the checks read the
/// output as JSON instead of comparing bytes. Numbers keep their source text; no dependency of the crate is used.
mod json {
    // Each crate's checks use a different part of this shared reader.
    #![allow(dead_code)]

    #[derive(Debug, Clone, PartialEq)]
    pub enum Json {
        Null,
        Bool(bool),
        Num(String),
        Str(String),
        Arr(Vec<Json>),
        Obj(Vec<(String, Json)>),
    }

    impl Json {
        pub fn parse(text: &str) -> Result<Json, String> {
            let mut r = Reader {
                b: text.as_bytes(),
                i: 0,
            };
            let v = r.value()?;
            r.ws();
            if r.i != r.b.len() {
                return Err(format!("text after the JSON value at byte {}", r.i));
            }
            Ok(v)
        }
        pub fn get(&self, key: &str) -> Option<&Json> {
            match self {
                Json::Obj(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
                _ => None,
            }
        }
        /// `self[key]`, failing the check when the key is absent.
        pub fn at(&self, key: &str) -> &Json {
            self.get(key)
                .unwrap_or_else(|| panic!("key {key:?} missing in {self:?}"))
        }
        pub fn keys(&self) -> Vec<&str> {
            match self {
                Json::Obj(m) => m.iter().map(|(k, _)| k.as_str()).collect(),
                _ => Vec::new(),
            }
        }
        pub fn str(&self) -> Option<&str> {
            match self {
                Json::Str(s) => Some(s),
                _ => None,
            }
        }
        pub fn arr(&self) -> Option<&[Json]> {
            match self {
                Json::Arr(a) => Some(a),
                _ => None,
            }
        }
        /// The JSON type name: null, bool, number, string, array, object.
        pub fn kind(&self) -> &'static str {
            match self {
                Json::Null => "null",
                Json::Bool(_) => "bool",
                Json::Num(_) => "number",
                Json::Str(_) => "string",
                Json::Arr(_) => "array",
                Json::Obj(_) => "object",
            }
        }
        /// The same parsed value, object keys in any order (key order is not part of an L2 value).
        pub fn same(&self, other: &Json) -> bool {
            match (self, other) {
                (Json::Obj(a), Json::Obj(b)) => {
                    a.len() == b.len()
                        && a.iter()
                            .all(|(k, v)| b.iter().any(|(k2, v2)| k == k2 && v.same(v2)))
                }
                (Json::Arr(a), Json::Arr(b)) => {
                    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same(y))
                }
                _ => self == other,
            }
        }
        /// A list of strings (e.g. `reason_codes`), failing the check on any other shape.
        pub fn strs(&self) -> Vec<String> {
            let items = self
                .arr()
                .unwrap_or_else(|| panic!("not an array: {self:?}"));
            items
                .iter()
                .map(|v| {
                    v.str()
                        .unwrap_or_else(|| panic!("not a string: {v:?}"))
                        .to_string()
                })
                .collect()
        }
    }

    struct Reader<'a> {
        b: &'a [u8],
        i: usize,
    }

    impl Reader<'_> {
        fn ws(&mut self) {
            while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            }
        }
        fn eat(&mut self, lit: &str) -> Result<(), String> {
            if self.b[self.i..].starts_with(lit.as_bytes()) {
                self.i += lit.len();
                Ok(())
            } else {
                Err(format!("expected {lit:?} at byte {}", self.i))
            }
        }
        fn value(&mut self) -> Result<Json, String> {
            self.ws();
            match self.b.get(self.i) {
                None => Err("unexpected end of input".into()),
                Some(b'{') => {
                    self.i += 1;
                    let mut m = Vec::new();
                    self.ws();
                    if self.b.get(self.i) == Some(&b'}') {
                        self.i += 1;
                        return Ok(Json::Obj(m));
                    }
                    loop {
                        self.ws();
                        let k = self.string()?;
                        self.ws();
                        self.eat(":")?;
                        let v = self.value()?;
                        m.push((k, v));
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(b'}') => {
                                self.i += 1;
                                return Ok(Json::Obj(m));
                            }
                            _ => return Err(format!("expected ',' or '}}' at byte {}", self.i)),
                        }
                    }
                }
                Some(b'[') => {
                    self.i += 1;
                    let mut a = Vec::new();
                    self.ws();
                    if self.b.get(self.i) == Some(&b']') {
                        self.i += 1;
                        return Ok(Json::Arr(a));
                    }
                    loop {
                        a.push(self.value()?);
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(b']') => {
                                self.i += 1;
                                return Ok(Json::Arr(a));
                            }
                            _ => return Err(format!("expected ',' or ']' at byte {}", self.i)),
                        }
                    }
                }
                Some(b'"') => Ok(Json::Str(self.string()?)),
                Some(b't') => self.eat("true").map(|_| Json::Bool(true)),
                Some(b'f') => self.eat("false").map(|_| Json::Bool(false)),
                Some(b'n') => self.eat("null").map(|_| Json::Null),
                Some(c) if *c == b'-' || c.is_ascii_digit() => {
                    let start = self.i;
                    while self.i < self.b.len()
                        && matches!(
                            self.b[self.i],
                            b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
                        )
                    {
                        self.i += 1;
                    }
                    let t = std::str::from_utf8(&self.b[start..self.i])
                        .unwrap()
                        .to_string();
                    t.parse::<f64>()
                        .map_err(|e| format!("bad number {t:?}: {e}"))?;
                    Ok(Json::Num(t))
                }
                Some(c) => Err(format!("unexpected byte {c:#x} at {}", self.i)),
            }
        }
        fn hex4(&mut self) -> Result<u32, String> {
            let h = self.b.get(self.i..self.i + 4).ok_or("short \\u escape")?;
            let v = u32::from_str_radix(std::str::from_utf8(h).map_err(|e| e.to_string())?, 16)
                .map_err(|e| e.to_string())?;
            self.i += 4;
            Ok(v)
        }
        fn string(&mut self) -> Result<String, String> {
            self.eat("\"")?;
            let mut out = Vec::new();
            loop {
                let c = *self.b.get(self.i).ok_or("unterminated string")?;
                self.i += 1;
                match c {
                    b'"' => return String::from_utf8(out).map_err(|e| e.to_string()),
                    b'\\' => {
                        let e = *self.b.get(self.i).ok_or("unterminated escape")?;
                        self.i += 1;
                        let ch = match e {
                            b'"' => '"',
                            b'\\' => '\\',
                            b'/' => '/',
                            b'b' => '\u{8}',
                            b'f' => '\u{c}',
                            b'n' => '\n',
                            b'r' => '\r',
                            b't' => '\t',
                            b'u' => {
                                let hi = self.hex4()?;
                                let code = if (0xD800..0xDC00).contains(&hi) {
                                    self.eat("\\u")?;
                                    let lo = self.hex4()?;
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    hi
                                };
                                char::from_u32(code).ok_or("lone surrogate")?
                            }
                            _ => return Err(format!("bad escape at byte {}", self.i)),
                        };
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    }
                    c if c < 0x20 => return Err(format!("control byte in string at {}", self.i)),
                    c => out.push(c),
                }
            }
        }
    }
}
