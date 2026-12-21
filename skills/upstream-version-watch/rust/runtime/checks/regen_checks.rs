//! Process contract for the requirements JSONL service.

use std::io::Write;
use std::process::{Command, Stdio};
use upstream_runtime::regen_api::SCHEMA;
use upstream_runtime::tagged::read as loads;
use upstream_runtime::tagged::Argument;

fn member<'a>(value: &'a Argument, key: &str) -> Option<&'a Argument> {
    match value {
        Argument::Dict(members) => members.get(key),
        _ => None,
    }
}

fn text_of(value: &Argument) -> String {
    match value {
        Argument::Str(text) => text.as_str().map(str::to_owned).expect("text"),
        other => panic!("a string was expected: {other:?}"),
    }
}

#[test]
fn the_json_lines_program_answers_one_request_with_one_record_and_nothing_else() {
    let request = format!(
        r#"{{"schema":"{SCHEMA}","id":"one","operation":"regen_requirements.parse_requires","args_dto":["list",[["list",[["str","fastapi"]]],["str","0.34.0"]]],"kwargs_dto":["dict",[]]}}"#
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_upstream_requirements_api"))
        .arg("evaluate-jsonl")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{request}\n").as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1);
    let record = loads(stdout.trim_end()).unwrap();
    assert_eq!(
        member(&record, "kind").map(text_of).as_deref(),
        Some("value")
    );
    assert_eq!(
        member(&record, "schema").map(text_of).as_deref(),
        Some(SCHEMA)
    );
    assert!(
        member(&record, "provenance").is_some_and(|provenance| member(provenance, "source")
            .map(text_of)
            .as_deref()
            == Some("native-declared"))
    );
}
