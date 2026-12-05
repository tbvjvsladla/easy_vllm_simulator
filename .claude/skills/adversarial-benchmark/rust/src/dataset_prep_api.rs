//! `dataset_prep_api`: the Rust-only surface of the dataset axis, a separate program so that the `dataset_prep` command
//! line keeps answering exactly what the original did.
//!
//! * `evaluate-jsonl` - every function of the original module as a transport. Each stdin line is
//!   `{id, operation, arguments}` where `operation` is a Python function name: `_load_spec`, `_dir_digest`,
//!   `column_mapper_arg`, `data_arg`, `target_rows`, `cmd_prepare`, `cmd_slice`, `cmd_synthetic_sidecar`, `main`,
//!   `_self_test`, `_die`. A line yields `{id, kind: value, value}` or `{id, kind: exception, type, message}`, plus
//!   `stderr` (and `stdout`) when the call wrote to those streams before returning or raising - the `SystemExit` of
//!   a refused input has its message there. Arguments follow the Python signatures (names, defaults and the
//!   `TypeError` a wrong call raises); `cmd_*` take the `argparse.Namespace` as an object of attributes; `_dir_digest`
//!   takes the folder as text (the wire form of a `pathlib.Path`). Tuples come back as JSON arrays. Paths are
//!   relative to the working directory and the files they name are read when the operation runs. A command that
//!   starts a child process lets it share this program's standard output.
//!   Opt-in: `arguments_json` (each argument as raw JSON text, decoded separately) and `result_json: true` (the
//!   result as compact ASCII JSON text in `value_json`).
//! * `constants` - the module constants as one JSON object, read from this crate.
//! * `native-help` - this list.
use crate::error::ErrorKind;

use crate::campaign_record::CampaignField;
use crate::cli::{on_large_stack, write_stderr, Streams};
use crate::dataset_commands::{cmd_prepare, cmd_slice, cmd_synthetic_sidecar, Namespace};
use crate::dataset_prep::{
    die, dir_digest, load_spec, target_record_rows, Console, Recorder, OUTPUT_COUNT_COL, PREP_META,
    PREP_NAME, PROMPT_COUNT_COL,
};
use crate::dataset_prep_cli::main_with;
use crate::dataset_prep_selftest::self_test;
use crate::guidellm::Failure;
use crate::repeat_api_cli::owner_signature;
use crate::repeat_api_cli::{
    ascii_record, print_failed, record_exception, record_operation_lines, record_result,
    BoundRecords, RecordArguments, RequestRow, Signature,
};
use crate::report_support::ReportValue;
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::Record;

const NATIVE_HELP: &str = "dataset_prep_api Rust-only commands:\n  dataset_prep_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments} (API differential transport)\n  dataset_prep_api constants        the module constants as one JSON object\n  dataset_prep_api native-help      this text\n";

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

/// The constants of the original module, from this crate.
pub fn constants() -> Record {
    let mut map = Record::Object(Vec::new());
    map.set("PREP_NAME", Record::string(PREP_NAME));
    map.set("PREP_META", Record::string(PREP_META));
    map.set("PROMPT_COUNT_COL", Record::string(PROMPT_COUNT_COL));
    map.set("OUTPUT_COUNT_COL", Record::string(OUTPUT_COUNT_COL));
    map
}

const LOAD_SPEC: Signature = owner_signature!("_load_spec"; ["path"], []);
const DIR_DIGEST: Signature = owner_signature!("_dir_digest"; ["d"], []);
const COLUMN_MAPPER_ARG: Signature =
    owner_signature!("column_mapper_arg"; ["spec", "with_counts"], []);
const DATA_ARG: Signature = owner_signature!("data_arg"; ["kind", "path"], []);
const TARGET_ROWS: Signature = owner_signature!("target_rows"; ["rows", "input_len"], []);
const COMMAND_PREPARE: Signature = owner_signature!("cmd_prepare"; ["a"], []);
const COMMAND_SLICE: Signature = owner_signature!("cmd_slice"; ["a"], []);
const COMMAND_SYNTHETIC_SIDECAR: Signature = owner_signature!("cmd_synthetic_sidecar"; ["a"], []);
const MAIN: Signature = owner_signature!("main"; ["argv": optional], []);
const SELF_TEST: Signature = owner_signature!("_self_test"; [], []);
const DIE: Signature = owner_signature!("_die"; ["rc", "msg"], []);
const CONSTANTS: Signature = owner_signature!("constants"; [], []);

