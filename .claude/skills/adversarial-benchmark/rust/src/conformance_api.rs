//! `conformance_full_superset_lite_api`: the Rust-only surface of the conformance checker, a separate program so that
//! the `conformance_full_superset_lite` command line keeps answering exactly what the original did (it ignores its
//! arguments, `--help` included).
//!
//! * `evaluate-jsonl` - the functions of the original module as a transport. Each stdin line is
//!   `{id, operation, arguments}` where `operation` is a Python function name: `read`, `_emit`, `native_value`,
//!   `native_lite_certificate_gates`, `main`. A line yields `{id, kind: value, value}` or
//!   `{id, kind: exception, type, message}`. The operations that print (`_emit`, `main`) add a `stdout` field with
//!   everything they printed, **also when they end in an exception** (the lines printed before it are part of the
//!   behaviour). Arguments follow the Python signatures (names, and the `TypeError` a wrong call raises). Opt-in:
//!   `arguments_json` (each argument as raw JSON text, decoded separately) and `result_json: true` (the result as
//!   compact ASCII JSON text in `value_json`). There is no dispatch to any other name.
//! * `constants` - `LITE_METRIC_KEYS` and `CERT_LITE_FIELDS` as one JSON object.
//! * `native-help` - this list.
//!
//! The scripts directory (`SDIR`) is the one of the environment variable `CONFORMANCE_SCRIPTS_DIR`; an operation that
//! needs it fails with a `RuntimeError` when it is not set. The checks launch the real launchers found there.
use crate::error::ErrorKind;

use crate::campaign_record::{record_int, record_points, record_text, CampaignField};
use crate::cli::{on_large_stack, write_stderr, Streams};
use crate::conformance::{
    emit, read, Context, CERT_LITE_FIELDS, LITE_METRIC_KEYS, SCRIPTS_DIR_ENV,
};
use crate::conformance_checks;
use crate::conformance_native::{
    native_lite_certificate_gates, native_record_value, path_argument,
};
use crate::dataset_prep::Recorder;
use crate::guidellm::Failure;
use crate::repeat_api_cli::owner_signature;
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::{Record, Text};

use crate::repeat_api_cli::{
    ascii_record, print_failed, print_text, record_exception, record_operation_lines,
    record_result, record_strings, RecordArguments, RequestRow, Signature,
};

const NATIVE_HELP: &str = "conformance_full_superset_lite_api Rust-only commands:\n  conformance_full_superset_lite_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments} (API differential transport)\n  conformance_full_superset_lite_api constants        LITE_METRIC_KEYS and CERT_LITE_FIELDS as one JSON object\n  conformance_full_superset_lite_api native-help      this text\n";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[WireText], io: &mut Streams<'_>) -> i32 {
    run_with(args, Context::from_environment().as_ref(), io)
}

