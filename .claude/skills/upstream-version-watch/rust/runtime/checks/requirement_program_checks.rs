//! Process contracts for the Requirement JSONL program.

use agent_runtime_support::json::wire::Text;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use upstream_runtime::api::render;
use upstream_runtime::tagged::{read_points as loads_text, Argument, ArgumentMap};

const PROGRAM: &str = env!("CARGO_BIN_EXE_upstream_requirement_api");
const OPERATION: &str = "packaging24.requirement_main_projection";

fn dict(value: &Argument) -> &ArgumentMap {
    match value {
        Argument::Dict(map) => map,
        other => panic!("not an object: {}", other.repr()),
    }
}

fn member<'a>(value: &'a Argument, name: &str) -> &'a Argument {
    dict(value)
        .get(name)
        .unwrap_or_else(|| panic!("no {name} in {}", render(value).unwrap()))
}

fn shown(value: &Argument) -> String {
    render(value).expect("renderable")
}

fn request(id: &str, input: &Argument, seed: u32) -> String {
    format!(
        r#"{{"id": {}, "operation": "{OPERATION}", "input_dto": {}, "hash_seed": {seed}}}"#,
        shown(&Argument::str(id)),
        shown(input)
    )
}

struct Run {
    exit_code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Run {
    fn records(&self) -> Vec<Argument> {
        String::from_utf8(self.stdout.clone())
            .expect("utf-8 records")
            .lines()
            .map(|line| loads_text(&Text::from((line).to_string())).expect("a record line"))
            .collect()
    }
}

fn keep(scenario: &str, name: &str, bytes: &[u8]) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("r35-requirement-program")
        .join(scenario);
    std::fs::create_dir_all(&dir).expect("scenario directory");
    std::fs::write(dir.join(name), bytes).expect("kept file");
}

/// Runs the program with an empty environment. `through_descriptor` delivers the bytes on descriptor 3 (`--input-fd 3`, the caller's
/// `pass_fds` contract) with descriptor 0 at `/dev/null`; otherwise they go to standard input.
fn run(scenario: &str, args: &[&str], bytes: &[u8], through_descriptor: bool) -> Run {
    let mut command = if through_descriptor {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "exec \"$@\" 3<&0 0</dev/null", "sh", PROGRAM])
            .args(args);
        command
    } else {
        let mut command = Command::new(PROGRAM);
        command.args(args);
        command
    };
    command
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("start the program");
    let pid = child.id();
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(bytes)
        .expect("requests");
    let output = child.wait_with_output().expect("wait");
    let process = format!(
        "{{\"pid\": {pid}, \"argv\": {:?}, \"environment\": {{}}, \"through_descriptor\": {through_descriptor}, \"first_exit_code\": {:?}}}\n",
        std::iter::once(PROGRAM).chain(args.iter().copied()).collect::<Vec<_>>(),
        output.status.code()
    );
    print!("[{scenario}] {process}");
    keep(scenario, "request.jsonl", bytes);
    keep(scenario, "process.json", process.as_bytes());
    keep(scenario, "stdout.bin", &output.stdout);
    keep(scenario, "stderr.bin", &output.stderr);
    Run {
        exit_code: output.status.code(),
        stdout: output.stdout,
        stderr: output.stderr,
    }
}

fn fixture_requests(seed: u32) -> String {
    [
        ("plain", "torch"),
        ("specifiers", "torch>=1,>2,~=3.1,<5,<=4"),
    ]
    .map(|(id, input)| {
        let dto = Argument::List(vec![Argument::str("str"), Argument::str(input)]);
        request(id, &dto, seed)
    })
    .join("\n")
        + "\n"
}

#[test]
fn the_same_requests_over_descriptor_three_give_the_same_bytes() {
    let bytes = fixture_requests(17);
    let direct = run("fd3_stdin", &["evaluate-jsonl"], bytes.as_bytes(), false);
    let through = run(
        "fd3_descriptor",
        &["evaluate-jsonl", "--input-fd", "3"],
        bytes.as_bytes(),
        true,
    );
    assert_eq!(direct.exit_code, Some(0));
    assert_eq!(through.exit_code, Some(0));
    assert_eq!(through.stdout, direct.stdout);
    assert!(direct.stderr.is_empty());
    assert!(through.stderr.is_empty());
    let records = through.records();
    assert_eq!(records.len(), 2);
    for (record, id) in records.iter().zip(["plain", "specifiers"]) {
        assert_eq!(member(record, "id"), &Argument::str(id));
        assert!(dict(record).contains_key("projection"));
    }
}

#[test]
fn the_two_process_seed_profiles_use_different_specifier_order() {
    let collect = |seed| {
        let bytes = fixture_requests(seed);
        let run = run(
            &format!("seed_{seed}"),
            &["evaluate-jsonl"],
            bytes.as_bytes(),
            false,
        );
        assert_eq!(run.exit_code, Some(0));
        assert!(run.stderr.is_empty());
        run.records()
    };
    let first = collect(0);
    let second = collect(17);
    assert_eq!(first.len(), 2);
    assert_eq!(second.len(), 2);
    assert_eq!(
        member(&first[0], "projection"),
        member(&second[0], "projection")
    );
    assert_ne!(
        member(&first[1], "projection"),
        member(&second[1], "projection")
    );
}

#[test]
fn protocol_problems_are_refusal_records_with_a_clean_exit() {
    let good = shown(&Argument::List(vec![
        Argument::str("str"),
        Argument::str("torch"),
    ]));
    let text = format!(
        "this is not json\n{}\n{}\n{}\n{}\n",
        format_args!(
            r#"{{"id": "s", "operation": "{OPERATION}", "input_dto": {good}, "hash_seed": 5}}"#
        ),
        format_args!(
            r#"{{"id": "d", "operation": "{OPERATION}", "input_dto": ["nonsense"], "hash_seed": 0}}"#
        ),
        format_args!(r#"{{"id": "o", "operation": "wrong", "input_dto": {good}, "hash_seed": 0}}"#),
        format_args!(
            r#"{{"id": "ok", "operation": "{OPERATION}", "input_dto": {good}, "hash_seed": 0}}"#
        ),
    );
    let run = run(
        "protocol_refusals",
        &["evaluate-jsonl"],
        text.as_bytes(),
        false,
    );
    assert_eq!(run.exit_code, Some(0));
    let records = run.records();
    let kinds: Vec<String> = records
        .iter()
        .map(|record| match dict(record).get("refusal") {
            Some(refusal) => shown(member(refusal, "kind")),
            None => "business".to_string(),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "\"malformed_request\"",
            "\"unsupported_hash_seed\"",
            "\"malformed_input_dto\"",
            "\"unsupported_operation\"",
            "business"
        ]
    );
}

#[test]
fn usage_problems_exit_with_a_message_and_no_records() {
    for (scenario, args) in [
        ("usage_none", vec![]),
        ("usage_unknown", vec!["bogus"]),
        ("usage_low_fd", vec!["evaluate-jsonl", "--input-fd", "1"]),
    ] {
        let run = run(scenario, &args, b"", false);
        assert_eq!(run.exit_code, Some(2), "{scenario}");
        assert!(run.stdout.is_empty(), "{scenario}");
        assert!(!run.stderr.is_empty(), "{scenario}");
    }
}

#[test]
fn an_unreadable_descriptor_fails_before_any_record() {
    let run = run(
        "closed_descriptor",
        &["evaluate-jsonl", "--input-fd", "9"],
        b"",
        false,
    );
    assert_eq!(run.exit_code, Some(1));
    assert!(run.stdout.is_empty());
    assert!(!run.stderr.is_empty());
}