/// `cmd(a)`: the attributes of the namespace; anything but an object has none of them.
fn with_namespace(
    call: &BoundRecords<'_>,
    first_attribute: &str,
    command: impl FnOnce(&Namespace<'_>) -> Result<i32, Failure>,
) -> Result<Record, Failure> {
    match call.get("a") {
        fields @ Record::Object(_) => Ok(Record::int(command(&Namespace(&fields))?.into())),
        other => Err(Failure::builtin(
            ErrorKind::AttributeError,
            &format!(
                "'{}' object has no attribute '{first_attribute}'",
                other.type_name()
            ),
        )),
    }
}

/// `main(argv)` with `argv` a list of strings (absent: the process's own arguments, which a transport has none of).
fn argv_of(value: &Record) -> Result<Vec<WireText>, Failure> {
    match value {
        Record::Null => Ok(Vec::new()),
        Record::Array(items) => items
            .iter()
            .map(|item| {
                item.as_text().ok_or_else(|| {
                    Failure::builtin(
                        ErrorKind::TypeError,
                        &format!("argument of type '{}' is not iterable", item.type_name()),
                    )
                })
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
    arguments: &Record,
    streams: &mut Recorder,
) -> Result<Record, Failure> {
    evaluate_arguments(
        operation,
        RecordArguments::Records(arguments.members()),
        streams,
    )
}

fn evaluate_arguments(
    operation: &str,
    arguments: RecordArguments<'_>,
    streams: &mut Recorder,
) -> Result<Record, Failure> {
    match operation {
        "_load_spec" => {
            let call = LOAD_SPEC.bind_records(arguments)?;
            load_spec(CampaignField::Open(&call.get("path")), streams).map(|spec| spec.into_open())
        }
        "_dir_digest" => {
            let call = DIR_DIGEST.bind_records(arguments)?;
            Ok(Record::string(&dir_digest(CampaignField::Open(
                &call.get("d"),
            ))?))
        }
        "column_mapper_arg" => {
            let call = COLUMN_MAPPER_ARG.bind_records(arguments)?;
            let spec = call.get("spec");
            Ok(Record::from_text(crate::dataset_prep::column_mapper(
                CampaignField::Open(&spec),
                call.get("with_counts").is_truthy(),
            )?))
        }
        "data_arg" => {
            let call = DATA_ARG.bind_records(arguments)?;
            let kind = call.get("kind");
            let path = call.get("path");
            Ok(Record::from_text(crate::dataset_prep::dataset_argument(
                CampaignField::Open(&kind),
                CampaignField::Open(&path),
            )?))
        }
        "target_rows" => {
            let call = TARGET_ROWS.bind_records(arguments)?;
            target_record_rows(&call.get("rows"), &call.get("input_len"))
        }
        "cmd_prepare" => {
            let call = COMMAND_PREPARE.bind_records(arguments)?;
            with_namespace(&call, "spec", |namespace| cmd_prepare(namespace, streams))
        }
        "cmd_slice" => {
            let call = COMMAND_SLICE.bind_records(arguments)?;
            with_namespace(&call, "spec", |namespace| cmd_slice(namespace, streams))
        }
        "cmd_synthetic_sidecar" => {
            let call = COMMAND_SYNTHETIC_SIDECAR.bind_records(arguments)?;
            with_namespace(&call, "input_len", |namespace| {
                cmd_synthetic_sidecar(namespace, streams)
            })
        }
        "main" => {
            let call = MAIN.bind_records(arguments)?;
            let args = argv_of(&call.get("argv"))?;
            Ok(Record::int(main_with(&args, streams)?.into()))
        }
        "_self_test" => {
            SELF_TEST.bind_records(arguments)?;
            Ok(Record::int(self_test(streams)?.into()))
        }
        "_die" => {
            let call = DIE.bind_records(arguments)?;
            let message = call.get("msg").display();
            let code = call.get("rc");
            let failure = match code {
                Record::Integer(number) => match number.parse::<i32>() {
                    Ok(code) => die(streams, code, &message),
                    Err(_) => {
                        streams.error(&wire_text(&format!("[dataset_prep] {}\n", message.repr())));
                        Failure::ExitReason(number.to_string().into())
                    }
                },
                other => {
                    let mut text = wire_text("[dataset_prep] ");
                    text.push_text(&message);
                    text.push_str("\n");
                    streams.error(&text);
                    Failure::ExitReason(other.display().to_string())
                }
            };
            Err(failure)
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
fn with_streams(mut record: Record, streams: &Recorder) -> Record {
    if !streams.stderr.is_empty() {
        record.set("stderr", Record::from_text(streams.stderr.clone()));
    }
    if !streams.stdout.is_empty() {
        record.set("stdout", Record::from_text(streams.stdout.clone()));
    }
    record
}

fn evaluate_row(row: RequestRow<'_>) -> Record {
    let id = row.id_record();
    let wire = row.output();
    let mut streams = Recorder::default();
    let outcome = (|| {
        let operation = row.operation()?;
        let args = row.arguments()?;
        evaluate_arguments(&operation, RecordArguments::Wire(&args), &mut streams)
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
            &wire_text(&format!("[dataset_prep_api] ERROR stdin: {error}\n")),
        );
        return 2;
    }
    let text = match agent_runtime_support::encoding::decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &wire_text(&format!("[dataset_prep_api] ERROR stdin: {error}\n")),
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
