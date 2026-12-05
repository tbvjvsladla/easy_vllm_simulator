//! `resolve_bench_tool_api`: the Rust-only surface of the pin resolver, a separate program so that the
//! `resolve_bench_tool` command line keeps answering exactly what the original did.
//!
//! * `evaluate-jsonl` - the functions of the original module as a transport. Each stdin line is
//!   `{id, operation, arguments}` where `operation` is a Python function name: `load_pin`, `classify`, `_inspect`,
//!   `main`, `_self_test`. A line yields `{id, kind: value, value}` or `{id, kind: exception, type, message}`, plus
//!   `stderr` (and `stdout`) when the call wrote to those streams before returning or raising; the `SystemExit` of
//!   a refused command line has its text there. Arguments follow the Python signatures (names, defaults and the
//!   `TypeError` a wrong call raises). Tuples come back as JSON arrays (`classify` is `[rc, observed, matches]`).
//!   `load_pin` takes the pin file as text (the wire form of a path). Opt-in: `arguments_json` (each argument as raw
//!   JSON text, decoded separately) and `result_json: true` (the result as compact ASCII JSON text in
//!   `value_json`). `accepted_digests` is not an operation: its result is a set, which has no JSON form, and it is
//!   reachable through `classify` (the decision) and `load_pin` (the record) alone.
//! * `constants` - the module constants as one JSON object, read from this crate.
//! * `native-help` - this list.
use crate::error::ErrorKind;

use crate::bench_tool_cli::main_with;
use crate::bench_tool_pin::{
    classify_fields, default_pin_path, inspect, load_pin, DEFAULT_TOOL, DIGEST_SOURCE,
    PIN_PATH_ENV, RC_ABSENT, RC_ARGS, RC_OK,
};
use crate::bench_tool_selftest::self_test;
use crate::campaign_record::{record_int, record_points, record_text, CampaignField};
use crate::cli::{on_large_stack, write_stderr, Streams};
use crate::dataset_prep::Recorder;
use crate::guidellm::Failure;
use crate::repeat_api_cli::owner_signature;
use crate::repeat_api_cli::{
    ascii_record, print_failed, record_exception, record_operation_lines, record_result,
    RecordArguments, RequestRow, Signature,
};
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::{Record, Text};

const NATIVE_HELP: &str = "resolve_bench_tool_api Rust-only commands:\n  resolve_bench_tool_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments} (API differential transport)\n  resolve_bench_tool_api constants        the module constants as one JSON object\n  resolve_bench_tool_api native-help      this text\n";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[WireText], io: &mut Streams<'_>) -> i32 {
    let status = match args.first().and_then(WireText::to_utf8).as_deref() {
        Some("evaluate-jsonl") if args.len() == 1 => run_jsonl(io),
        Some("constants") if args.len() == 1 => {
            crate::repeat_api_cli::print_text(io, &ascii_record(&constants()).unwrap_or_default())
        }
        Some("native-help") if args.len() == 1 => match io.print_lines(&wire_text(NATIVE_HELP)) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure),
        },
        _ => {
            write_stderr(io, &wire_text(NATIVE_HELP));
            2
        }
    };
    io.finish(status)
}

/// The constants of the original module, from this crate. `PIN_RELATIVE` is the default pin file as this process
/// resolves it (the environment variable [`PIN_PATH_ENV`], else the pin file beside the crate's folder).
pub fn constants() -> Record {
    let mut map = Record::Object(Vec::new());
    map.set("DEFAULT_TOOL", record_text(DEFAULT_TOOL));
    map.set("PIN_RELATIVE", record_points(default_pin_path()));
    map.set("RC_OK", record_int(RC_OK));
    map.set("RC_ARGS", record_int(RC_ARGS));
    map.set("RC_ABSENT", record_int(RC_ABSENT));
    map.set("DIGEST_SOURCE", record_text(DIGEST_SOURCE));
    map.set("PIN_PATH_ENV", record_text(PIN_PATH_ENV));
    map
}

const LOAD_PIN: Signature = owner_signature!("load_pin"; ["path", "tool", "version": optional], []);
const CLASSIFY: Signature = owner_signature!("classify"; ["entry", "repo_digests"], []);
const INSPECT: Signature = owner_signature!("_inspect"; ["image_ref"], []);
const MAIN: Signature = owner_signature!("main"; ["argv": optional], []);
const SELF_TEST: Signature = owner_signature!("_self_test"; [], []);
const CONSTANTS: Signature = owner_signature!("constants"; [], []);

