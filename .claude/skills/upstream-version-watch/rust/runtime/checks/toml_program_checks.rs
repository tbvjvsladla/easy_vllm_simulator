//! Process contracts for the TOML JSONL program.

use agent_runtime_support::json::wire::Text;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use upstream_runtime::api::render;
use upstream_runtime::tagged::{read_points as loads_text, Argument, ArgumentMap};

const PROGRAM: &str = env!("CARGO_BIN_EXE_upstream_toml_api");
const OPERATION: &str = "tomllib.loads.default";

fn dict(value: &Argument) -> &ArgumentMap {
    match value {
        Argument::Dict(map) => map,
        other => panic!("not an object: {}", other.repr()),
    }
}

fn member<'a>(value: &'a Argument, name: &str) -> &'a Argument {
    dict(value)
        .get(name)
        .unwrap_or_else(|| panic!("no {name} in {}", shown(value)))
}

fn shown(value: &Argument) -> String {
    render(value).expect("renderable")
}

fn text_of(value: &Argument) -> String {
    match value {
        Argument::Str(text) => text.as_str().map(str::to_owned).expect("text"),
        other => panic!("not text: {}", other.repr()),
    }
}

fn request(id: &str, input: &Argument) -> String {
    format!(
        r#"{{"id": {}, "operation": "{OPERATION}", "input_dto": {}}}"#,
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

fn unique_directory(scenario: &str, pid: u32) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("r35-toml-program")
        .join(format!("{scenario}-{pid}-{nanos}"));
    std::fs::create_dir_all(&dir).expect("run directory");
    dir
}

/// Runs the program with the environment `PATH=''` and nothing else. `through_descriptor` delivers the bytes on descriptor 3 (`--input-fd 3`, the
/// caller's `pass_fds` contract) with descriptor 0 at `/dev/null`; otherwise they go to standard input.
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
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let argv: Vec<String> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    let environment: Vec<(String, String)> = command
        .get_envs()
        .map(|(key, value)| {
            (
                key.to_string_lossy().into_owned(),
                value
                    .map(|v| v.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(environment, [("PATH".to_string(), String::new())]);
    let mut child = command.spawn().expect("start the program");
    let pid = child.id();
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(bytes)
        .expect("requests");
    let output = child.wait_with_output().expect("wait");
    let dir = unique_directory(scenario, pid);
    let process = format!(
        "{{\"pid\": {pid}, \"argv\": {argv:?}, \"environment\": {{\"PATH\": \"\"}}, \"through_descriptor\": {through_descriptor}, \"first_exit_code\": {:?}}}\n",
        output.status.code()
    );
    print!("[{scenario}] {process}");
    for (name, content) in [
        ("request.jsonl", bytes),
        ("process.json", process.as_bytes()),
        ("stdout.bin", &output.stdout),
        ("stderr.bin", &output.stderr),
    ] {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(name))
            .expect("a run directory is never reused");
        file.write_all(content).expect("kept file");
    }
    Run {
        exit_code: output.status.code(),
        stdout: output.stdout,
        stderr: output.stderr,
    }
}

fn fixture_requests(separator: &str) -> String {
    [
        ("integer", "count = 3\n"),
        ("temporal", "date = 2026-11-07\n"),
        ("invalid", "key = ]\n"),
    ]
    .map(|(id, source)| {
        request(
            id,
            &Argument::List(vec![Argument::str("str"), Argument::str(source)]),
        )
    })
    .join(separator)
        + separator
}

fn assert_request_order(run: &Run) {
    assert_eq!(run.exit_code, Some(0));
    assert!(run.stderr.is_empty());
    let records = run.records();
    assert_eq!(records.len(), 3);
    for (record, id) in records.iter().zip(["integer", "temporal", "invalid"]) {
        assert_eq!(text_of(member(record, "id")), id);
        assert!(dict(record).contains_key("projection"));
    }
}

#[test]
fn the_same_requests_over_descriptor_three_give_the_same_bytes() {
    let bytes = fixture_requests("\n");
    let direct = run("fd3_stdin", &["evaluate-jsonl"], bytes.as_bytes(), false);
    let through = run(
        "fd3_descriptor",
        &["evaluate-jsonl", "--input-fd", "3"],
        bytes.as_bytes(),
        true,
    );
    assert_request_order(&direct);
    assert_request_order(&through);
    assert_eq!(through.stdout, direct.stdout);
}

#[test]
fn a_multiline_request_stream_with_blank_lines_and_crlf_separators_is_answered_in_order() {
    let bytes = fixture_requests("\r\n\r\n   \r\n");
    let run = run(
        "crlf_separated_requests",
        &["evaluate-jsonl"],
        bytes.as_bytes(),
        false,
    );
    assert_request_order(&run);
}

#[test]
fn protocol_problems_are_refusal_records_with_a_clean_exit_and_no_projection() {
    let good = r#"["str", "a=1\n"]"#;
    let deep = format!("a={}{}\\n", "[".repeat(600), "]".repeat(600));
    let text = format!(
        "this is not json\n{}\n{}\n{}\n{}\n{}\n{}\n",
        format_args!(
            r#"{{"id": "x", "operation": "{OPERATION}", "input_dto": {good}, "hash_seed": 0}}"#
        ),
        format_args!(r#"{{"id": "o", "operation": "wrong", "input_dto": {good}}}"#),
        format_args!(r#"{{"id": "d", "operation": "{OPERATION}", "input_dto": ["nonsense"]}}"#),
        format_args!(r#"{{"id": "n", "operation": "{OPERATION}", "input_dto": ["int", "7"]}}"#),
        format_args!(
            r#"{{"id": "r", "operation": "{OPERATION}", "input_dto": ["str", "{deep}"]}}"#
        ),
        format_args!(r#"{{"id": "ok", "operation": "{OPERATION}", "input_dto": {good}}}"#),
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
            Some(refusal) => text_of(member(refusal, "kind")),
            None => "business".to_string(),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "malformed_request",
            "malformed_request",
            "unsupported_operation",
            "malformed_input_dto",
            "non_text_input",
            "nesting_beyond_recursion_limit",
            "business"
        ]
    );
    for record in &records[..6] {
        assert!(dict(record).get("projection").is_none());
    }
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
