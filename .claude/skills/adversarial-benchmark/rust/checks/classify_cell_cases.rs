//! The frozen originals of `classify_cell.py` (head `831068cb5777798cc8209374ecb42e0657d671a4`) replayed against this
//! crate: the 121 pure API rows, the 45 owner/record/FS rows with the 8 durable-record trees, the 20 command-line
//! cases (17 + 3 valid bench-mode runs) with complete before/after trees, and the original's own `--self-test`
//! transcript. Data lives in `checks/data/classify_cell` (`@REF@` in a row is the staged reference tree, `@ROOT@` the
//! staged case directory).
//!
//! The rows that ask the owners (`node_identity.sh` run for real, the node-role contract through the native
//! `role-contract` library after the owner-file lookup) need the installed owners: `CLASSIFY_CELL_SCRIPTS_DIR` (the
//! scripts directory the original found from its own file), or the scripts from the Cargo checkout.
//!
//! Row selection (checks only, for a narrow delta run): `CLASSIFY_CELL_ONLY_ROWS` (comma-separated owner/pure row ids)
//! and `CLASSIFY_CELL_ONLY_CLI` (comma-separated command-line case ids) restrict the replay to those ids; unset means
//! every row, as before. A restricted run says so in the assertion text and never skips a named row.
//!
//! A traceback is compared by what precedes it and its final `Class: message` line (frames are not reproduced).

#[path = "common.rs"]
mod common;
mod fixture_inputs;

use common::{command, data_path, wire_file, wire_integer, wire_record, wire_same};
use std::path::{Path, PathBuf};
use sweep_stop::classify_cell::Diagnostics;
use sweep_stop::classify_cell_api_cli::evaluate_operation;
use sweep_stop::classify_cell_owner::{Owners, SCRIPTS_DIR_ENV};
use agent_runtime_support::json::wire::{Format, Record, Text};

fn base64_decode(text: &str) -> Vec<u8> {
    let value = |byte: u8| match byte {
        b'A'..=b'Z' => byte - b'A',
        b'a'..=b'z' => byte - b'a' + 26,
        b'0'..=b'9' => byte - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        other => panic!("not base64: {other}"),
    };
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in text.bytes().take_while(|&byte| byte != b'=') {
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

fn get<'a>(map: &'a Record, key: &str) -> &'a Record {
    map.get(key)
        .unwrap_or_else(|| panic!("record has no {key}"))
}

fn ascii(value: &Record) -> String {
    value.encode(Format::Ascii).expect("serialisable").to_utf8().expect("ASCII")
}

fn string(value: &str) -> Record {
    Record::String(value.to_owned().into())
}

fn text(value: &Record) -> String {
    match value {
        Record::String(text) => text.as_str().expect("UTF-8 text").to_owned(),
        other => panic!("not a string: {}", other.repr()),
    }
}

fn replace_bytes(haystack: &[u8], needle: &[u8], with: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut at = 0;
    while at < haystack.len() {
        if haystack[at..].starts_with(needle) {
            out.extend_from_slice(with);
            at += needle.len();
        } else {
            out.push(haystack[at]);
            at += 1;
        }
    }
    out
}

fn scripts_dir() -> PathBuf {
    fixture_inputs::required_path(
        SCRIPTS_DIR_ENV,
        std::env::var_os(SCRIPTS_DIR_ENV),
        "../scripts",
        Path::is_dir,
    )
}

/// Use the same installed scripts for the in-process owner and the executable replays.
fn installed_owners() -> Owners {
    let scripts = scripts_dir();
    let owners = Owners::new(Some(agent_runtime_support::text::CodePointString::from_surrogateescape(
        scripts.as_os_str().as_encoded_bytes(),
    )));
    assert!(owners.node_identity_resolver().expect("owner lookup").is_some(),
        "NOT_RUN: no node identity owner for {}", scripts.display());
    owners
}

/// The ids a restricted run replays (`None`: every row).
fn only(variable: &str) -> Option<Vec<String>> {
    std::env::var(variable)
        .ok()
        .filter(|ids| !ids.is_empty())
        .map(|ids| {
            ids.split(',')
                .map(|id| id.trim().to_string())
                .collect::<Vec<String>>()
        })
}