/// `main(argv)` with `argv` a list of strings (absent: the process's own arguments, which a transport has none of).
fn argv_of(value: &Record) -> Result<Vec<WireText>, Failure> {
    match value {
        Record::Null => Ok(Vec::new()),
        Record::Array(items) => items
            .iter()
            .map(|item| match item {
                Record::String(text) => {
                    Ok(WireText::from_code_points(text.code_points().collect()))
                }
                other => Err(Failure::builtin(
                    ErrorKind::TypeError,
                    &format!("argument of type '{}' is not iterable", other.type_name()),
                )),
            })
            .collect(),
        other => Err(Failure::builtin(
            ErrorKind::TypeError,
            &format!("'{}' object is not iterable", other.type_name()),
        )),
    }
}

/// One operation, with what it wrote to the two standard streams kept in `streams`. The transport never forwards the
/// operation's own exit: a `SystemExit` is reported as the exception it is.
pub fn evaluate_operation(
    operation: &str,
    arguments: &[(Text<'static>, Record)],
    streams: &mut Recorder,
) -> Result<Record, Failure> {
    dispatch(operation, RecordArguments::Records(arguments), streams)
}

fn dispatch(
    operation: &str,
    arguments: RecordArguments<'_>,
    streams: &mut Recorder,
) -> Result<Record, Failure> {
    match operation {
        "load_pin" => {
            let call = LOAD_PIN.bind_records(arguments)?;
            let row = load_pin(&call.get("path"), &call.get("tool"), &call.get("version"))?;
            Ok(row)
        }
        "classify" => {
            let call = CLASSIFY.bind_records(arguments)?;
            Ok(classify_fields(
                CampaignField::Open(&call.get("entry")),
                CampaignField::Open(&call.get("repo_digests")),
            )?
            .to_value())
        }
        "_inspect" => {
            let call = INSPECT.bind_records(arguments)?;
            Ok(inspect(&call.get("image_ref"))?.map_or(Record::Null, Record::Array))
        }
        "main" => {
            let call = MAIN.bind_records(arguments)?;
            let args = argv_of(&call.get("argv"))?;
            Ok(record_int(main_with(&args, streams)?))
        }
        "_self_test" => {
            SELF_TEST.bind_records(arguments)?;
            Ok(record_int(self_test(streams)?))
        }
        "constants" => {
            CONSTANTS.bind_records(arguments)?;
            Ok(constants())
        }
        other => Err(Failure::builtin(
            ErrorKind::ValueError,
            &format!("unknown operation {}", wire_text(other).repr()),
        )),
    }
}

/// The record with the streams the call wrote to attached when they are not empty.
fn with_streams(mut map: Record, streams: &Recorder) -> Record {
    if !streams.stderr.is_empty() {
        map.set("stderr", record_points(streams.stderr.clone()));
    }
    if !streams.stdout.is_empty() {
        map.set("stdout", record_points(streams.stdout.clone()));
    }
    map
}

fn evaluate_row(row: RequestRow<'_>) -> Record {
    let id = row.id_record();
    let wire = row.output();
    let mut streams = Recorder::default();
    let outcome = (|| {
        let operation = row.operation()?;
        let arguments = row.arguments()?;
        dispatch(&operation, RecordArguments::Wire(&arguments), &mut streams)
    })();
    let record = match outcome {
        Ok(value) => record_result(id, value, wire),
        Err(failure) => record_exception(id, &failure, wire),
    };
    with_streams(record, &streams)
}

fn run_jsonl(io: &mut Streams<'_>) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(
            io,
            &wire_text(&format!("[resolve_bench_tool_api] ERROR stdin: {error}\n")),
        );
        return 2;
    }
    // The transport is deliberately strict UTF-8 in and ASCII out; it is not the legacy stream behaviour.
    let text = match agent_runtime_support::encoding::decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &wire_text(&format!("[resolve_bench_tool_api] ERROR stdin: {error}\n")),
            );
            return 2;
        }
    };
    let output = on_large_stack(|| record_operation_lines(&text, evaluate_row));
    match io.print_lines(&wire_text(&output)) {
        Ok(()) => 0,
        Err(failure) => print_failed(io, &failure),
    }
}
