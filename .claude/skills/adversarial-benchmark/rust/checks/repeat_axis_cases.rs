//! The `repeat_axis` and `repeat_axis_api` programs against the ORIGINAL `repeat_axis.py`'s captured behaviour.
//!
//! * `repeat_axis/api.jsonl` - 103 pure API observations (`band_pct`, `parse_repeats`, `summarize`,
//!   `repetition_established`) fed to `evaluate-jsonl`; whole results compare by their ordered JSON text, so an
//!   `int`/`float`/`bool` or key-order difference is a difference and NaN compares by spelling.
//! * `repeat_axis/filesystem_cases.json` - 42 real CLI invocations with the whole before/after file tree
//!   (`kind`, bytes) compared, stdout and exit status exact; stderr exact except that an uncaught Python exception
//!   is compared in the text before the `Traceback` line and in its final `Class: message` line (Python frames are
//!   source-language specific).
//! * `repeat_axis/campaign_cases.json` - 82 `load_campaign_budgets` / `resolve_repeats` calls in temporary standard
//!   repository trees with the real `campaign_init.py` copied in (`@ROOT@` is the scratch root); the tree is
//!   unchanged by every call.
//! * `repeat_axis/cli_goldens.jsonl` - 454 argparse edge-case invocations captured from the original (top parser,
//!   subparsers, abbreviations, `--`, terminal widths).
//! * the program's own self-test, which must reproduce the original's transcript by really evaluating its checks,
//!   and must fail (not pass) with a missing schema or a missing owner source.
//!
//! The campaign owner is answered natively (no Python adapter, no interpreter). The real repository can be given by
//! `REPEAT_AXIS_REPO_ROOT`; otherwise the installed owner layout supplies it. Missing actual files fail the check.
//! Every comparison is with committed goldens recorded from the originals; no Python program runs.

#[path = "common.rs"]
mod common;

use agent_runtime_support::json::wire::{self, Format, Record};
use common::{command, data_path};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use sweep_stop::campaign_record::record_text;

const API: &str = env!("CARGO_BIN_EXE_repeat_axis_api");
const CLI: &str = env!("CARGO_BIN_EXE_repeat_axis");
const TRACEBACK: &str = "Traceback (most recent call last):\n";
/// The campaign owner is its native launcher (the retired campaign_init.py may be absent).
const OWNER_REL: &str = ".claude/skills/terraforming_node/scripts/campaign_init.sh";
const SCHEMA_REL: &str = "campaigns/_template/campaign.schema.json";

// ── environment ─────────────────────────────────────────────────────────────────

