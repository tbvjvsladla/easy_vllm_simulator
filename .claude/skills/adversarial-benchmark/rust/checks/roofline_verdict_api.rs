//! The `verdict_rule` API (`rubric_candidate`, `build_verdict`, the `_validate_cli` facade) through the
//! `evaluate-jsonl` transport, against values the ORIGINAL produced.
//!
//! `api_root.jsonl` is the root's frozen set of 348 observations (unchanged copy); `api_extra.jsonl` holds 2 299 more
//! observations captured from the original for odd types, huge integers, non-finite numbers, authority and spec
//! provenance, physical-limit and balance gates, malformed option objects and message text with lone surrogates.
//! Each row is `{id, operation, ..., expected}`; the answer must equal `{id, ...expected}` including value types,
//! key order, NaN and exception type and message.

#[path = "common.rs"]
mod common;

use agent_runtime_support::json::wire::{Format, Record, Text};
use common::{wire_lines, wire_record, wire_same};
use std::io::Write;
use std::process::{Command, Stdio};

const VERDICT_RULE: &str = env!("CARGO_BIN_EXE_verdict_rule");

fn without_expected(row: &Record) -> Record {
    Record::Object(
        row.members()
            .iter()
            .filter(|(key, _)| key.as_str() != Some("expected"))
            .cloned()
            .collect(),
    )
}

fn expected_answer(row: &Record) -> Record {
    let Some(Record::Object(expected)) = row.get("expected") else {
        panic!("expected object");
    };
    let mut fields = vec![(
        Text::from("id".to_owned()),
        row.get("id").expect("id").clone(),
    )];
    for (key, value) in expected {
        if key.as_str() == Some("id") {
            fields[0].1 = value.clone();
        } else {
            fields.push((key.clone(), value.clone()));
        }
    }
    Record::Object(fields)
}

fn check(file: &str, at_least: usize) {
    let rows = wire_lines(file);
    assert!(
        rows.len() >= at_least,
        "{file}: case set shrank to {}",
        rows.len()
    );
    let payload: String = rows
        .iter()
        .map(|row| {
            without_expected(row)
                .encode_text(Format::Ascii)
                .expect("dump")
                .into_utf8()
                .expect("ASCII")
                + "\n"
        })
        .collect();
    let mut child = Command::new(VERDICT_RULE)
        .arg("evaluate-jsonl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(payload.as_bytes())
        .expect("write");
    let output = child.wait_with_output().expect("wait");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let answers: Vec<Record> = String::from_utf8(output.stdout)
        .expect("ASCII transport")
        .lines()
        .map(wire_record)
        .collect();
    assert_eq!(answers.len(), rows.len(), "one answer line per row");
    let failures: Vec<String> = rows
        .iter()
        .zip(&answers)
        .filter(|(row, answer)| !wire_same(answer, &expected_answer(row)))
        .map(|(row, answer)| {
            format!(
                "{}: want {} got {}",
                row.get("id").map(Record::repr).unwrap_or_default(),
                expected_answer(row)
                    .repr()
                    .chars()
                    .take(160)
                    .collect::<String>(),
                answer.repr().chars().take(160).collect::<String>()
            )
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} rows differ:\n{}",
        failures.len(),
        rows.len(),
        failures[..failures.len().min(12)].join("\n")
    );
}

#[test]
fn the_roots_frozen_api_observations_hold() {
    check("roofline_verdict/api_root.jsonl", 348);
}

#[test]
fn extra_api_observations_hold() {
    check("roofline_verdict/api_extra.jsonl", 2298);
}

#[test]
fn invalid_verdict_preserves_the_open_measurement_field() {
    let measured = wire_record(
        r#"{"measurement_ok":false,"completed":0,"failed":1,"decode_tps":{"unrecognised":"\ud800"}}"#,
    );
    let roofline = wire_record("{}");
    let opts = wire_record(r#"{"authority":"weak","tolerance":0.15}"#);
    let verdict = sweep_stop::verdict::build_verdict(&measured, &roofline, &opts)
        .expect("invalid verdict record");
    assert_eq!(
        verdict
            .get("verdict")
            .and_then(Record::text)
            .and_then(|text| text.as_str()),
        Some("INVALID")
    );
    assert_eq!(
        verdict.get("measured_decode_tps"),
        measured.get("decode_tps")
    );
    assert!(verdict
        .get("reason")
        .and_then(Record::text)
        .and_then(|text| text.as_str())
        .is_some());
}

#[test]
fn unknown_operations_and_malformed_lines_are_reported_per_line() {
    let mut child = Command::new(VERDICT_RULE)
        .arg("evaluate-jsonl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"{\"id\": \"a\", \"operation\": \"nope\"}\nnot json\n\n{\"id\": \"b\", \"operation\": \"rubric_candidate\", \"raw\": 2}\n")
        .expect("write");
    let output = child.wait_with_output().expect("wait");
    let lines: Vec<Record> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(wire_record)
        .collect();
    assert_eq!(
        lines.len(),
        3,
        "blank lines are skipped, every other line is answered"
    );
    let kind = |value: &Record| value.get("kind").map(Record::repr);
    assert_eq!(kind(&lines[0]).as_deref(), Some("'exception'"));
    assert_eq!(kind(&lines[1]).as_deref(), Some("'exception'"));
    assert_eq!(kind(&lines[2]).as_deref(), Some("'value'"));
}
