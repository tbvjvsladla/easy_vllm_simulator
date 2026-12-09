//! The registered checks of the classifier owner (`sim_classify.py`): the saved original results, observed whole, and the fixed
//! text patterns against Python's own `re`.
//!
//! * `reference_cases` runs the 145 saved function calls through the real `recipe_classifier_api` binary (one request per line, in
//!   one process, compared record by record: value or exception, types, key order, nested metadata, streams, `args_after`,
//!   `kwargs_after`) and the 16 saved command lines through the real `sim_classify` binary, each in its own new private directory made
//!   from the saved declarative setup. The inputs of a command line are read only: the tree after equals the tree before. The only
//!   rebasing is the token `@CASE@` (the capture directory), replaced by this run's private directory. A command line's standard
//!   error is compared after the original's Python traceback frames (its own script and the two `json` modules) were removed and
//!   nothing else. The original module is never run: the expected values are the saved observations of the capture.
//! * `pattern_cases` holds the line shapes of an error text that the classifier counts as an exception, and the ones it does not.

use agent_runtime_support::json::wire::Record;
use recipe_runtime::operation_record::parse_str as loads_text;
use recipe_runtime::operation_record::string as wire_string;
use recipe_runtime::operation_record::Members;
use recipe_runtime::operation_record::ObjectFields;
#[path = "record_checks.rs"]
pub mod record_checks;
use record_checks::InspectRecord;

use recipe_runtime::model_files::PrivateDirectory;
use recipe_runtime::observe::same_record;
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn data(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("checks")
        .join("data")
        .join("classifier_reference")
        .join(relative)
}

fn load(relative: &str) -> Record {
    let bytes = std::fs::read(data(relative)).expect("saved data");
    recipe_runtime::operation_record::parse_bytes(&bytes).expect("saved JSON")
}

fn member<'a>(value: &'a Record, key: &str) -> &'a Record {
    match value {
        Record::Object(map) => map.field(key).unwrap_or_else(|| panic!("missing {key}")),
        other => panic!("not an object: {}", other.repr()),
    }
}

fn items(value: &Record) -> &[Record] {
    match value {
        Record::Array(items) => items,
        other => panic!("not a list: {}", other.repr()),
    }
}

fn text_of(value: &Record) -> String {
    match value {
        Record::String(text) => text.as_str().expect("text").to_owned(),
        other => panic!("not text: {}", other.repr()),
    }
}

fn base64_decode(body: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut accumulator, mut bits) = (0u32, 0u32);
    for byte in body.bytes().filter(|byte| *byte != b'=') {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        accumulator = (accumulator << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((accumulator >> bits) as u8);
            accumulator &= (1 << bits) - 1;
        }
    }
    out
}

fn hex_decode(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).expect("hex"))
        .collect()
}

