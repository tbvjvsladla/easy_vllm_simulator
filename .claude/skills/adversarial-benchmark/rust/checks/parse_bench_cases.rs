//! The `parse_bench` binary against the ORIGINAL program's captured behaviour.
//!
//! `data/parse_bench/cases.jsonl` holds 623 cases: the 221 of the externally captured, immutable root reference
//! (`source: root-reference-v1`) and 402 more counterexamples captured from the original by the worker
//! (`source: worker-extra`) where the root cases do not pin interpreter behaviour. Each case recreates its input
//! files in a package-local scratch directory, runs the binary with the recorded argv and compares exit status,
//! stdout bytes and stderr. Uncaught Python exceptions end in a traceback whose frames are source-language
//! specific: for those, stderr must match before the `Traceback` line and in the final `Class: message` line.
//! Two worker-extra cases exercise the Rust-only words (`self-test`, `native-help`) the original rejects; their
//! expected values are the original's, so they are listed as accepted divergences and asserted separately.

#[path = "common.rs"]
mod common;

use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use common::{command, hex_decode, wire_integer, wire_lines, wire_points, wire_string};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;

const BIN: &str = env!("CARGO_BIN_EXE_parse_bench");
const TRACEBACK: &str = "Traceback (most recent call last):\n";
const RUST_ONLY: [&str; 2] = ["x0400-cli-native-word", "x0402-cli-native-help"];

struct Case {
    id: String,
    source: String,
    files: BTreeMap<String, Vec<u8>>,
    argv: Vec<String>,
    exit_code: i32,
    stdout: Text<'static>,
    stderr: Text<'static>,
}

/// Replaces every `{DIR}` placeholder by the scratch directory.
fn expand(text: &Text<'_>, dir: &str) -> Vec<u8> {
    let placeholder: Vec<u32> = "{DIR}".chars().map(u32::from).collect();
    let points = text.code_points().collect::<Vec<_>>();
    let mut out = Vec::with_capacity(points.len());
    let mut at = 0;
    while at < points.len() {
        if points[at..].starts_with(&placeholder) {
            out.extend(dir.chars().map(u32::from));
            at += placeholder.len();
        } else {
            out.push(points[at]);
            at += 1;
        }
    }
    Text::from_code_points(out)
        .to_os_bytes()
        .expect("encodable fixture bytes")
        .into_owned()
}

fn cases() -> Vec<Case> {
    wire_lines("parse_bench/cases.jsonl")
        .into_iter()
        .map(|record| {
            let files = match record.get("files") {
                Some(Record::Object(map)) => map
                    .iter()
                    .map(|(name, hex)| {
                        (
                            name.as_str().unwrap().to_owned(),
                            hex_decode(&wire_string(Some(hex))),
                        )
                    })
                    .collect(),
                other => panic!("files must be an object, got {other:?}"),
            };
            let argv = match record.get("argv") {
                Some(Record::Array(list)) => list.iter().map(|a| wire_string(Some(a))).collect(),
                other => panic!("argv must be a list, got {other:?}"),
            };
            Case {
                id: wire_string(record.get("id")),
                source: wire_string(record.get("source")),
                files,
                argv,
                exit_code: record
                    .get("exit_code")
                    .and_then(wire_integer)
                    .unwrap()
                    .parse()
                    .unwrap(),
                stdout: wire_points(record.get("stdout")),
                stderr: wire_points(record.get("stderr")),
            }
        })
        .collect()
}