/// [`run`] with an explicit context (`None` = no scripts directory is known).
pub fn run_with(args: &[WireText], context: Option<&Context>, io: &mut Streams<'_>) -> i32 {
    let status = match args.first().and_then(WireText::to_utf8).as_deref() {
        Some("evaluate-jsonl") if args.len() == 1 => run_jsonl(io, context),
        Some("constants") if args.len() == 1 => {
            print_text(io, &ascii_record(&constants()).unwrap_or_default())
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

/// The module constants of the original.
pub fn constants() -> Record {
    let mut map = Record::Object(Vec::new());
    map.set("LITE_METRIC_KEYS", record_strings(&LITE_METRIC_KEYS));
    map.set("CERT_LITE_FIELDS", record_strings(&CERT_LITE_FIELDS));
    map
}

const READ: Signature = owner_signature!("read"; ["name"], []);
const EMIT: Signature = owner_signature!("_emit"; ["results"], []);
const NATIVE_VALUE: Signature = owner_signature!("native_value"; ["operation", "arguments"], []);
const NATIVE_LITE_CERTIFICATE_GATES: Signature =
    owner_signature!("native_lite_certificate_gates"; [], []);
const MAIN: Signature = owner_signature!("main"; [], []);

/// What one operation produced: its value or the exception it raised, and (for the operations that print) the
/// text it wrote to standard output, whichever way it ended.
pub struct Evaluation {
    pub result: Result<Record, Failure>,
    pub stdout: Option<WireText>,
}

fn needs(context: Option<&Context>) -> Result<&Context, Failure> {
    context.ok_or_else(|| {
        Failure::builtin(
            ErrorKind::RuntimeError,
            &format!(
                "{SCRIPTS_DIR_ENV} is not set: the scripts directory of the checks is unknown"
            ),
        )
    })
}

fn silent(result: Result<Record, Failure>) -> Evaluation {
    Evaluation {
        result,
        stdout: None,
    }
}

/// One operation of the original module.
pub fn evaluate_operation(
    operation: &str,
    arguments: &[(Text<'static>, Record)],
    context: Option<&Context>,
) -> Evaluation {
    dispatch(operation, RecordArguments::Records(arguments), context)
}

fn dispatch(
    operation: &str,
    arguments: RecordArguments<'_>,
    context: Option<&Context>,
) -> Evaluation {
    match operation {
        "read" => silent((|| {
            let call = READ.bind_records(arguments)?;
            let name = path_argument(&call.get("name")).map_err(|raised| raised.into_failure())?;
            let text = read(needs(context)?, &name).map_err(|raised| raised.into_failure())?;
            Ok(text.map_or(Record::Null, |text| record_text(&text)))
        })()),
        "_emit" => {
            let mut console = Recorder::default();
            let result = (|| {
                let call = EMIT.bind_records(arguments)?;
                emit(&call.get("results"), &mut console)
                    .map(Record::Bool)
                    .map_err(|raised| raised.into_failure())
            })();
            Evaluation {
                result,
                stdout: Some(console.stdout),
            }
        }
        "native_value" => silent((|| {
            let call = NATIVE_VALUE.bind_records(arguments)?;
            native_record_value(
                needs(context)?,
                CampaignField::Open(&call.get("operation")),
                CampaignField::Open(&call.get("arguments")),
            )
            .map(record_points)
            .map_err(|raised| raised.into_failure())
        })()),
        "native_lite_certificate_gates" => silent((|| {
            NATIVE_LITE_CERTIFICATE_GATES.bind_records(arguments)?;
            native_lite_certificate_gates(needs(context)?)
                .map(Record::Bool)
                .map_err(|raised| raised.into_failure())
        })()),
        "main" => {
            let mut console = Recorder::default();
            let result = (|| {
                MAIN.bind_records(arguments)?;
                conformance_checks::main(needs(context)?, &mut console)
                    .map(record_int)
                    .map_err(|raised| raised.into_failure())
            })();
            Evaluation {
                result,
                stdout: Some(console.stdout),
            }
        }
        other => silent(Err(Failure::builtin(
            ErrorKind::ValueError,
            &format!("unknown operation {}", wire_text(other).repr()),
        ))),
    }
}

/// `json.dumps(value, ensure_ascii=True, separators=(',', ':'))`: the form the expected values of the timing
/// harness are written in.
pub fn compact_json(value: &Record, out: &mut String) -> Result<(), String> {
    out.push_str(
        &crate::json_stream::render_compact_ascii(value)
            .map_err(|failure| failure.line().to_utf8().unwrap_or_default())?,
    );
    Ok(())
}

fn is_printing(operation: &str) -> bool {
    matches!(operation, "_emit" | "main")
}

fn with_stdout(mut record: Record, stdout: Option<WireText>) -> Record {
    if let Some(text) = stdout {
        record.set("stdout", record_points(text));
    }
    record
}

fn evaluate_row(row: RequestRow<'_>, context: Option<&Context>) -> Record {
    let id = row.id_record();
    let wire = row.output();
    let prepared = row
        .operation()
        .and_then(|operation| row.arguments().map(|arguments| (operation, arguments)));
    let (operation, arguments) = match prepared {
        Ok(parts) => parts,
        Err(failure) => return record_exception(id, &failure, wire),
    };
    let evaluation = dispatch(&operation, RecordArguments::Wire(&arguments), context);
    let stdout = if is_printing(&operation) {
        evaluation.stdout
    } else {
        None
    };
    let record = match evaluation.result {
        Ok(value) => record_result(id, value, wire),
        Err(failure) => record_exception(id, &failure, wire),
    };
    with_stdout(record, stdout)
}

fn run_jsonl(io: &mut Streams<'_>, context: Option<&Context>) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(
            io,
            &wire_text(&format!(
                "[conformance_full_superset_lite_api] ERROR stdin: {error}\n"
            )),
        );
        return 2;
    }
    // The transport is deliberately strict UTF-8 in and ASCII out; it is not the legacy stream behaviour.
    let text = match agent_runtime_support::encoding::decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &wire_text(&format!(
                    "[conformance_full_superset_lite_api] ERROR stdin: {error}\n"
                )),
            );
            return 2;
        }
    };
    let output = on_large_stack(|| record_operation_lines(&text, |row| evaluate_row(row, context)));
    match io.print_lines(&wire_text(&output)) {
        Ok(()) => 0,
        Err(failure) => print_failed(io, &failure),
    }
}
