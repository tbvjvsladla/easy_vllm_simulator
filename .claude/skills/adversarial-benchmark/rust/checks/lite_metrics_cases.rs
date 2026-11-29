//! The 132 API operations, 306 further odd-input operations and 18 command-line runs captured from the original `lite_metrics.py` (head
//! `831068cb5777798cc8209374ecb42e0657d671a4`), replayed against this crate.
//!
//! API rows are `{id, operation, arguments, expected}`; the engine inputs are unit fixtures under
//! `checks/data/lite_metrics/inputs` (`@INPUTS@` in a row stands for that directory), not measurements. CLI cases
//! stage a complete before-tree, run the program with `COLUMNS=80` and compare exit status, stdout, stderr and the
//! complete after-tree (`@ROOT@` stands for the staged directory). The original builds `engine` from a set union,
//! so the order of its five keys differs between processes: that one object is compared unordered (also in
//! `--json` output); every other field, the table text and the formatting are compared in order and exactly.
//! A traceback is compared by what precedes it and its final `Class: message` line (frames are not reproduced).

#[path = "common.rs"]
mod common;

use common::{command, data_path, wire_file, wire_integer, wire_record, wire_same};
use std::path::{Path, PathBuf};
use sweep_stop::lite_metrics_api_cli::evaluate_operation;
use agent_runtime_support::json::wire::{self, Format, Record};
use sweep_stop::json_stream::render_indented;

fn inputs_dir() -> String {
    data_path("lite_metrics/inputs")
        .to_str()
        .expect("UTF-8 path")
        .to_string()
}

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

fn string(value: &str) -> Record {
    Record::String(value.to_owned().into())
}

fn text(value: &Record) -> String {
    match value {
        Record::String(text) => text.as_str().expect("UTF-8 text").to_owned(),
        other => panic!("not a string: {}", other.repr()),
    }
}

/// `value` with the five-key `engine` object put in key order (the only unordered object of the contract).
fn engine_sorted(mut value: Record) -> Record {
    if let Some(Record::Object(mut engine)) = value.get("engine").cloned() {
        engine.sort_by(|(left, _), (right, _)| left.code_points().cmp(right.code_points()));
        value.set("engine", Record::Object(engine));
    }
    value
}

/// The 132 frozen rows of the root contract.
#[test]
fn api_rows_equal_the_original() {
    check_api_rows("lite_metrics/api.jsonl", 132);
}

/// 306 further rows captured from the same original for odd operand types and values (`checks/data/lite_metrics`:
/// `odd_cases.jsonl`, written by the worker's capture script, not part of the root's frozen set): numeric text,
/// huge and negative integers, `NaN`/`inf`/`-0.0`, descriptors and non-path file arguments, engine logs with CRLF,
/// Unicode digits and invalid UTF-8, compensated float sums, exact integer division, and every wrong-type
/// exception those operations raise.
#[test]
fn odd_api_rows_equal_the_original() {
    check_api_rows("lite_metrics/odd_cases.jsonl", 306);
}

