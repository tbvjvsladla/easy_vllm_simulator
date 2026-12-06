//! Replays the 465 externally captured inputs of the original program and compares verdicts and errors.
//!
//! Source of truth: `sweep-reference/{cases,expected}.json` (never modified here) and byte-exact stdout goldens
//! derived from the same expected values.

#[path = "common.rs"]
mod common;

use agent_runtime_support::json::wire::{Format, Record};
use agent_runtime_support::serde_json::Value;
use common::{json_str, oracle_dir, wire_file, wire_integer, wire_lines, wire_record};
use sweep_stop::jsonl::evaluate_lines;
use sweep_stop::{evaluate, parse_utc};

fn reference() -> (Vec<Record>, Vec<Record>) {
    let dir = oracle_dir();
    let list = |name: &str| {
        let Record::Array(items) = wire_file(&dir.join(name)) else {
            panic!("{name} is not a JSON array");
        };
        items
    };
    (list("cases.json"), list("expected.json"))
}

/// The record the original's reference harness stores for one case.
fn library_outcome(case: &Record) -> Record {
    let state = case.get("state").expect("case has state");
    let now = case.get("now_utc").expect("case has now_utc");
    let mut record = Record::Object(Vec::new());
    record.set("id", case.get("id").cloned().expect("case has id"));
    match parse_utc(now, "--now-utc").and_then(|now| evaluate(state, &now)) {
        Ok(evaluation) => {
            record.set("kind", Record::from(Value::from("value")));
            record.set("value", evaluation.to_value());
            record.set(
                "exit_code",
                Record::from(Value::from(evaluation.exit_code())),
            );
        }
        Err(error) => {
            record.set("kind", Record::from(Value::from("exception")));
            record.set("type", Record::from(Value::from(error.python_type())));
            record.set("message", Record::from(Value::from(error.message())));
        }
    }
    record
}

fn kind_counts(outcomes: &[Record]) -> (usize, usize, usize) {
    let mut counts = (0, 0, 0);
    for outcome in outcomes {
        match (
            json_str(outcome.get("kind")),
            outcome.get("type").map(|t| json_str(Some(t))),
        ) {
            ("value", _) => counts.0 += 1,
            (_, Some(kind)) if kind == "StopEvalError" => counts.1 += 1,
            (_, Some(kind)) if kind == "TypeError" => counts.2 += 1,
            other => panic!("unexpected outcome kind {other:?}"),
        }
    }
    counts
}

fn assert_all_equal(label: &str, got: &[Record], want: &[Record]) {
    assert_eq!(got.len(), want.len(), "{label}: case count");
    let mismatches: Vec<String> = got
        .iter()
        .zip(want)
        .filter(|(got, want)| got != want)
        .map(|(got, want)| format!("  got  {}\n  want {}", got.repr(), want.repr()))
        .collect();
    assert!(
        mismatches.is_empty(),
        "{label}: {} of {} cases differ:\n{}",
        mismatches.len(),
        got.len(),
        mismatches.join("\n")
    );
}

#[test]
fn library_matches_every_expected_outcome() {
    let (cases, expected) = reference();
    assert_eq!(cases.len(), 465, "the reference has 465 inputs");
    let got: Vec<Record> = cases.iter().map(library_outcome).collect();
    assert_eq!(
        kind_counts(&expected),
        (370, 93, 2),
        "reference composition"
    );
    assert_eq!(kind_counts(&got), (370, 93, 2), "candidate composition");
    assert_all_equal("library", &got, &expected);
}

#[test]
fn jsonl_transport_matches_every_expected_outcome() {
    let (cases, expected) = reference();
    let input: String = cases
        .iter()
        .map(|case| {
            let mut line = case
                .encode_text(Format::Ascii)
                .unwrap()
                .into_utf8()
                .unwrap();
            line.push('\n');
            line
        })
        .collect();
    let output = evaluate_lines(&input);
    let got: Vec<Record> = output.lines().map(|line| wire_record(line)).collect();
    assert_all_equal("jsonl", &got, &expected);
}

#[test]
fn verdict_json_is_byte_identical_to_python_dumps() {
    let (cases, _) = reference();
    let goldens = wire_lines("pretty_goldens.jsonl");
    assert_eq!(goldens.len(), 370, "one golden per value case");
    let by_id: std::collections::HashMap<&str, &Record> = cases
        .iter()
        .map(|case| (json_str(case.get("id")), case))
        .collect();
    for golden in &goldens {
        let id = json_str(golden.get("id"));
        let case = by_id[id];
        let now = parse_utc(case.get("now_utc").unwrap(), "--now-utc").unwrap();
        let evaluation = evaluate(case.get("state").unwrap(), &now).unwrap();
        let mut rendered = evaluation.render_pretty().unwrap();
        rendered.push_str("\n");
        let rendered = rendered.into_utf8().unwrap();
        assert_eq!(
            rendered,
            json_str(golden.get("stdout")),
            "stdout bytes for {id}"
        );
        let exit_code = golden.get("exit_code").and_then(wire_integer).unwrap();
        assert_eq!(
            exit_code.to_string(),
            evaluation.exit_code().to_string(),
            "exit code for {id}"
        );
    }
}

/// The compiled-in repeat floor must be the schema's own `minimum`, not a copy that can drift.
#[test]
fn repeat_floor_tracks_the_campaign_schema() {
    let root = std::env::var_os("EASY_VLLM_SOURCE_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(4)
                .unwrap()
                .to_path_buf()
        });
    let schema = wire_file(&root.join("campaigns/_template/campaign.schema.json"));
    let minimum = ["definitions", "budgets", "properties", "repeats", "minimum"]
        .iter()
        .try_fold(&schema, |node, key| node.get(key))
        .and_then(wire_integer)
        .expect("schema declares budgets.repeats.minimum");
    assert_eq!(
        minimum.to_string(),
        sweep_stop::FULL_REPEATS_MIN.to_string()
    );
}

#[test]
fn an_unprintable_integer_is_reported_like_python_not_hidden() {
    let digits = "9".repeat(4300);
    let state = format!(
        "{{\"declared_budget\": {{\"max_cells\": 6, \"wall_clock_budget_s\": 3600, \"consecutive_failure_limit\": 3, \"declared_by\": \"a\", \"basis\": \"b\"}}, \"cells_planned\": 0, \"started_utc\": \"2026-09-04T09:00:00Z\", \"cells\": [{{\"cell_key\": \"a\", \"cell_outcome\": \"measured\", \"repetition\": {{\"runs_attempted\": {digits}}}}}, {{\"cell_key\": \"b\", \"cell_outcome\": \"measured\", \"repetition\": {{\"runs_attempted\": {digits}}}}}], \"cells_remaining\": []}}"
    );
    let state = wire_record(&state);
    let now = parse_utc(
        &Record::String("2026-09-04T09:30:00Z".to_owned().into()),
        "--now-utc",
    )
    .unwrap();
    let verdict = evaluate(&state, &now).unwrap();
    assert_eq!(
        verdict.runs_attempted.to_string().len(),
        4301,
        "the sum is computed exactly"
    );
    let error = verdict.render_pretty().unwrap_err();
    assert_eq!(error.class(), "ValueError");
}
