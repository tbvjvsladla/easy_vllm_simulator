//! Regressions for the independent review: argument semantics, stream byte handling, surrogate separators and
//! nesting depth. Every golden record is the exact output of the original CLI on this interpreter
//! (`sweep_stop.py` run by CPython 3.12.3, stdin/stdout `errors=surrogateescape`), captured by
//! the dev-time generator `gen_review_goldens.py`; the binary under test must reproduce rc, stdout and stderr bytes.
//! Where Python died with a traceback (rc 1) only its last line is compared.

#[path = "common.rs"]
mod common;

use agent_runtime_support::json::wire::{self, Record};
use common::{hex_decode, wire_integer, wire_lines, wire_string};
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::process::{Command, Stdio};

/// Two independent 64-bit checksums of very large stdout goldens (stored instead of the bytes).
fn fnv1a(data: &[u8]) -> u64 {
    data.iter().fold(0xCBF2_9CE4_8422_2325, |h, &byte| {
        (h ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

fn djb2(data: &[u8]) -> u64 {
    data.iter().fold(5381, |h: u64, &byte| {
        h.wrapping_mul(33).wrapping_add(u64::from(byte))
    })
}

fn last_line(bytes: &[u8]) -> Vec<u8> {
    let trimmed = bytes.trim_ascii_end();
    trimmed
        .rsplit(|&b| b == b'\n')
        .next()
        .unwrap_or_default()
        .to_vec()
}

#[test]
fn cli_matches_the_original_byte_for_byte() {
    let records = wire_lines("cli_review_goldens.jsonl");
    assert_eq!(records.len(), 93);
    let scratch = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("review_regressions");
    std::fs::create_dir_all(&scratch).unwrap();
    let state_path = scratch.join("state.json");
    let placeholder = b"@FILE@";
    let path_bytes = state_path.as_os_str().as_encoded_bytes().to_vec();
    let substitute = |bytes: &[u8]| -> Vec<u8> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at..].starts_with(placeholder) {
                out.extend_from_slice(&path_bytes);
                at += placeholder.len();
            } else {
                out.push(bytes[at]);
                at += 1;
            }
        }
        out
    };

    let mut failures = Vec::new();
    for record in &records {
        let name = wire_string(record.get("name"));
        let args: Vec<OsString> = match record.get("args") {
            Some(Record::Array(list)) => list
                .iter()
                .map(|a| OsString::from_vec(substitute(&hex_decode(&wire_string(Some(a))))))
                .collect(),
            other => panic!("args must be a list, got {other:?}"),
        };
        let stdin = match record.get("stdin_repeat") {
            Some(recipe @ Record::Object(_)) => {
                let byte = hex_decode(&wire_string(recipe.get("byte_hex")))[0];
                let count: usize = recipe
                    .get("count")
                    .and_then(wire_integer)
                    .unwrap()
                    .parse()
                    .unwrap();
                vec![byte; count]
            }
            _ => hex_decode(&wire_string(record.get("stdin_hex"))),
        };
        let via_file = wire_string(record.get("via")) == "file";
        let feed = if via_file {
            std::fs::write(&state_path, &stdin).unwrap();
            Vec::new()
        } else {
            stdin
        };
        let mut child = Command::new(env!("CARGO_BIN_EXE_sweep_stop"))
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn");
        let mut input = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            let _ = input.write_all(&feed);
        });
        let output = child.wait_with_output().expect("wait");
        writer.join().unwrap();

        let want_rc: i32 = record
            .get("rc")
            .and_then(wire_integer)
            .unwrap()
            .parse()
            .unwrap();
        let want_stdout = substitute(&hex_decode(&wire_string(record.get("stdout_hex"))));
        let stdout_ok = match record.get("stdout_len") {
            Some(len) => {
                let number = |key: &str| record.get(key).and_then(wire_integer).unwrap();
                output.stdout.len().to_string() == len.repr()
                    && fnv1a(&output.stdout).to_string() == number("stdout_fnv1a")
                    && djb2(&output.stdout).to_string() == number("stdout_djb2")
            }
            None => output.stdout == want_stdout,
        };
        let want_stderr = substitute(&hex_decode(&wire_string(record.get("stderr_hex"))));
        let stderr_ok = if wire_string(record.get("stderr_mode")) == "last_line" {
            last_line(&output.stderr) == last_line(&want_stderr)
        } else {
            output.stderr == want_stderr
        };
        if output.status.code() != Some(want_rc) || !stdout_ok || !stderr_ok {
            failures.push(format!(
                "{name}: rc {:?} (want {want_rc}); stdout equal={}; stderr got {:?} want {:?}",
                output.status.code(),
                stdout_ok,
                String::from_utf8_lossy(&last_line(&output.stderr)),
                String::from_utf8_lossy(&last_line(&want_stderr)),
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        records.len(),
        failures.join("\n")
    );
}

/// Runs `work` on a thread with a large stack, as `cli::run` does for deep documents.
fn on_large_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(512 * 1024 * 1024)
        .spawn(work)
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn parser_depth_limit_is_cpythons_for_arrays_objects_and_mixtures() {
    let outcome = |text: String| {
        on_large_stack(move || match wire::from_str(&text) {
            Ok(_) => "ok".to_string(),
            Err(error) => error.to_string(),
        })
    };
    let array = |n: usize| format!("{}1{}", "[".repeat(n), "]".repeat(n));
    let object = |n: usize| format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
    assert_eq!(outcome(array(9997)), "ok");
    assert_eq!(outcome(object(9997)), "ok");
    assert_eq!(
        outcome(array(9998)),
        "RecursionError: maximum recursion depth exceeded while decoding a JSON array from a unicode string"
    );
    assert_eq!(
        outcome(object(9998)),
        "RecursionError: maximum recursion depth exceeded while decoding a JSON object from a unicode string"
    );
    let mixed = |pairs: usize, leaf: &str| {
        format!("{}{leaf}{}", "[{\"a\":".repeat(pairs), "}]".repeat(pairs))
    };
    assert_eq!(outcome(mixed(4998, "1")), "ok");
    assert!(
        outcome(mixed(4999, "1")).contains("while decoding a JSON object"),
        "levels alternate array, object, ...: the 9998th is an object"
    );
    // Invalid input far beyond the limit fails after the limit, without recursing further.
    assert!(outcome("[".repeat(3_000_000)).starts_with("RecursionError"));
}

#[test]
fn timestamp_fields_accept_scalar_separators_and_reject_lone_surrogates() {
    use sweep_stop::parse_utc;
    for (date, day) in [
        ("2026-09-04", "2026-09-04"),
        ("20260904", "2026-09-04"),
        ("2026-W36", "2026-08-31"),
        ("2026W36", "2026-08-31"),
        ("2026W365", "2026-09-04"),
        ("2026-W36-5", "2026-09-04"),
    ] {
        let text = format!("{date}\u{202f}09:00:00+00:00");
        let instant =
            parse_utc(&Record::String(text.into()), "started_utc").expect("a scalar separator");
        assert_eq!(instant.iso_text(), format!("{day}T09:00:00+00:00"));
    }
    let wire = wire::from_str(r#""2026-09-04\ud80009:00:00+00:00""#)
        .expect("open JSON accepts a lone surrogate");
    let error = parse_utc(&Record::decode(wire.root()), "started_utc")
        .expect_err("timestamp requires UTF-8");
    assert_eq!(error.message(), "started_utc is not valid UTF-8");
}