fn real_repo() -> PathBuf {
    let repo = std::env::var_os("REPEAT_AXIS_REPO_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(4)
                .expect("installed owner layout has a repository root")
                .to_path_buf()
        });
    assert!(
        repo.join(OWNER_REL).is_file(),
        "NOT_RUN: no campaign_init.sh under {}",
        repo.display()
    );
    repo
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "repeat-axis-check.{}.{tag}.{number}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn base64_decode(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        other => panic!("bad base64 byte {other}"),
    };
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in text.bytes().filter(|b| *b != b'=') {
        buffer = (buffer << 6) | u32::from(value(byte));
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
enum Entry {
    Directory,
    File(Vec<u8>),
}

fn snapshot(root: &Path) -> BTreeMap<String, Entry> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Entry>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .to_string();
            if path.is_dir() {
                out.insert(relative, Entry::Directory);
                walk(root, &path, out);
            } else {
                out.insert(relative, Entry::File(std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn as_dict(value: &Record) -> &Record {
    assert!(
        matches!(value, Record::Object(_)),
        "expected object, got {}",
        value.repr()
    );
    value
}

fn loads(text: &str) -> Result<Record, wire::Error> {
    wire::from_str(text).map(|document| Record::decode(document.root()))
}

fn text(value: Option<&Record>) -> String {
    match value {
        Some(Record::String(text)) => text
            .as_str()
            .expect("reference text is encodable")
            .to_owned(),
        other => panic!("expected string, got {other:?}"),
    }
}

fn json_file(name: &str) -> Record {
    let raw = std::fs::read_to_string(data_path(&format!("repeat_axis/{name}"))).unwrap();
    loads(&raw).unwrap_or_else(|error| panic!("{name}: {error}"))
}

/// Ordered JSON spelling of a value (what the transport prints).
fn spelled(value: &Record) -> String {
    value
        .encode_text(Format::Ascii)
        .expect("reference values are printable")
        .into_utf8()
        .unwrap()
}

fn tree_of(description: &Record) -> BTreeMap<String, Entry> {
    description
        .members()
        .iter()
        .map(|(path, entry)| {
            let entry = as_dict(entry);
            let kind = text(entry.get("kind"));
            let value = match kind.as_str() {
                "directory" => Entry::Directory,
                "file" => Entry::File(base64_decode(&text(entry.get("bytes_base64")))),
                other => panic!("unknown entry kind {other}"),
            };
            (path.as_str().unwrap().to_owned(), value)
        })
        .collect()
}

fn materialize(root: &Path, tree: &BTreeMap<String, Entry>) {
    for (relative, entry) in tree {
        let path = root.join(relative);
        match entry {
            Entry::Directory => std::fs::create_dir_all(&path).unwrap(),
            Entry::File(bytes) => {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, bytes).unwrap();
            }
        }
    }
}

/// A standard repository tree holding a copy of the real owner.
fn owner_root(tag: &str) -> Scratch {
    let scratch = Scratch::new(tag);
    let owner = scratch.0.join(OWNER_REL);
    std::fs::create_dir_all(owner.parent().unwrap()).unwrap();
    std::fs::copy(real_repo().join(OWNER_REL), owner).unwrap();
    scratch
}

struct Outcome {
    stdout: Vec<u8>,
    stderr: String,
    code: i32,
}

fn run(
    bin: &str,
    argv: &[String],
    cwd: &Path,
    columns: Option<&str>,
    repo: &Path,
    stdin: Option<&str>,
) -> Outcome {
    let mut child = command(bin, columns, argv)
        .current_dir(cwd)
        .env("REPEAT_AXIS_REPO_ROOT", repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = stdin {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    } else {
        drop(child.stdin.take());
    }
    let output = child.wait_with_output().unwrap();
    Outcome {
        stdout: output.stdout,
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
        code: output.status.code().unwrap_or(-1),
    }
}

/// stderr as compared with the original's: exact, except that frames after the `Traceback` header are dropped.
fn stderr_projection(stderr: &str) -> String {
    match stderr.split_once(TRACEBACK) {
        None => stderr.to_string(),
        Some((head, body)) => {
            let last = body
                .lines()
                .rfind(|line| !line.trim().is_empty())
                .unwrap_or("");
            format!("{head}{TRACEBACK}  (native: Python stack frames are not reproduced)\n{last}\n")
        }
    }
}

// ── 103 API observations ────────────────────────────────────────────────────────

#[test]
fn api_observations_match_the_original() {
    let raw = std::fs::read_to_string(data_path("repeat_axis/api.jsonl")).unwrap();
    let records: Vec<Record> = raw
        .lines()
        .map(|line| as_dict(&loads(line).unwrap()).clone())
        .collect();
    assert_eq!(records.len(), 103);
    let mut input = String::new();
    for record in &records {
        let mut row = Record::Object(Vec::new());
        for key in ["id", "operation", "arguments"] {
            row.set(key, record.get(key).unwrap().clone());
        }
        input.push_str(&spelled(&row));
        input.push('\n');
    }
    let outcome = run(
        API,
        &["evaluate-jsonl".into()],
        Path::new("."),
        None,
        &real_repo(),
        Some(&input),
    );
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    let output = String::from_utf8(outcome.stdout).unwrap();
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(lines.len(), records.len(), "one answer per record");
    for (record, line) in records.iter().zip(lines) {
        let answer = loads(line).unwrap();
        let answer = as_dict(&answer);
        let expected = as_dict(record.get("expected").unwrap());
        let id = text(record.get("id"));
        assert_eq!(text(answer.get("id")), id);
        assert_eq!(
            text(answer.get("kind")),
            text(expected.get("kind")),
            "{id}: {line}"
        );
        if text(expected.get("kind")) == "value" {
            assert_eq!(
                spelled(answer.get("value").unwrap()),
                spelled(expected.get("value").unwrap()),
                "{id}"
            );
        } else {
            assert_eq!(text(answer.get("type")), text(expected.get("type")), "{id}");
            assert_eq!(
                text(answer.get("message")),
                text(expected.get("message")),
                "{id}"
            );
        }
    }
}

// ── 42 filesystem CLI cases ─────────────────────────────────────────────────────

#[test]
fn filesystem_cli_cases_match_the_original() {
    let cases = match json_file("filesystem_cases.json") {
        Record::Array(cases) => cases,
        other => panic!("not a list: {}", other.type_name()),
    };
    assert_eq!(cases.len(), 42);
    // The `_bootstrap` owner context: a repository tree with the real owner and no ACTIVE pointer.
    let context = owner_root("context");
    for case in &cases {
        let case = as_dict(case);
        let id = text(case.get("id"));
        let argv: Vec<String> = match case.get("argv") {
            Some(Record::Array(items)) => items.iter().map(|item| text(Some(item))).collect(),
            _ => panic!("{id}: argv"),
        };
        let scratch = Scratch::new("fs");
        materialize(&scratch.0, &tree_of(as_dict(case.get("before").unwrap())));
        let outcome = run(CLI, &argv, &scratch.0, None, &context.0, None);
        let expected_stdout = text(case.get("stdout"));
        assert_eq!(
            String::from_utf8_lossy(&outcome.stdout),
            expected_stdout,
            "{id}: stdout"
        );
        assert_eq!(
            stderr_projection(&outcome.stderr),
            stderr_projection(&text(case.get("stderr"))),
            "{id}: stderr"
        );
        let expected_code = match case.get("exit_code") {
            Some(Record::Integer(code)) => code.to_string(),
            other => panic!("{id}: {other:?}"),
        };
        assert_eq!(outcome.code.to_string(), expected_code, "{id}: exit");
        assert_eq!(
            snapshot(&scratch.0),
            tree_of(as_dict(case.get("after").unwrap())),
            "{id}: tree"
        );
    }
}

// ── 82 campaign-owner cases ─────────────────────────────────────────────────────

#[test]
fn campaign_declaration_cases_match_the_original() {
    let cases = match json_file("campaign_cases.json") {
        Record::Array(cases) => cases,
        other => panic!("not a list: {}", other.type_name()),
    };
    assert_eq!(cases.len(), 82);
    let owner_source = std::fs::read(real_repo().join(OWNER_REL)).unwrap();
    for case in &cases {
        let case = as_dict(case);
        let id = text(case.get("id"));
        let scratch = Scratch::new("camp");
        if let Some(Record::Array(directories)) = case.get("directories") {
            for directory in directories {
                std::fs::create_dir_all(scratch.0.join(text(Some(directory)))).unwrap();
            }
        }
        for (relative, encoded) in as_dict(case.get("files").unwrap()).members() {
            let path = scratch.0.join(relative.as_str().unwrap());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, base64_decode(&text(Some(encoded)))).unwrap();
        }
        if matches!(case.get("owner_present"), Some(Record::Bool(true))) {
            let owner = scratch.0.join(OWNER_REL);
            std::fs::create_dir_all(owner.parent().unwrap()).unwrap();
            std::fs::write(owner, &owner_source).unwrap();
        }
        let before = snapshot(&scratch.0);
        let mut arguments = as_dict(case.get("arguments").unwrap()).clone();
        arguments.set("repo_root", record_text(&scratch.0.to_string_lossy()));
        let mut row = Record::Object(Vec::new());
        row.set("id", record_text(&id));
        row.set("operation", case.get("operation").unwrap().clone());
        row.set("arguments", arguments);
        let outcome = run(
            API,
            &["evaluate-jsonl".into()],
            Path::new("."),
            None,
            &real_repo(),
            Some(&format!("{}\n", spelled(&row))),
        );
        assert_eq!(outcome.code, 0, "{id}: {}", outcome.stderr);
        let answer = loads(String::from_utf8(outcome.stdout).unwrap().trim_end()).unwrap();
        let answer = as_dict(&answer);
        let expected = as_dict(case.get("expected").unwrap());
        assert_eq!(
            text(answer.get("kind")),
            text(expected.get("kind")),
            "{id}: {answer:?}"
        );
        if text(expected.get("kind")) == "value" {
            assert_eq!(
                spelled(answer.get("value").unwrap()),
                spelled(expected.get("value").unwrap()),
                "{id}"
            );
        } else {
            assert_eq!(text(answer.get("type")), text(expected.get("type")), "{id}");
            let message = text(answer.get("message"))
                .replace(&scratch.0.to_string_lossy().to_string(), "@ROOT@");
            assert_eq!(message, text(expected.get("message")), "{id}");
        }
        assert_eq!(
            snapshot(&scratch.0),
            before,
            "{id}: a query must not change the tree"
        );
    }
}

#[test]
fn the_cli_resolves_abbreviations_and_refuses_ambiguous_options() {
    let scratch = Scratch::new("argv");
    let repo = real_repo();
    let help = run(CLI, &["--help".into()], &scratch.0, Some("80"), &repo, None);
    assert_eq!(help.code, 0);
    assert!(String::from_utf8_lossy(&help.stdout).contains("usage: repeat_axis.sh"));
    assert!(help.stderr.is_empty());

    let resolve = |option: &str| {
        run(
            CLI,
            &[
                "resolve".into(),
                option.into(),
                "4".into(),
                "--preset-source".into(),
                "declared(test)".into(),
            ],
            &scratch.0,
            None,
            &repo,
            None,
        )
    };
    let spelled = resolve("--preset-default");
    let shortened = resolve("--preset-de");
    assert_eq!(spelled.code, 0, "{}", spelled.stderr);
    assert_eq!(shortened.code, spelled.code, "{}", shortened.stderr);
    assert_eq!(shortened.stdout, spelled.stdout);
    assert_eq!(shortened.stderr, spelled.stderr);

    let ambiguous = resolve("--repea");
    assert_eq!(ambiguous.code, 2);
    assert!(ambiguous.stdout.is_empty());
    assert!(ambiguous.stderr.contains("ambiguous option: --repea"));

    let rejected = resolve("--not-an-option");
    assert_eq!(rejected.code, 2);
    assert!(rejected.stdout.is_empty());
    assert!(rejected.stderr.contains("--not-an-option"));
}

// ── constants ───────────────────────────────────────────────────────────────────

#[test]
fn native_constants_equal_the_original_modules() {
    let outcome = run(
        API,
        &["constants".into()],
        Path::new("."),
        None,
        &real_repo(),
        None,
    );
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    let native = loads(String::from_utf8(outcome.stdout).unwrap().trim_end()).unwrap();
    let golden = json_file("constants.json");
    // The module's constants are a set of names; the order of the capture is not a property of the original.
    let (native_map, golden_map) = (as_dict(&native), as_dict(&golden));
    assert_eq!(
        native_map.members().len(),
        golden_map.members().len(),
        "same constants"
    );
    for (name, value) in golden_map.members() {
        let own = native_map
            .get(&name.as_str().unwrap())
            .unwrap_or_else(|| panic!("constant {name:?} is missing"));
        assert_eq!(spelled(own), spelled(value), "{name:?}");
    }
    // The floor is the runtime schema's, not a copy: the schema of the real repository says the same.
    let schema = loads(&std::fs::read_to_string(real_repo().join(SCHEMA_REL)).unwrap()).unwrap();
    let minimum = as_dict(
        as_dict(
            as_dict(
                as_dict(as_dict(&schema).get("definitions").unwrap())
                    .get("budgets")
                    .unwrap(),
            )
            .get("properties")
            .unwrap(),
        )
        .get("repeats")
        .unwrap(),
    )
    .get("minimum")
    .unwrap()
    .clone();
    assert_eq!(
        spelled(as_dict(&native).get("FULL_REPEATS_MIN").unwrap()),
        spelled(&minimum)
    );
}

// ── own self-test ───────────────────────────────────────────────────────────────

#[test]
fn self_test_evaluates_its_checks_and_reproduces_the_original_transcript() {
    let scratch = Scratch::new("selftest");
    let outcome = run(
        CLI,
        &["--self-test".into()],
        &scratch.0,
        None,
        &real_repo(),
        None,
    );
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    let original =
        std::fs::read_to_string(data_path("repeat_axis/original-selftest.stdout")).unwrap();
    assert_eq!(String::from_utf8_lossy(&outcome.stdout), original);
    assert_eq!(outcome.stderr, "");
}

#[test]
fn self_test_fails_when_the_schema_fixture_is_missing() {
    let root = owner_root("noschema"); // owner present, no campaigns/_template schema
    let outcome = run(CLI, &["--self-test".into()], &root.0, None, &root.0, None);
    assert_eq!(outcome.code, 1);
    let stdout = String::from_utf8_lossy(&outcome.stdout);
    assert!(
        stdout.starts_with("  [FAIL] A1 ★교차검증 campaign.schema.json budgets.repeats.minimum == FULL_REPEATS_MIN (schema=None · 상수=3)\n"),
        "{stdout}"
    );
    assert!(
        outcome
            .stderr
            .starts_with("[repeat_axis --self-test] FAIL 1 건: ['A1 "),
        "{}",
        outcome.stderr
    );
    assert!(!stdout.contains("전부 통과"));
}

#[test]
fn self_test_fails_when_the_owner_source_is_missing() {
    let root = Scratch::new("noowner");
    let schema = root.0.join(SCHEMA_REL);
    std::fs::create_dir_all(schema.parent().unwrap()).unwrap();
    std::fs::copy(real_repo().join(SCHEMA_REL), schema).unwrap();
    let outcome = run(CLI, &["--self-test".into()], &root.0, None, &root.0, None);
    assert_eq!(outcome.code, 1);
    let stdout = String::from_utf8_lossy(&outcome.stdout);
    assert!(
        stdout.lines().last().unwrap().contains("P2 3·'5' 수용"),
        "{stdout}"
    );
    let last = outcome.stderr.lines().rfind(|l| !l.is_empty()).unwrap();
    assert!(
        last.starts_with("FileNotFoundError: [Errno 2] No such file or directory: '"),
        "{last}"
    );
    assert!(last.ends_with("campaign_init.sh'"), "{last}");
}

// ── no Python route; an installed resolver always answers natively ─────────────

#[test]
fn a_different_owner_program_is_answered_natively_and_python_settings_are_ignored() {
    let root = owner_root("noadapter");
    // A different program: there is no adapter any more; the installed resolver answers natively.
    std::fs::write(root.0.join(OWNER_REL), b"# a different program\n").unwrap();
    let argv: Vec<String> = ["resolve", "--preset-default", "3", "--preset-source", "p"]
        .map(String::from)
        .to_vec();
    let reference = command_plain(&owner_root("noadapter_ref").0, &argv);
    assert_eq!(reference.status.code(), Some(0));
    let output = command_plain(&root.0, &argv);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, reference.stdout);
    // The former adapter and interpreter settings are not read: a broken interpreter changes nothing.
    let output = command(CLI, None, &argv)
        .current_dir(&root.0)
        .env("REPEAT_AXIS_REPO_ROOT", &root.0)
        .env(
            "REPEAT_AXIS_CAMPAIGN_ADAPTER",
            root.0.join("no-such-adapter"),
        )
        .env("REPEAT_AXIS_PYTHON", root.0.join("no-such-interpreter"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, reference.stdout);
    // No owner file and no launcher: the original's loud substitution.
    let empty = Scratch::new("emptyroot");
    let output = command_plain(&empty.0, &argv);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "3\u{1f}defaulted(preset p 기본 3 · 캠페인 해소자 부재: .claude/skills/terraforming_node/scripts/campaign_init.sh — 선언을 읽지 못했다)\u{1f}warm-rerun\n"
    );
}

fn command_plain(root: &Path, argv: &[String]) -> std::process::Output {
    command(CLI, None, argv)
        .current_dir(root)
        .env("REPEAT_AXIS_REPO_ROOT", root)
        .output()
        .unwrap()
}

#[test]
fn a_missing_repository_root_is_a_named_refusal_only_where_it_is_needed() {
    let scratch = Scratch::new("noroot");
    let run_with = |argv: &[&str]| {
        let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        command(CLI, None, &argv)
            .current_dir(&scratch.0)
            .env_remove("REPEAT_AXIS_REPO_ROOT")
            .output()
            .unwrap()
    };
    // An explicit count never touches the root.
    assert_eq!(
        run_with(&["resolve", "--repeats", "3"]).status.code(),
        Some(0)
    );
    let output = run_with(&["resolve", "--preset-default", "3", "--preset-source", "p"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr)
        .contains("RepeatAxisConfigurationError: the repository root is not configured"));
}

// ── R44: routing of the campaign owner (own synthetic fixtures) ─────────────────

mod r44_routes {
    use super::{command, data_path, owner_root, spelled, Record, Scratch, CLI, OWNER_REL};
    use agent_runtime_support::json::wire::Text;
    use std::path::Path;
    use std::process::Command;
    use sweep_stop::campaign_record::{record_points, record_text};
    use sweep_stop::repeat_owner::{CampaignOwner, ConfiguredCampaignOwner};

    fn argv() -> Vec<String> {
        ["resolve", "--preset-default", "3", "--preset-source", "p"]
            .map(String::from)
            .to_vec()
    }

    /// One CLI run with a route observer; `configure` may add settings.
    fn observed(
        root: &Path,
        configure: impl FnOnce(&mut Command),
    ) -> (std::process::Output, Vec<String>) {
        let observer = root.join("route.jsonl");
        let _ = std::fs::remove_file(&observer);
        let mut cmd = command(CLI, None, &argv());
        cmd.current_dir(root)
            .env("REPEAT_AXIS_REPO_ROOT", root)
            .env("REPEAT_AXIS_ROUTE_OBSERVER", &observer);
        configure(&mut cmd);
        let output = cmd.output().unwrap();
        let lines = std::fs::read_to_string(&observer)
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect();
        (output, lines)
    }

    fn is_native(line: &str) -> bool {
        line.contains("\"route\": \"NativeCurrentSource\"")
            && line.contains("\"python_child\": false")
            && line.contains("\"child_pid\": null")
    }

    #[test]
    fn the_default_run_is_native_and_former_python_settings_change_nothing() {
        let root = owner_root("r44_native");
        let (native, native_lines) = observed(&root.0, |_| {});
        assert_eq!(
            native.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            native_lines.len(),
            1,
            "one open, one line: {native_lines:?}"
        );
        assert!(
            is_native(&native_lines[0]) && native_lines[0].contains("\"opened\": true"),
            "{native_lines:?}"
        );
        for (name, value) in [
            ("REPEAT_AXIS_CAMPAIGN_ADAPTER", "/no/such/adapter.py"),
            ("REPEAT_AXIS_PYTHON", "python3"),
            ("REPEAT_AXIS_PYTHON", ""),
            ("REPEAT_AXIS_COMPAT_ADAPTER", "/no/such/adapter.py"),
        ] {
            let (output, lines) = observed(&root.0, |cmd| {
                cmd.env(name, value);
            });
            assert_eq!(output.status.code(), Some(0), "{name}={value:?}");
            assert!(is_native(&lines[0]), "{name}={value:?}: {lines:?}");
            assert_eq!(native.stdout, output.stdout, "{name}={value:?}");
        }
    }

    #[test]
    fn a_different_or_unreadable_owner_is_answered_natively() {
        let canonical = std::fs::read(super::real_repo().join(OWNER_REL)).unwrap();
        let mut commented = canonical.clone();
        commented.extend_from_slice(b"\n# one more byte of comment\n");
        let reference = {
            let root = owner_root("r44_ref");
            observed(&root.0, |_| {}).0.stdout
        };
        for (tag, bytes) in [
            ("comment", commented),
            ("other", b"raise SystemExit(9)\n".to_vec()),
        ] {
            let root = owner_root(&format!("r44_variant_{tag}"));
            std::fs::write(root.0.join(OWNER_REL), bytes).unwrap();
            let (output, lines) = observed(&root.0, |_| {});
            assert_eq!(
                output.status.code(),
                Some(0),
                "{tag}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(is_native(&lines[0]), "{tag}: {lines:?}");
            assert_eq!(output.stdout, reference, "{tag}");
        }
        // unreadable (mode 000, uid != 0): the owner's bytes are never read, so it answers natively too
        if !is_root() {
            use std::os::unix::fs::PermissionsExt;
            let root = owner_root("r44_unreadable");
            let owner = root.0.join(OWNER_REL);
            std::fs::set_permissions(&owner, std::fs::Permissions::from_mode(0o000)).unwrap();
            let (output, lines) = observed(&root.0, |_| {});
            assert!(is_native(&lines[0]), "{lines:?}");
            assert_eq!(output.status.code(), Some(0));
            assert_eq!(output.stdout, reference);
        }
    }

    fn is_root() -> bool {
        // uid 0 reads mode-000 files; the check needs a real permission failure
        std::fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .any(|l| l.starts_with("Uid:") && l.split_whitespace().nth(1) == Some("0"))
    }

    #[test]
    fn an_absent_owner_is_decided_by_the_file_checks_and_opens_nothing() {
        let empty = Scratch::new("r44_absent");
        let (output, lines) = observed(&empty.0, |_| {});
        assert_eq!(output.status.code(), Some(0));
        assert!(
            lines.len() == 1
                && lines[0].contains("\"route\": \"Absent\"")
                && lines[0].contains("\"opened\": false")
                && lines[0].contains("\"python_child\": false"),
            "{lines:?}"
        );
        // a directory at the owner path, and a non-directory parent: not regular files => absent as before
        let dir = Scratch::new("r44_dirowner");
        std::fs::create_dir_all(dir.0.join(OWNER_REL)).unwrap();
        let (_, lines) = observed(&dir.0, |_| {});
        assert!(lines[0].contains("\"route\": \"Absent\""), "{lines:?}");
        let blocked = Scratch::new("r44_notdir");
        std::fs::write(blocked.0.join(".claude"), b"a file").unwrap();
        let (output, lines) = observed(&blocked.0, |_| {});
        assert_eq!(output.status.code(), Some(0));
        assert!(lines[0].contains("\"route\": \"Absent\""), "{lines:?}");
        // the launcher alone also means the resolver is installed (a checkout whose owner program was retired)
        let launcher_only = Scratch::new("r44_launcher_only");
        let launcher = launcher_only
            .0
            .join(sweep_stop::repeat_owner::CAMPAIGN_LAUNCHER_REL);
        std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        std::fs::write(&launcher, b"#!/bin/bash\n").unwrap();
        let (output, lines) = observed(&launcher_only.0, |_| {});
        assert_eq!(output.status.code(), Some(0));
        assert!(is_native(&lines[0]), "{lines:?}");
    }

    #[test]
    fn a_requested_route_record_that_cannot_be_written_is_a_control_failure_not_a_route() {
        let root = owner_root("r44_observer_fail");
        std::fs::create_dir_all(root.0.join("route.jsonl")).unwrap();
        let mut cmd = command(CLI, None, &argv());
        let output = cmd
            .current_dir(&root.0)
            .env("REPEAT_AXIS_REPO_ROOT", &root.0)
            .env("REPEAT_AXIS_ROUTE_OBSERVER", root.0.join("route.jsonl"))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("CampaignRouteObserverError"));
    }

    // ---- Native against the recorded answers of the former Python adapter, on own fixtures -------------------------------
    //
    // `repeat_axis/r44_native_goldens.jsonl` holds, per fixture, every answer and failure one session gives. It was
    // captured from the native session at a commit whose own check asserted it equal, answer for answer, to the live
    // Python query adapter over the reviewed campaign_init.py (2026-11-16); fixture roots are spelled `@ROOT@`.
    // `REPEAT_AXIS_WRITE_GOLDENS=1` rewrites it (a deliberate, reviewed act).

    fn show(value: &Record, roots: &[String]) -> String {
        match value {
            Record::String(text) => {
                // a lone surrogate is spelled `<U+XXXX>` so the rest of the text (a fixture root) stays comparable
                let spelled: String = text
                    .code_points()
                    .map(|point| {
                        char::from_u32(point)
                            .map_or_else(|| format!("<U+{point:04X}>"), String::from)
                    })
                    .collect();
                let mut shown = format!("s{spelled:?}");
                for root in roots {
                    shown = shown.replace(root.as_str(), "@ROOT@");
                }
                shown
            }
            Record::Array(items) => format!(
                "[{}]",
                items
                    .iter()
                    .map(|item| show(item, roots))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            other => format!("<{}>", other.type_name()),
        }
    }

    fn camp_ids() -> Vec<Record> {
        let text = |points: &[u32]| record_points(Text::from_code_points(points.to_vec()));
        let mut dict = Record::Object(Vec::new());
        dict.set("k", Record::Integer((1).to_string()));
        vec![
            Record::Integer((5).to_string()),
            Record::Integer((0).to_string()),
            Record::Bool(true),
            Record::Bool(false),
            Record::Float(1.5),
            Record::Float(0.0),
            text(&[]),
            Record::Array(Vec::new()),
            Record::Array(vec![Record::Integer((1).to_string())]),
            Record::Object(Vec::new()),
            dict,
            Record::Null,
            text(&[0x63, 0x61, 0x6d, 0x70, 0x2d, 0x78]),
            text(&[0x2e, 0x2e, 0x2f, 0x78]),
            text(&[0x2f, 0x61, 0x62, 0x73, 0x2f, 0x74]),
            text(&[0x2f, 0x2f, 0x61]),
            text(&[0xCA0, 0xD504]),
            text(&[0x61, 0, 0x62]),
        ]
    }

    /// Everything one session can be asked, rendered comparably (fixture roots spelled `@ROOT@`).
    fn observe(owner: &dyn CampaignOwner, repo: &Path, roots: &[String]) -> Vec<String> {
        let mut seen = Vec::new();
        let hide = |text: String| {
            roots
                .iter()
                .fold(text, |text, root| text.replace(root.as_str(), "@ROOT@"))
        };
        let mut session = match owner.open(repo) {
            Ok(Some(session)) => session,
            Ok(None) => return vec!["absent".into()],
            Err(failure) => {
                return vec![hide(format!(
                    "open-failed {} {}",
                    failure.class(),
                    failure.message()
                ))]
            }
        };
        let note = |r: Result<Record, sweep_stop::guidellm::Failure>| match r {
            Ok(value) => format!("ok {}", show(&value, roots)),
            Err(failure) => hide(format!("err {} {}", failure.class(), failure.message())),
        };
        seen.push(note(session.active_campaign_id()));
        seen.push(note(session.bootstrap_id()));
        seen.push(note(session.reserved_ids()));
        for id in camp_ids() {
            seen.push(note(
                session
                    .derive_root_path(&id)
                    .map(|path| sweep_stop::campaign_record::record_path(&path)),
            ));
        }
        seen
    }

    fn fixture(tag: &str, active: Option<&[u8]>, dirs: &[&str]) -> Scratch {
        let root = owner_root(tag);
        for dir in dirs {
            std::fs::create_dir_all(root.0.join("campaigns").join(dir)).unwrap();
        }
        if let Some(bytes) = active {
            std::fs::create_dir_all(root.0.join("campaigns")).unwrap();
            std::fs::write(root.0.join("campaigns/ACTIVE"), bytes).unwrap();
        }
        root
    }

    #[test]
    fn campaign_ids_require_utf8_at_the_owner_boundary() {
        let root = fixture("r44-native-campaign-id", None, &[]);
        let owner = ConfiguredCampaignOwner::new();
        let mut session = owner.open(&root.0).unwrap().expect("fixture owner");
        for point in [0xd800, 0xdcff] {
            let id = Record::String(Text::from_code_points(vec![point]));
            let failure = session.derive_root_path(&id).unwrap_err();
            assert_eq!(
                failure.line(),
                "UnicodeEncodeError: campaign ID is not valid UTF-8"
            );
        }
    }

    fn root_text(path: &Path) -> String {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        canonical.to_string_lossy().into_owned()
    }

    #[test]
    fn native_answers_every_question_and_failure_as_the_former_adapter_did() {
        use std::os::unix::fs::PermissionsExt;
        let mut fixtures: Vec<(&str, Scratch)> = vec![
            ("plain", fixture("r44d_plain", None, &[])),
            (
                "active_valid",
                fixture("r44d_valid", Some(b"camp-x\n"), &["camp-x"]),
            ),
            (
                "active_bootstrap",
                fixture("r44d_boot", Some(b"_bootstrap"), &["_bootstrap"]),
            ),
            (
                "active_missing_dir",
                fixture("r44d_gone", Some(b"gone\n"), &[]),
            ),
            ("active_empty", fixture("r44d_empty", Some(b""), &[])),
            (
                "active_whitespace_crlf",
                fixture("r44d_crlf", Some(b"  camp-x \r\n"), &["camp-x"]),
            ),
            (
                "active_invalid_utf8",
                fixture("r44d_utf8", Some(&[0xff, 0xfe, 0x0a]), &[]),
            ),
            (
                "active_dir_named_by_pointer_with_slash",
                fixture("r44d_slash", Some(b"a/b\n"), &["a/b"]),
            ),
        ];
        let unreadable = fixture("r44d_mode0", Some(b"camp-x\n"), &["camp-x"]);
        if !is_root() {
            std::fs::set_permissions(
                unreadable.0.join("campaigns/ACTIVE"),
                std::fs::Permissions::from_mode(0o000),
            )
            .unwrap();
            fixtures.push(("active_mode000", unreadable));
        }
        // the module's root is where the owner path resolves: a repo reached through a symlink, and an owner linked into
        // another checkout whose ACTIVE pointer differs from the caller's
        let real = fixture("r44d_real", Some(b"camp-x\n"), &["camp-x"]);
        let link = Scratch::new("r44d_linkparent");
        let alias = link.0.join("alias");
        std::os::unix::fs::symlink(&real.0, &alias).unwrap();
        let other = fixture("r44d_other", Some(b"camp-target\n"), &["camp-target"]);
        let caller = fixture("r44d_caller", Some(b"camp-caller\n"), &["camp-caller"]);
        // the module path the owner is read through (`campaign_init.py` beside the launcher) is a symlink into the other root
        let module = caller
            .0
            .join(".claude/skills/terraforming_node/scripts/campaign_init.sh");
        let _ = std::fs::remove_file(&module);
        std::os::unix::fs::symlink(other.0.join(OWNER_REL), &module).unwrap();
        let mut rows: Vec<(String, Vec<String>)> = Vec::new();
        for (label, scratch) in &fixtures {
            let roots = vec![
                root_text(&scratch.0),
                scratch.0.to_string_lossy().into_owned(),
            ];
            rows.push((
                label.to_string(),
                observe(&ConfiguredCampaignOwner::new(), &scratch.0, &roots),
            ));
        }
        let alias_roots = vec![
            root_text(&real.0),
            alias.to_string_lossy().into_owned(),
            real.0.to_string_lossy().into_owned(),
        ];
        rows.push((
            "repo_symlink".into(),
            observe(&ConfiguredCampaignOwner::new(), &alias, &alias_roots),
        ));
        let caller_roots = vec![
            root_text(&other.0),
            root_text(&caller.0),
            other.0.to_string_lossy().into_owned(),
            caller.0.to_string_lossy().into_owned(),
        ];
        rows.push((
            "owner_symlink_to_other_root".into(),
            observe(&ConfiguredCampaignOwner::new(), &caller.0, &caller_roots),
        ));
        let rendered: String = rows
            .iter()
            .map(|(label, seen)| {
                let mut row = Record::Object(Vec::new());
                row.set("fixture", record_text(label));
                row.set(
                    "answers",
                    Record::Array(seen.iter().map(|line| record_text(line)).collect()),
                );
                spelled(&row) + "\n"
            })
            .collect();
        let golden = data_path("repeat_axis/r44_native_goldens.jsonl");
        if std::env::var_os("REPEAT_AXIS_WRITE_GOLDENS").is_some_and(|value| value == "1") {
            std::fs::write(&golden, &rendered).unwrap();
        }
        let expected = std::fs::read_to_string(&golden).expect("the recorded goldens");
        // the mode-000 fixture is skipped as root; compare the rows both runs have
        let expected: Vec<&str> = expected
            .lines()
            .filter(|line| !is_root() || !line.contains("\"active_mode000\""))
            .collect();
        let actual: Vec<&str> = rendered.lines().collect();
        assert_eq!(actual, expected);
        assert!(actual.len() >= 10);
    }
}
