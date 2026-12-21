//! The classifier command and service report named refusals for invalid signatures.

use upstream_runtime::tagged::read as loads;
use upstream_runtime::tagged::Argument;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn member<'a>(value: &'a Argument, key: &str) -> Option<&'a Argument> {
    match value {
        Argument::Dict(members) => members.get(key),
        _ => None,
    }
}

fn scratch(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "classify-checks-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn a_signature_that_does_not_compile_is_refused_by_name_with_status_70() {
    let business = scratch("invalid-signature");
    std::fs::write(
        business.join("patterns.yaml"),
        "- signature: \"[\"\nclass: arbitrary\n",
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_classify_failure"));
    command
        .args(["--patterns", &business.join("patterns.yaml").to_string_lossy()])
        .current_dir(&business)
        .env_clear()
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8")
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"text").unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(70),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("signature_compile"));
    std::fs::remove_dir_all(business).unwrap();
}

#[test]
fn the_service_refuses_what_it_does_not_decide_by_name_and_keeps_one_record_per_line() {
    let request = |args: &str| {
        format!(
            r#"{{"schema":"classify_failure-api/1","id":"o","operation":"classify_failure.matched_lines","args_dto":{args},"kwargs_dto":["dict",[]],"globals":{{"PATTERNS_FILE":["str","/x/scripts/../failure_patterns.yaml"]}}}}"#
        )
    };
    let mut child = Command::new(env!("CARGO_BIN_EXE_upstream_classify_api"))
        .arg("evaluate-jsonl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = format!(
        "{}\n\n{}\n",
        request(r#"["list",[["str","İıſK x"],["str","(?i)[a-z]+"]]]"#),
        request(r#"["list",[["str","a"],["str","["]]]"#)
    );
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    let first = loads(lines[0]).unwrap();
    assert_eq!(member(&first, "kind"), Some(&Argument::str("value")));
    assert_eq!(
        member(&first, "value"),
        Some(&Argument::List(vec![
            Argument::str("str"),
            Argument::str("İıſK x")
        ]))
    );
    let second = loads(lines[1]).unwrap();
    assert_eq!(member(&second, "kind"), Some(&Argument::str("out_of_scope")));
    assert_eq!(
        member(&second, "boundary"),
        Some(&Argument::str("pattern_compile"))
    );
}