fn scratch_dir(id: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("parse_bench_cases")
        .join(id);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

/// Text before the traceback and the final line of it (`None` when the program did not die on an exception).
fn split_traceback_bytes(stderr: &[u8]) -> (&[u8], Option<&[u8]>) {
    let marker = TRACEBACK.as_bytes();
    let Some(at) = stderr
        .windows(marker.len())
        .position(|chunk| chunk == marker)
    else {
        return (stderr, None);
    };
    let tail = &stderr[at + marker.len()..];
    let last = tail
        .rsplit(|&byte| byte == b'\n')
        .find(|line| !line.is_empty());
    (&stderr[..at], last)
}

struct Observed {
    exit_code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    scratch: String,
}

fn run_case(case: &Case) -> Observed {
    let dir = scratch_dir(&case.id);
    for (name, bytes) in &case.files {
        std::fs::write(dir.join(name), bytes).expect("write input");
    }
    let dir_text = dir.to_str().expect("UTF-8 scratch path").to_string();
    let argv: Vec<String> = case
        .argv
        .iter()
        .map(|a| a.replace("{DIR}", &dir_text))
        .collect();
    let output = command(BIN, None, &argv)
        .stdin(Stdio::null())
        .output()
        .expect("run parse_bench");
    let _ = std::fs::remove_dir_all(&dir);
    Observed {
        exit_code: output.status.code(),
        stdout: output.stdout,
        stderr: output.stderr,
        scratch: dir_text,
    }
}

fn differences(case: &Case, seen: &Observed) -> Vec<&'static str> {
    let mut problems = Vec::new();
    if seen.exit_code != Some(case.exit_code) {
        problems.push("exit_code");
    }
    if seen.stdout != expand(&case.stdout, &seen.scratch) {
        problems.push("stdout");
    }
    let (want, got) = (expand(&case.stderr, &seen.scratch), &seen.stderr);
    // Tracebacks carry source-language frames; everything else must be identical.
    if split_traceback_bytes(&want) != split_traceback_bytes(got) {
        problems.push("stderr");
    }
    problems
}

#[test]
fn every_captured_case_matches_the_original() {
    let all = cases();
    assert_eq!(
        all.iter()
            .filter(|c| c.source == "root-reference-v1")
            .count(),
        221,
        "the root reference shrank"
    );
    assert!(all.len() >= 623, "case set shrank: {}", all.len());
    let mut failures = Vec::new();
    let mut compared = 0;
    for case in &all {
        if RUST_ONLY.contains(&case.id.as_str()) {
            continue;
        }
        compared += 1;
        let problems = differences(case, &run_case(case));
        if !problems.is_empty() {
            failures.push(format!(
                "{} ({}): {}",
                case.id,
                case.source,
                problems.join(", ")
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {compared} cases differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn rust_only_words_are_the_documented_divergence() {
    for case in cases()
        .iter()
        .filter(|c| RUST_ONLY.contains(&c.id.as_str()))
    {
        let seen = run_case(case);
        let original_stderr = case.stderr.as_str().unwrap();
        assert_eq!(
            case.exit_code, 2,
            "the original rejects the positional word"
        );
        assert!(original_stderr.contains("the following arguments are required: --bench-json"));
        assert_eq!(seen.exit_code, Some(0), "{}", case.id);
        assert!(seen.stderr.is_empty(), "{}", case.id);
        let first_line = if case.argv == ["self-test"] {
            "[parse_bench self-test] PASS"
        } else {
            "parse_bench Rust-only commands"
        };
        let stdout = std::str::from_utf8(&seen.stdout).unwrap();
        assert!(stdout.starts_with(first_line), "{}: {stdout}", case.id);
    }
}

#[test]
fn self_test_identifies_itself_and_is_not_a_measurement() {
    let output = command(BIN, None, &["self-test".to_string()])
        .stdin(Stdio::null())
        .output()
        .expect("run");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(0), "{stdout}");
    assert!(
        stdout
            .lines()
            .all(|line| line.starts_with("[parse_bench self-test]")),
        "{stdout}"
    );
    assert!(
        stdout.trim_end().ends_with("서빙 측정 증거가 아니다)"),
        "{stdout}"
    );
    assert!(
        !stdout.contains("\"decode_tps\"") && !stdout.lines().any(|line| line.starts_with('{')),
        "no measurement object is printed"
    );
}