fn check_api_rows(file: &str, expected_rows: usize) {
    let source = std::fs::read_to_string(data_path(file)).expect("api rows");
    let rows: Vec<&str> = source.lines().collect();
    assert_eq!(rows.len(), expected_rows, "{file} row count");
    let inputs = inputs_dir();
    let mut mismatches = Vec::new();
    for line in rows {
        let row = wire_record(&line.replace("@INPUTS@", &inputs));
        if !matches!(row, Record::Object(_)) {
            panic!("row is not an object")
        };
        let (id, operation) = (text(get(&row, "id")), text(get(&row, "operation")));
        let arguments = get(&row, "arguments");
        if !matches!(arguments, Record::Object(_)) {
            panic!("arguments are not an object")
        };
        let mut actual = Record::Object(Vec::new());
        match evaluate_operation(&operation, arguments) {
            Ok(value) => {
                actual.set("kind", string("value"));
                actual.set("value", value);
            }
            Err(failure) => {
                actual.set("kind", string("exception"));
                actual.set("type", string(failure.class));
                actual.set("message", Record::String(wire::Text::from_code_points(failure.message.code_points().to_vec())));
            }
        }
        // The wire is JSON text; tuples are lists there.
        let wire = actual.encode(Format::Ascii).expect("serialisable").to_utf8().expect("ASCII");
        let mut actual = wire_record(&wire);
        let mut expected = get(&row, "expected").clone();
        if operation == "build" {
            let (a, e) = (&mut actual, &mut expected);
            if !matches!(a, Record::Object(_)) || !matches!(e, Record::Object(_)) {
                panic!()
            };
            if let (Some(value), Some(want)) = (a.get("value").cloned(), e.get("value").cloned()) {
                a.set("value", engine_sorted(value));
                e.set("value", engine_sorted(want));
            }
        }
        if !wire_same(&actual, &expected) {
            mismatches.push(format!(
                "{id} {operation}: {} != {}",
                actual.repr(),
                expected.repr()
            ));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

struct Tree(Vec<(String, Option<Vec<u8>>)>);

fn snapshot(root: &Path) -> Tree {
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
    Tree(out)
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

fn expected_tree(tree: &Record) -> Tree {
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
                _ => Some(base64_decode(&text(get(node, "bytes_base64")))),
            };
            (name.as_str().expect("name").to_owned(), bytes)
        })
        .collect();
    out.sort();
    Tree(out)
}

fn last_line(bytes: &[u8]) -> Vec<u8> {
    bytes
        .split(|&byte| byte == b'\n')
        .rfind(|line| !line.iter().all(u8::is_ascii_whitespace))
        .unwrap_or_default()
        .to_vec()
}

const TRACEBACK: &[u8] = b"Traceback (most recent call last):\n";

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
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

/// `--json` output: same fields in order, `engine` unordered, and the canonical `indent=2` formatting.
fn json_stdout_equal(actual: &[u8], expected: &[u8]) -> bool {
    let parse = |bytes: &[u8]| {
        std::str::from_utf8(bytes)
            .ok()
            .and_then(|text| wire::from_str(text).ok())
            .map(|document| Record::decode(document.root()))
    };
    let (Some(a), Some(e)) = (parse(actual), parse(expected)) else {
        return false;
    };
    let canonical = |value: &Record| {
        let mut text = render_indented(value, 2)
            .expect("pretty")
            .to_utf8()
            .expect("UTF-8");
        text.push('\n');
        text.into_bytes()
    };
    if canonical(&a) != actual || canonical(&e) != expected {
        return false;
    }
    wire_same(&engine_sorted(a), &engine_sorted(e))
}

#[test]
fn cli_cases_equal_the_original() {
    let cases = match wire_file(&data_path("lite_metrics/cli_cases.json")) {
        Record::Array(cases) => cases,
        other => panic!("cases are not a list: {}", other.type_name()),
    };
    assert_eq!(cases.len(), 18, "the frozen contract has 18 CLI cases");
    let bin = env!("CARGO_BIN_EXE_lite_metrics");
    let mut mismatches = Vec::new();
    for case in &cases {
        let case = case;
        if !matches!(case, Record::Object(_)) {
            panic!("case")
        };
        let id = text(get(case, "id"));
        let root =
            std::env::temp_dir().join(format!("lite_metrics_case_{}_{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("scratch");
        let root_text = root.to_str().expect("UTF-8 path").to_string();
        let before = get(case, "before");
        if !matches!(before, Record::Object(_)) {
            panic!("before")
        };
        for (name, node) in before.members() {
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
        let Record::Array(argv) = get(case, "argv") else {
            panic!("argv")
        };
        let argv: Vec<String> = argv
            .iter()
            .map(|arg| text(arg).replace("@ROOT@", &root_text))
            .collect();
        let output = command(bin, Some("80"), &argv)
            .current_dir(&root)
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
        let json_run = argv.iter().any(|arg| arg == "--json") && output.status.code() == Some(0);
        let stdout_ok = if json_run {
            json_stdout_equal(&stdout, &want_stdout)
        } else {
            stdout == want_stdout
        };
        let checks = [
            (
                "exit",
                output.status.code()
                    == wire_integer(get(case, "exit_code")).and_then(|number| number.parse().ok()),
            ),
            ("stdout", stdout_ok),
            ("stderr", stderr_equal(&stderr, &want_stderr)),
            ("tree", snapshot(&root).0 == expected_tree(after).0),
        ];
        for (name, ok) in checks {
            if !ok {
                mismatches.push(format!("{id}: {name}"));
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