fn replace_bytes(bytes: &[u8], token: &str, with: &[u8]) -> Vec<u8> {
    let token = token.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at..].starts_with(token) {
            out.extend_from_slice(with);
            at += token.len();
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

/// Runs `command` with its streams captured.
fn output_of(command: &mut Command) -> std::process::Output {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run the program")
}

mod reference_cases {
    use super::*;

    #[test]
    fn the_145_saved_function_calls_are_reproduced_whole_by_one_service_process() {
        let cases = load("cases.json");
        let rows = load("results.json");
        assert_eq!((items(&cases).len(), items(&rows).len()), (145, 145));
        let mut input = Vec::new();
        for case in items(&cases) {
            let mut request = Members::new();
            request.set("id", member(case, "id").clone());
            request.set(
                "operation",
                wire_string(&format!(
                    "sim_classify.{}",
                    text_of(member(case, "function"))
                )),
            );
            request.set("args", member(case, "args").clone());
            request.set("kwargs", member(case, "kwargs").clone());
            input.extend_from_slice(
                Record::Object(request)
                    .dumps_ascii()
                    .expect("a request")
                    .as_bytes(),
            );
            input.push(b'\n');
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_recipe_classifier_api"))
            .arg("evaluate-jsonl")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the service");
        {
            use std::io::Write;
            child
                .stdin
                .take()
                .expect("stdin")
                .write_all(&input)
                .expect("send");
        }
        let output = child.wait_with_output().expect("the service ends");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        let lines: Vec<&[u8]> = output
            .stdout
            .split(|&byte| byte == b'\n')
            .filter(|line| !line.is_empty())
            .collect();
        assert_eq!(lines.len(), 145);
        let mut wrong: Vec<String> = Vec::new();
        for (line, expected) in lines.iter().zip(items(&rows)) {
            let got = recipe_runtime::operation_record::parse_bytes(line).expect("a record");
            if !same_record(expected, &got) {
                wrong.push(format!(
                    "{}\n  want {}\n  got  {}",
                    text_of(member(expected, "id")),
                    expected.repr(),
                    got.repr()
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of 145 differ:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    /// The saved standard error of a command line without the original's traceback frames: the header and each frame of the
    /// original script, of the `json` modules or of the frozen `codecs` decoder (the invalid-UTF-8 diagnostic); anything else is refused.
    fn strip_original_frames(saved: &[u8], script: &[u8]) -> Result<Vec<u8>, String> {
        const HEADER: &[u8] = b"Traceback (most recent call last):\n";
        let Some(mut rest) = saved.strip_prefix(HEADER) else {
            return Ok(saved.to_vec());
        };
        let allowed = |file: &[u8]| -> bool {
            file == script
                || file.ends_with(b"/json/__init__.py")
                || file.ends_with(b"/json/decoder.py")
                || file == b"<frozen codecs>"
        };
        let mut frames = 0;
        while rest.starts_with(b"  File \"") {
            let end = rest
                .iter()
                .position(|&byte| byte == b'\n')
                .map_or(rest.len(), |at| at + 1);
            let line = &rest[..end];
            let after = &line[b"  File \"".len()..];
            let Some(quote) = after.iter().position(|&byte| byte == b'"') else {
                return Err("a frame without a file".to_string());
            };
            if !allowed(&after[..quote]) {
                return Err(format!(
                    "a frame outside the original's modules: {}",
                    String::from_utf8_lossy(line)
                ));
            }
            frames += 1;
            rest = &rest[end..];
            while rest.starts_with(b"    ") {
                let end = rest
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .map_or(rest.len(), |at| at + 1);
                rest = &rest[end..];
            }
        }
        if frames == 0 || rest.is_empty() || rest.starts_with(b" ") {
            return Err(
                "no frame, no final block, or a final block that starts with a space".to_string(),
            );
        }
        Ok(rest.to_vec())
    }

    fn run_command_line(case: &Record) -> Option<String> {
        let id = text_of(member(case, "id"));
        let area =
            PrivateDirectory::create(&format!("classifier-{id}-")).expect("a private directory");
        let root = area.path().join("case");
        std::fs::create_dir(&root).expect("the case root");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o775)).expect("a mode");
        let has_trial = matches!(case, Record::Object(map) if map.field("trial_hex").is_some());
        if has_trial {
            let path = root.join("trial.json");
            std::fs::write(&path, hex_decode(&text_of(member(case, "trial_hex"))))
                .expect("the trial file");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o664))
                .expect("a mode");
        }
        let before = tree(&root);
        let root_bytes = root.as_os_str().as_bytes().to_vec();
        let arguments: Vec<OsString> = items(member(case, "args"))
            .iter()
            .map(|argument| {
                OsString::from_vec(replace_bytes(
                    text_of(argument).as_bytes(),
                    "@CASE@",
                    &root_bytes,
                ))
            })
            .collect();
        let output = output_of(
            Command::new(env!("CARGO_BIN_EXE_sim_classify"))
                .args(&arguments)
                .current_dir(&root)
                .env_clear(),
        );
        let want_out = replace_bytes(
            &base64_decode(&text_of(member(case, "stdout"))),
            "@CASE@",
            &root_bytes,
        );
        let saved_err = base64_decode(&text_of(member(case, "stderr")));
        let script = b"@CASE@/node/.claude/skills/vllm-recipe-explorer/scripts/sim_classify.py";
        let want_err = match strip_original_frames(&saved_err, script) {
            Ok(rest) => replace_bytes(&rest, "@CASE@", &root_bytes),
            Err(problem) => {
                return Some(format!(
                    "{id}: the saved diagnostic is not in the expected shape: {problem}"
                ))
            }
        };
        let wanted_status = match member(case, "exit_code") {
            Record::Integer(number) => number.to_string(),
            other => panic!("{}", other.repr()),
        };
        let mut problems: Vec<String> = Vec::new();
        if output.status.code().map(|code| code.to_string()) != Some(wanted_status.clone()) {
            problems.push(format!(
                "status {:?} want {wanted_status}",
                output.status.code()
            ));
        }
        if output.stdout != want_out {
            problems.push(format!(
                "stdout differs:\n--- want\n{}\n--- got\n{}",
                String::from_utf8_lossy(&want_out),
                String::from_utf8_lossy(&output.stdout)
            ));
        }
        if output.stderr != want_err {
            problems.push(format!(
                "stderr differs:\n--- want\n{}\n--- got\n{}",
                String::from_utf8_lossy(&want_err),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        if tree(&root) != before {
            problems.push("the input tree changed".to_string());
        }
        if problems.is_empty() {
            None
        } else {
            Some(format!("{id} {arguments:?}: {}", problems.join("; ")))
        }
    }

    /// The names, kinds, modes and bytes of the case's tree (depth first, by name).
    fn tree(root: &std::path::Path) -> Vec<(String, u32, Option<Vec<u8>>)> {
        let mut rows = vec![(
            ".".to_string(),
            std::fs::metadata(root).expect("root").permissions().mode() & 0o7777,
            None,
        )];
        let mut names: Vec<PathBuf> = std::fs::read_dir(root)
            .expect("a directory")
            .map(|entry| entry.expect("entry").path())
            .collect();
        names.sort();
        for path in names {
            let info = std::fs::symlink_metadata(&path).expect("an entry");
            assert!(info.file_type().is_file(), "only files are expected");
            rows.push((
                path.file_name().unwrap().to_string_lossy().into_owned(),
                info.permissions().mode() & 0o7777,
                Some(std::fs::read(&path).expect("bytes")),
            ));
        }
        rows
    }

    #[test]
    fn the_16_saved_command_lines_end_as_the_original_did_and_leave_their_inputs_unchanged() {
        let cases = load("cli.json");
        assert_eq!(items(&cases).len(), 16);
        let failures: Vec<String> = items(&cases).iter().filter_map(run_command_line).collect();
        assert!(
            failures.is_empty(),
            "{} of 16 differ:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    #[test]
    fn the_diagnostic_comparator_removes_only_original_frames_and_keeps_the_whole_final_block() {
        let script = b"@CASE@/s/sim_classify.py";
        let saved: &[u8] = b"Traceback (most recent call last):\n  File \"@CASE@/s/sim_classify.py\", line 9, in <module>\n    x()\n    ^^^\n  File \"/usr/lib/python3.12/json/decoder.py\", line 1, in f\n    y\nValueError: a\n    indented second line\nthird\n";
        assert_eq!(
            strip_original_frames(saved, script).expect("stripped"),
            b"ValueError: a\n    indented second line\nthird\n".to_vec()
        );
        assert_eq!(
            strip_original_frames(b"usage: x\n", script).expect("plain"),
            b"usage: x\n".to_vec()
        );
        assert!(strip_original_frames(b"Traceback (most recent call last):\n  File \"/elsewhere/other.py\", line 1, in f\n    x\nE: m\n", script).is_err());
        assert!(strip_original_frames(b"Traceback (most recent call last):\n  File \"@CASE@/s/sim_classify.py\", line 1, in f\n    x\n", script).is_err());
        assert!(
            strip_original_frames(b"Traceback (most recent call last):\nE: m\n", script).is_err()
        );
    }
}

mod pattern_cases {
    use recipe_runtime::classifier::has_exception;

    /// The line shapes the classifier relies on to tell "the engine raised" from "the engine only ran out of room".
    #[test]
    fn an_error_text_shows_an_exception_for_the_line_shapes_the_classifier_relies_on() {
        for shown in [
            "Traceback (most recent call last)\n  File \"x.py\", line 1",
            "ERROR 11-23 worker failed with RuntimeError",
            "ERROR something raised Exception",
            "ValueError: bad value",
            "  CustomException: failed",
            "log line\nKeyError: 'x'",
            "ptxas CompilationError at kernel",
            "Engine core initialization failed. See root cause above.",
        ] {
            assert!(has_exception(shown), "{shown:?}");
        }
        for not_shown in [
            "",
            "all quiet",
            "ERROR only the marker",
            "ERROR\nError on the next line",
            "error lower case SomeError",
            "a name mid-line ValueError: x",
            "Error without a colon",
        ] {
            assert!(!has_exception(not_shown), "{not_shown:?}");
        }
    }
}

/// The frozen post-quality measurement program on a tiny schedule (2 rounds of 3 calls): diagnostic children of the checks, not
/// official measurements. Its rows are three saved cases of the predeclared pure workload (`api-006` the scalar conversion, `api-024` the
/// checked KV-fit, `api-135` the batch refinement of a passing trial) with the saved whole values as expectations.
/// The product the classifier takes of the caller's budget and margin (`budget_gib * safety_margin`), seen through the real service.
mod product_cases {
    use super::*;

    /// The two confirmed product bugs of the independent review, and the neighbours that must not move, through the real service:
    /// a trial that loaded and passed, whose product is never compared because the profile has no weights.
    #[test]
    fn a_passing_trial_is_classified_none_unless_the_product_itself_raises() {
        let trial = r#"{"load_ok": true, "functional": {"passed": true}}"#;
        let big = "1208925819614629174706176";
        let ten25 = "10000000000000000000000000";
        let none_value = r#"{"failure_class": "none", "adjust_target": null, "note": "load OK·VRAM OK·functional 통과 → 수렴."}"#;
        let overflow = r#""kind": "exception", "type": "OverflowError", "message": "cannot fit 'int' into an index-sized integer""#;
        let too_long = r#""kind": "exception", "type": "OverflowError", "message": "repeated string is too long""#;
        let memory_error = r#""kind": "exception", "type": "MemoryError", "message": """#;
        let type_error = |kind: &str| {
            format!(
                r#""kind": "exception", "type": "TypeError", "message": "can't multiply sequence by non-int of type '{kind}'""#
            )
        };
        let cases: Vec<(String, String, String)> = vec![
            // (budget, margin, the reply members after the id)
            (
                ten25.to_string(),
                "1".to_string(),
                format!(r#""kind": "value", "value": {none_value}"#),
            ),
            (
                ten25.to_string(),
                format!("-{big}"),
                format!(r#""kind": "value", "value": {none_value}"#),
            ),
            ("\"x\"".to_string(), format!("-{big}"), overflow.to_string()),
            ("\"x\"".to_string(), big.to_string(), overflow.to_string()),
            (format!("-{big}"), "\"x\"".to_string(), overflow.to_string()),
            (
                "\"x\"".to_string(),
                "-5".to_string(),
                format!(r#""kind": "value", "value": {none_value}"#),
            ),
            (
                "\"\"".to_string(),
                "4611686018427387904".to_string(),
                format!(r#""kind": "value", "value": {none_value}"#),
            ),
            ("[]".to_string(), format!("-{big}"), overflow.to_string()),
            // Result length and capacity (the short operands only reach the length arithmetic: nothing is allocated).
            (
                "\"ab\"".to_string(),
                "9223372036854775807".to_string(),
                too_long.to_string(),
            ),
            (
                "9223372036854775807".to_string(),
                "\"ab\"".to_string(),
                too_long.to_string(),
            ),
            (
                "[0, 0]".to_string(),
                "9223372036854775807".to_string(),
                memory_error.to_string(),
            ),
            (
                "9223372036854775807".to_string(),
                "[0, 0]".to_string(),
                memory_error.to_string(),
            ),
            (
                "\"ab\"".to_string(),
                "-9223372036854775808".to_string(),
                format!(r#""kind": "value", "value": {none_value}"#),
            ),
            (
                "[0, 0]".to_string(),
                "9223372036854775808".to_string(),
                overflow.to_string(),
            ),
            ("\"x\"".to_string(), "0.9".to_string(), type_error("float")),
            (
                "\"x\"".to_string(),
                "null".to_string(),
                type_error("NoneType"),
            ),
            (
                "null".to_string(),
                "\"x\"".to_string(),
                type_error("NoneType"),
            ),
        ];
        let mut input = String::new();
        for (index, (budget, margin, _)) in cases.iter().enumerate() {
            input.push_str(&format!(
                r#"{{"id": "p{index}", "operation": "sim_classify.classify", "args": [{trial}, {budget}, {margin}, null], "kwargs": {{}}}}"#
            ));
            input.push('\n');
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_recipe_classifier_api"))
            .arg("evaluate-jsonl")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the service");
        {
            use std::io::Write;
            child
                .stdin
                .take()
                .expect("stdin")
                .write_all(input.as_bytes())
                .expect("send");
        }
        let output = child.wait_with_output().expect("the service ends");
        assert_eq!(output.status.code(), Some(0));
        let replies = String::from_utf8(output.stdout).expect("text");
        let lines: Vec<&str> = replies.lines().collect();
        assert_eq!(lines.len(), cases.len());
        let mut wrong = Vec::new();
        for (index, ((budget, margin, members), line)) in cases.iter().zip(lines).enumerate() {
            let expected = format!(
                r#"{{"id": "p{index}", {members}, "stdout": "", "stderr": "", "args_after": [{trial}, {budget}, {margin}, null], "kwargs_after": {{}}}}"#
            );
            // The reply is written with ASCII escapes: compare the parsed values (the raw text of the request is not the writer's).
            let want = loads_text(&expected).expect("the expected reply");
            let got = loads_text(line).expect("a reply");
            if !same_record(&want, &got) {
                wrong.push(format!(
                    "{index}: want {}\n  got {}",
                    want.repr(),
                    got.repr()
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of {} differ:\n{}",
            wrong.len(),
            cases.len(),
            wrong.join("\n")
        );
    }
}

/// plan_26120919 lane A: the engine's Mamba-block refusal is its own class (not an OOM, not unknown), with batch-down as the
/// adjustable axis; the same excerpt without the Mamba line stays unknown.
#[test]
fn a_mamba_block_refusal_is_its_own_class_with_the_batch_as_its_axis() {
    use agent_runtime_support::serde_json::json;
    let refusal = "ValueError: max_num_seqs (256) exceeds available Mamba cache blocks (83). Each decode sequence requires one Mamba cache block, so CUDA graph capture cannot proceed.";
    let trial = |excerpt: &str| json!({"load_ok": false, "error_excerpt": excerpt, "profile": null, "functional": null});
    let got = recipe_runtime::classifier::classify(&trial(refusal), 96.0, 0.9, &json!(null)).expect("classify");
    assert_eq!(got["failure_class"], "mamba_rejection", "{got:?}");
    assert_eq!(got["adjust_target"], "batch", "{got:?}");
    let other =
        recipe_runtime::classifier::classify(&trial("RuntimeError: something else"), 96.0, 0.9, &json!(null)).expect("classify");
    assert_eq!(other["failure_class"], "unknown", "{other:?}");
}
