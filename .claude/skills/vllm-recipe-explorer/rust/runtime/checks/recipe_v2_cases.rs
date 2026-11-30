//! The corrections of the second round, each against saved original results (`checks/data/v2_cases.json`, taken from the
//! original programs' one-time runs; nothing is computed by the code under test):
//!
//! * the signed limits of the C `int` precision and of sequence repetition (6 original calls), the bare `--` and the
//!   malformed, undecodable and directory `--parsed` files (4 command lines);
//! * the order of evaluation (a NaN headroom sort and the two conversion orders of the feasible limits, 3 calls) and the
//!   keyword-before-positional priority of Python's call binding (CPython's own messages);
//! * the failing output descriptor `/dev/full` (an operating-system sink, no disk): the interpreter's exit statuses and
//!   reports for the three command lines, and a deliberate non-zero report for the API;
//! * carriage returns and CRLF kept literal in the report.


use agent_runtime_support::json::wire::Record;
use recipe_runtime::operation_record::parse_str as loads;
use recipe_runtime::operation_record::Members;
use recipe_runtime::operation_record::string as wire_string;
use recipe_runtime::operation_record::ObjectFields;
#[path = "record_checks.rs"]
pub mod record_checks;
use record_checks::InspectRecord;
use recipe_runtime::observe::same_record;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("checks")
        .join("data")
        .join(name)
}

fn document() -> Members {
    let text = std::fs::read_to_string(data("v2_cases.json")).expect("NOT_RUN: saved v2 cases");
    match loads(&text).expect("JSON") {
        Record::Object(dict) => dict,
        other => panic!("{}", other.repr()),
    }
}

fn rows(key: &str) -> Vec<Members> {
    match document().field(key) {
        Some(Record::Array(items)) => items
            .iter()
            .map(|item| match item {
                Record::Object(dict) => dict.clone(),
                other => panic!("{}", other.repr()),
            })
            .collect(),
        other => panic!("{other:?}"),
    }
}

fn text(value: Option<&Record>) -> String {
    match value {
        Some(Record::String(own)) => own.as_str().expect("text").to_owned(),
        other => panic!("{other:?}"),
    }
}