fn scratch(label: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("classify_cell_cases")
        .join(format!("{}_{label}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

/// A directory tree as `(relative path, None for a directory | Some(bytes))`, sorted, with the root's path replaced.
fn snapshot(root: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    fn walk(root: &Path, directory: &Path, out: &mut Vec<(String, Option<Vec<u8>>)>) {
        let mut names: Vec<PathBuf> = std::fs::read_dir(directory)
            .expect("list")
            .map(|entry| entry.expect("entry").path())
            .collect();
        names.sort();
        for path in names {
            let relative = path
                .strip_prefix(root)
                .expect("inside")
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                out.push((relative, None));
                walk(root, &path, out);
            } else {
                let bytes = std::fs::read(&path).expect("read");
                let normalised =
                    replace_bytes(&bytes, root.to_str().expect("UTF-8").as_bytes(), b"@ROOT@");
                out.push((relative, Some(normalised)));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// A tree description `{name: {kind, bytes_base64}}` as a sorted list.
fn described_tree(tree: &Record) -> Vec<(String, Option<Vec<u8>>)> {
    let mut out: Vec<(String, Option<Vec<u8>>)> = tree
        .members()
        .iter()
        .map(|(name, node)| {
            let node = node;
        if !matches!(node, Record::Object(_)) {
                panic!("node")
            };
            let bytes = match text(get(node, "kind")).as_str() {
                "directory" => None,
                "file" => Some(base64_decode(&text(get(node, "bytes_base64")))),
                other => panic!("unsupported node kind {other}"),
            };
            (name.as_str().expect("name").to_owned(), bytes)
        })
        .collect();
    out.sort();
    out
}

fn stage_tree(root: &Path, tree: &Record) {
    std::fs::create_dir_all(root).expect("directory");
    let root_text = root.to_str().expect("UTF-8 path").to_string();
    for (name, node) in tree.members().iter() {
        let node = node;
        if !matches!(node, Record::Object(_)) {
            panic!("node")
        };
        let path = root.join(name.as_str().expect("name"));
        if text(get(node, "kind")) == "directory" {
            std::fs::create_dir_all(&path).expect("directory");
        } else {
            let bytes = replace_bytes(
                &base64_decode(&text(get(node, "bytes_base64"))),
                b"@ROOT@",
                root_text.as_bytes(),
            );
            std::fs::create_dir_all(path.parent().expect("parent")).expect("parent");
            std::fs::write(&path, bytes).expect("stage file");
        }
    }
}

fn evaluate_rows(
    file: &str,
    owners: &Owners,
    reference: Option<&str>,
) -> Vec<(String, Record, bool)> {
    let source = std::fs::read_to_string(data_path(file)).expect("api rows");
    let mut results = Vec::new();
    for line in source.lines() {
        let line = match reference {
            Some(root) => line.replace("@REF@", &root.replace('\\', "\\\\")),
            None => line.to_string(),
        };
        let row = wire_record(&line);
        if !matches!(row, Record::Object(_)) {
            panic!("row is not an object")
        };
        let (id, operation) = (text(get(&row, "id")), text(get(&row, "operation")));
        if only("CLASSIFY_CELL_ONLY_ROWS").is_some_and(|ids| !ids.contains(&id)) {
            continue;
        }
        let arguments = get(&row, "arguments").clone();
        if !matches!(arguments, Record::Object(_)) {
            panic!("arguments are not an object")
        };
        let mut diagnostics = Diagnostics::default();
        let mut actual = Record::Object(Vec::new());
        match evaluate_operation(&operation, &arguments, owners, &mut diagnostics) {
            Ok(value) => {
                actual.set("kind", string("value"));
                actual.set("value", value);
            }
            Err(failure) => {
                actual.set("kind", string("exception"));
                actual.set("type", string(failure.class));
                actual.set("message", Record::String(Text::from_code_points(failure.message.code_points().to_vec())));
            }
        }
        // The wire is JSON text; tuples are lists there.
        let wire = ascii(&actual);
        let actual = wire_record(&wire);
        let expected = get(&row, "expected").clone();
        let quiet = diagnostics.stderr.is_empty();
        let actual = actual;
        if !matches!(actual, Record::Object(_)) {
            panic!()
        };
        let mut compare = Record::Object(Vec::new());
        compare.set("id", string(&id));
        for (key, value) in actual.members().iter() {
            compare.set(&key.as_str().expect("key"), value.clone());
        }
        let mut want = Record::Object(Vec::new());
        want.set("id", string(&id));
        let expected = expected;
        if !matches!(expected, Record::Object(_)) {
            panic!()
        };
        for (key, value) in expected.members().iter() {
            want.set(&key.as_str().expect("key"), value.clone());
        }
        results.push((
            format!("{id} {operation}"),
            compare.clone(),
            wire_same(&compare, &want) && quiet,
        ));
    }
    results
}

/// The 121 frozen rows of the pure functions (`classify`, `declared_lite_record`, `bench_mode_kind`,
/// `events_scan_summary`): complete values and the exceptions of the original, nothing from the owners.
#[test]
fn pure_rows_equal_the_original() {
    let owners = Owners::new(None);
    let results = evaluate_rows("classify_cell/pure_api.jsonl", &owners, None);
    assert_eq!(results.len(), 121, "the frozen contract has 121 pure rows");
    let failed: Vec<String> = results
        .iter()
        .filter(|(_, _, passed)| !passed)
        .map(|(label, actual, _)| format!("{label}: {}", actual.repr()))
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The 45 rows that read manifests, events and records (asking the real owners) and the two record writers, with the
/// complete trees of the eight durable-record directories before and after.
#[test]
fn owner_rows_and_records_equal_the_original() {
    let owners = installed_owners();
    let data = wire_file(&data_path("classify_cell/owner_trees.json"));
    let data = data;
        if !matches!(data, Record::Object(_)) {
        panic!("owner_trees.json is not an object")
    };
    let reference = scratch("owner");
    let owner_tree = get(&data, "owner_tree");
        if !matches!(owner_tree, Record::Object(_)) {
        panic!("owner_tree")
    };
    stage_tree(&reference.join("owner-tree"), owner_tree);
    let Record::Array(records) = get(&data, "records") else {
        panic!("records")
    };
    for record in records {
        let record = record;
        if !matches!(record, Record::Object(_)) {
            panic!("record")
        };
        let before = get(record, "before");
        if !matches!(before, Record::Object(_)) {
            panic!("before")
        };
        stage_tree(&reference.join(text(get(record, "dir"))), before);
    }
    let tree_before = snapshot(&reference.join("owner-tree"));
    let reference_text = reference.to_str().expect("UTF-8 path").to_string();
    let results = evaluate_rows(
        "classify_cell/owner_api.jsonl",
        &owners,
        Some(&reference_text),
    );
    let restricted = only("CLASSIFY_CELL_ONLY_ROWS");
    assert_eq!(
        results.len(),
        restricted.as_ref().map_or(45, Vec::len),
        "the frozen contract has 45 owner rows (a restricted run: exactly the named ones)"
    );
    let mut failed: Vec<String> = results
        .iter()
        .filter(|(_, _, passed)| !passed)
        .map(|(label, actual, _)| format!("{label}: {}", actual.repr()))
        .collect();
    assert_eq!(
        snapshot(&reference.join("owner-tree")),
        tree_before,
        "the planning and scanning rows must not change the repository tree"
    );
    // the durable-record trees belong to the record-writing rows: a restricted run of other rows leaves them untouched
    for record in records.iter().filter(|_| restricted.is_none()) {
        let record = record;
        if !matches!(record, Record::Object(_)) {
            panic!()
        };
        let after = get(record, "after");
        if !matches!(after, Record::Object(_)) {
            panic!("after")
        };
        let directory = reference.join(text(get(record, "dir")));
        if snapshot(&directory) != described_tree(after) {
            failed.push(format!(
                "{}: the tree of {} differs from the original",
                text(get(record, "id")),
                text(get(record, "dir"))
            ));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

const TRACEBACK: &[u8] = b"Traceback (most recent call last):\n";

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn last_line(bytes: &[u8]) -> Vec<u8> {
    bytes
        .split(|&byte| byte == b'\n')
        .rfind(|line| !line.iter().all(u8::is_ascii_whitespace))
        .unwrap_or_default()
        .to_vec()
}

fn stderr_equal(actual: &[u8], expected: &[u8]) -> bool {
    match find(expected, TRACEBACK) {
        Some(at) => {
            find(actual, TRACEBACK) == Some(at)
                && actual[..at] == expected[..at]
                && last_line(actual) == last_line(expected)
        }
        None => actual == expected,
    }
}

/// The 17 frozen command-line runs and the 3 valid bench-mode runs: exit status, stdout, stderr and the complete
/// after-tree of the staged directory (the program runs with `COLUMNS=80`).
#[test]
fn cli_cases_equal_the_original() {
    let _ = installed_owners();
    let scripts = scripts_dir();
    let cases = match wire_file(&data_path("classify_cell/cli_cases.json")) {
        Record::Array(cases) => cases,
        other => panic!("cases are not a list: {}", other.type_name()),
    };
    assert_eq!(cases.len(), 20, "the frozen contract has 17 + 3 CLI cases");
    let restricted = only("CLASSIFY_CELL_ONLY_CLI");
    let mut replayed = 0usize;
    let bin = env!("CARGO_BIN_EXE_classify_cell");
    let mut mismatches = Vec::new();
    for case in &cases {
        let case = case;
        if !matches!(case, Record::Object(_)) {
            panic!("case")
        };
        let id = text(get(case, "id"));
        if restricted.as_ref().is_some_and(|ids| !ids.contains(&id)) {
            continue;
        }
        replayed += 1;
        let root = scratch(&format!("cli_{id}"));
        let root_text = root.to_str().expect("UTF-8 path").to_string();
        let before = get(case, "before");
        if !matches!(before, Record::Object(_)) {
            panic!("before")
        };
        stage_tree(&root, before);
        let Record::Array(argv) = get(case, "argv") else {
            panic!("argv")
        };
        let argv: Vec<String> = argv
            .iter()
            .map(|arg| text(arg).replace("@ROOT@", &root_text))
            .collect();
        let output = command(bin, Some("80"), &argv)
            .current_dir(&root)
            .env(SCRIPTS_DIR_ENV, &scripts)
            .output()
            .expect("run");
        let normalise = |bytes: &[u8]| replace_bytes(bytes, root_text.as_bytes(), b"@ROOT@");
        let (stdout, stderr) = (normalise(&output.stdout), normalise(&output.stderr));
        let want_stdout = text(get(case, "stdout")).into_bytes();
        let want_stderr = text(get(case, "stderr")).into_bytes();
        let after = get(case, "after");
        if !matches!(after, Record::Object(_)) {
            panic!("after")
        };
        let checks = [
            (
                "exit",
                output.status.code()
                    == wire_integer(get(case, "exit_code")).and_then(|number| number.parse().ok()),
            ),
            ("stdout", stdout == want_stdout),
            ("stderr", stderr_equal(&stderr, &want_stderr)),
            ("tree", snapshot(&root) == described_tree(after)),
        ];
        for (what, ok) in checks {
            if !ok {
                mismatches.push(format!("{id}: {what} differs from the original"));
            }
        }
    }
    assert_eq!(
        replayed,
        restricted.as_ref().map_or(20, Vec::len),
        "every named case is replayed"
    );
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

/// The original's `--self-test` transcript, reproduced by the program's own run of its checks against the installed
/// owners: every line, the `OK` summary, status 0, and no `[SKIP]` (the installed tree has `fetch_sub_docs.sh`).
#[test]
fn self_test_transcript_equals_the_original() {
    let _ = installed_owners();
    let bin = env!("CARGO_BIN_EXE_classify_cell");
    let output = command(bin, Some("80"), &["--self-test".to_string()])
        .env(SCRIPTS_DIR_ENV, scripts_dir())
        .output()
        .expect("run");
    let expected =
        std::fs::read(data_path("classify_cell/selftest_original.stdout")).expect("transcript");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("[SKIP]"),
        "a check was skipped"
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&expected)
    );
}

/// Two valid multi-node manifests whose unused metadata (an integer key too large for a float; a self-referencing
/// anchor) once made the provisional role-owner transport refuse them, while the original returns a valid plan
/// (originals recorded by the root's review, `role_transport_cases.json`). The third row is a 5000-digit decimal VALUE:
/// the owner's YAML parser refuses it under the interpreter's fixed integer-string limit (4300 digits), and so does the
/// plan. The native role library runs for real.
#[test]
fn valid_manifests_with_unread_metadata_equal_the_original() {
    let owners = installed_owners();
    let cases = match wire_file(&data_path("classify_cell/role_transport_cases.json")) {
        Record::Array(cases) => cases,
        other => panic!("cases are not a list: {}", other.type_name()),
    };
    assert_eq!(
        cases.len(),
        3,
        "two unread-metadata rows and the inherited-digit-limit row"
    );
    let mut failed = Vec::new();
    for case in &cases {
        let case = case;
        if !matches!(case, Record::Object(_)) {
            panic!("case")
        };
        let id = text(get(case, "id"));
        let root = scratch(&format!("role_{id}"));
        let root_text = root.to_str().expect("UTF-8 path").to_string();
        let manifest = root.join("output/multi/manifest.yaml");
        std::fs::create_dir_all(manifest.parent().expect("parent")).expect("directory");
        std::fs::write(&manifest, text(get(case, "manifest"))).expect("manifest");
        let arguments = get(case, "arguments").clone();
        if !matches!(arguments, Record::Object(_)) {
            panic!("arguments")
        };
        let mut staged = Record::Object(Vec::new());
        for (name, value) in arguments.members().iter() {
            let value = match value {
                Record::String(path) => {
                    string(&path.as_str().expect("text").replace("@ROOT@", &root_text))
                }
                other => other.clone(),
            };
            staged.set(name.as_str().expect("argument name"), value);
        }
        let mut diagnostics = Diagnostics::default();
        let value = evaluate_operation(
            &text(get(case, "operation")),
            &staged,
            &owners,
            &mut diagnostics,
        )
        .unwrap_or_else(|failure| panic!("{id}: {}", failure.line().to_utf8().expect("text")));
        let expected = get(case, "expected");
        if !matches!(expected, Record::Object(_)) {
            panic!("expected")
        };
        let want = ascii(expected).replace("@ROOT@", &root_text.replace('\\', "\\\\"));
        let wanted = wire_record(&want);
        let wanted = wanted;
        if !matches!(wanted, Record::Object(_)) {
            panic!()
        };
        if !wire_same(&value, get(&wanted, "value")) {
            failed.push(format!("{id}: {}", value.repr()));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