fn api(requests: &[Members]) -> Vec<Members> {
    let mut input = String::new();
    for request in requests {
        let mut line = Members::new();
        for key in ["id", "operation", "args", "kwargs"] {
            line.set(key, request.field(key).cloned().expect("request member"));
        }
        input.push_str(&Record::Object(line).dumps_ascii().expect("request"));
        input.push('\n');
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_recipe_numeric_api"))
        .arg("evaluate-jsonl")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write");
    let output = child.wait_with_output().expect("wait");
    assert!(output.status.success() && output.stderr.is_empty());
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .lines()
        .map(|line| match loads(line).expect("record") {
            Record::Object(dict) => dict,
            other => panic!("{}", other.repr()),
        })
        .collect()
}

fn check_api(key: &str, count: usize) {
    let cases = rows(key);
    assert_eq!(cases.len(), count);
    let answers = api(&cases);
    assert_eq!(answers.len(), count);
    let mut problems = Vec::new();
    for (case, got) in cases.iter().zip(&answers) {
        let id = text(case.field("id"));
        let Record::Object(want) = case.field("expected").expect("expected") else {
            panic!()
        };
        for (member, value) in want.iter() {
            let name = member.as_str().unwrap().to_owned();
            if !got
                .field(&name)
                .is_some_and(|actual| same_record(value, actual))
            {
                problems.push(format!(
                    "{id} {name}: {:?} != {}",
                    got.field(&name).map(Record::repr),
                    value.repr().chars().take(200).collect::<String>()
                ));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn signed_c_int_precision_and_index_sized_repetition_raise_the_originals_overflow_errors() {
    check_api("boundary_api", 6);
    // In range: the smallest C int formats with no decimals; one below it, and a repeated empty or negative count above the
    // signed index range, are the OverflowError; a count in range repeats (bool counts as an integer).
    let probe = |operation: &str, args: &str| {
        let request = format!(r#"{{"id": "p", "operation": "{operation}", "args": {args}}}"#);
        let mut dict = Members::new();
        if let Record::Object(parsed) = loads(&request).unwrap() {
            for (key, value) in parsed.iter() {
                dict.set(&key.as_str().unwrap().to_owned(), value.clone());
            }
        }
        dict.set("kwargs", Record::Object(Members::new()));
        api(&[dict]).remove(0)
    };
    let value = |row: &Members| row.field("value").cloned().unwrap_or(Record::Null);
    assert_eq!(
        value(&probe("rank_recipes._fmt_num", "[1.5, -2147483648]")),
        wire_string("2")
    );
    let error = probe("rank_recipes._fmt_num", "[1.5, -2147483649]");
    assert_eq!(error.field("type"), Some(&wire_string("OverflowError")));
    assert_eq!(
        error.field("message"),
        Some(&wire_string("Python int too large to convert to C int"))
    );
    let report = value(&probe(
        "rank_recipes.render_report",
        r#"[{}, {}, "ab", 3, 1]"#,
    ));
    assert!(
        text(Some(&report)).contains("hard-gate: ababab GiB"),
        "{}",
        report.repr()
    );
    let limit = probe(
        "rank_recipes.render_report",
        r#"[{}, {}, "ab", 9223372036854775808, 1]"#,
    );
    assert_eq!(
        limit.field("message"),
        Some(&wire_string(
            "cannot fit 'int' into an index-sized integer"
        ))
    );
    // Within the index range the product is still checked: a huge string cannot be built.
    let big = probe(
        "rank_recipes.render_report",
        r#"[{}, {}, "ab", 9223372036854775807, 1]"#,
    );
    let kind = text(big.field("type"));
    assert!(
        kind == "OverflowError" || kind == "MemoryError",
        "{}",
        Record::Object(big).repr()
    );
}

fn run_cli(program: &str, args: &[String], stdout: Stdio) -> (Option<i32>, String, String) {
    let output = Command::new(program)
        .args(args)
        .env_clear()
        .stdout(stdout)
        .stderr(Stdio::piped())
        .output()
        .expect("run");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn program(name: &str) -> &'static str {
    match name {
        "quant_table" => env!("CARGO_BIN_EXE_quant_table"),
        "estimate_vram" => env!("CARGO_BIN_EXE_estimate_vram"),
        "rank_recipes" => env!("CARGO_BIN_EXE_rank_recipes"),
        other => panic!("{other}"),
    }
}

fn args_of(case: &Members) -> Vec<String> {
    let inputs = [
        ("{BINPUT}", data("boundary_input")),
        ("{CRINPUT}", data("cr_input")),
        ("{INPUT}", data("cli_input")),
    ];
    match case.field("args") {
        Some(Record::Array(items)) => items
            .iter()
            .map(|item| {
                let mut value = text(Some(item));
                for (name, path) in &inputs {
                    value = value.replace(name, path.to_str().unwrap());
                }
                value
            })
            .collect(),
        other => panic!("{other:?}"),
    }
}

fn expected_text(case: &Members, key: &str) -> String {
    let mut value = text(case.field(key));
    for (name, path) in [
        ("{BINPUT}", data("boundary_input")),
        ("{CRINPUT}", data("cr_input")),
        ("{INPUT}", data("cli_input")),
    ] {
        value = value.replace(name, path.to_str().unwrap());
    }
    value
}

#[test]
fn the_boundary_command_lines_end_as_the_originals_did() {
    for case in rows("boundary_cli") {
        let (code, out, err) = run_cli(
            program(&text(case.field("program"))),
            &args_of(&case),
            Stdio::piped(),
        );
        let id = text(case.field("id"));
        assert_eq!(
            code.map(i64::from),
            match case.field("exit") {
                Some(Record::Integer(n)) => n.to_string().parse().ok(),
                _ => None,
            },
            "{id}"
        );
        assert_eq!(out, expected_text(&case, "stdout"), "{id}");
        assert_eq!(err, expected_text(&case, "stderr"), "{id}");
    }
}

#[test]
fn evaluation_order_and_nan_sorting_follow_the_original() {
    check_api("order", 3);
}

#[test]
fn keywords_are_checked_before_surplus_positionals_as_cpython_binds() {
    // Expected texts are what CPython raised for these two calls (the independent binding primitive).
    for (kwargs, message) in [
        (
            r#"{"unexpected": 1}"#,
            "is_offline_only_quant() got an unexpected keyword argument 'unexpected'",
        ),
        (
            r#"{"quant": 1}"#,
            "is_offline_only_quant() got multiple values for argument 'quant'",
        ),
    ] {
        let request = format!(
            r#"{{"id": "b", "operation": "quant_table.is_offline_only_quant", "args": [null, null], "kwargs": {kwargs}}}"#
        );
        let mut dict = Members::new();
        if let Record::Object(parsed) = loads(&request).unwrap() {
            for (key, value) in parsed.iter() {
                dict.set(&key.as_str().unwrap().to_owned(), value.clone());
            }
        }
        let row = api(&[dict]).remove(0);
        assert_eq!(row.field("type"), Some(&wire_string("TypeError")));
        assert_eq!(row.field("message"), Some(&wire_string(message)));
    }
    // With no bad keyword the surplus positional is still reported, then missing parameters.
    let request = r#"{"id": "b", "operation": "quant_table.is_offline_only_quant", "args": [null, null], "kwargs": {}}"#;
    let mut dict = Members::new();
    if let Record::Object(parsed) = loads(request).unwrap() {
        for (key, value) in parsed.iter() {
            dict.set(&key.as_str().unwrap().to_owned(), value.clone());
        }
    }
    let row = api(&[dict]).remove(0);
    assert_eq!(
        row.field("message"),
        Some(&wire_string(
            "is_offline_only_quant() takes 1 positional argument but 2 were given"
        ))
    );
}

#[test]
fn a_full_output_descriptor_ends_every_program_as_the_interpreter_or_a_deliberate_report_does() {
    let full = || {
        Stdio::from(
            std::fs::OpenOptions::new()
                .write(true)
                .open("/dev/full")
                .expect("/dev/full"),
        )
    };
    for case in rows("io") {
        let id = text(case.field("id"));
        let (code, _, err) = run_cli(program(&text(case.field("program"))), &args_of(&case), full());
        assert_eq!(
            code.map(i64::from),
            match case.field("exit") {
                Some(Record::Integer(n)) => n.to_string().parse().ok(),
                _ => None,
            },
            "{id}"
        );
        assert_eq!(err, expected_text(&case, "stderr"), "{id}");
    }
    for (arguments, input) in [
        (vec!["constants"], ""),
        (
            vec!["evaluate-jsonl"],
            "{\"id\": \"1\", \"operation\": \"quant_table.dtype_bpw\", \"args\": [\"bf16\"]}\n",
        ),
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_recipe_numeric_api"))
            .args(&arguments)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(full())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("write");
        let output = child.wait_with_output().expect("wait");
        let err = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(1), "{arguments:?}: {err}");
        assert_eq!(err, "recipe_numeric_api: cannot write standard output: OSError: [Errno 28] No space left on device\n");
    }
}

#[test]
fn carriage_returns_and_crlf_stay_literal_in_the_report() {
    let Record::Object(case) = document().field("cr").cloned().expect("cr case") else {
        panic!()
    };
    let (code, out, err) = run_cli(
        program(&text(case.field("program"))),
        &args_of(&case),
        Stdio::piped(),
    );
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(out, expected_text(&case, "stdout"));
    assert_eq!(err, expected_text(&case, "stderr"));
    assert!(
        out.contains("x\ry\r\nz") && out.contains("warn\rvalue\r\nend"),
        "carriage returns survive as they were written"
    );
}
