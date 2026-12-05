//! `resolve_topology_api`: the Rust-only surface of the topology resolver, a separate program so that the
//! `resolve_topology` command line keeps answering exactly what the original did.
//!
//! * `evaluate-jsonl` - the functions of the original module as a transport. Each stdin line is
//!   `{id, operation, arguments}` where `operation` is a Python function name: `_manifests`,
//!   `_manifest_topology_line`, `_run`, `resolve`. A line yields `{id, kind: value, value}` or
//!   `{id, kind: exception, type, message}`. Arguments follow the Python signatures (names, defaults and the
//!   `TypeError` a wrong call raises). Tuples come back as JSON arrays (`_run` is `[code, stdout, stderr]`, `resolve`
//!   is `[rc, topology, why]`). `resolve` runs the checkout's real parity owner as a process; the interpreter is the
//!   `python` argument when it is truthy, else `RESOLVE_TOPOLOGY_PYTHON` (default `python3`). Opt-in:
//!   `arguments_json` (each argument as raw JSON text, decoded separately) and `result_json: true` (the result as
//!   compact ASCII JSON text in `value_json`). There is no network access and no dispatch to any other name.
//! * `constants` - the module constants as one JSON object, read from this crate.
//! * `native-help` - this list.
use crate::error::ErrorKind;

use crate::campaign_record::{record_int, record_points, record_text, CampaignField};
use crate::cli::{on_large_stack, write_stderr, Streams};
use crate::guidellm::Failure;
use crate::repeat_api_cli::owner_signature;
use crate::repeat_api_cli::{
    ascii_record, print_failed, record_exception, record_operation_lines, record_result,
    RecordArguments, RequestRow, Signature,
};
use crate::resolve_topology::{
    manifest_topology_field, manifests_of, resolve_fields, run as run_command, ResolveContext,
    DEFAULT_PYTHON, EXIT_OK, EXIT_UNRESOLVED, EXIT_UNTERRAFORMED, EXIT_USAGE, PARITY_REL,
    PYTHON_ENV, TAG,
};
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::{Record, Text};

const NATIVE_HELP: &str = "resolve_topology_api Rust-only commands:\n  resolve_topology_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments} (API differential transport)\n  resolve_topology_api constants        the module constants as one JSON object\n  resolve_topology_api native-help      this text\n";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[WireText], io: &mut Streams<'_>) -> i32 {
    run_with(args, &ResolveContext::from_environment(), io)
}

/// [`run`] with an explicit context (the interpreter of the owner when a call names none).
pub fn run_with(args: &[WireText], context: &ResolveContext, io: &mut Streams<'_>) -> i32 {
    let status = match args.first().and_then(WireText::to_utf8).as_deref() {
        Some("evaluate-jsonl") if args.len() == 1 => run_jsonl(io, context),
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

/// The constants of the original module, from this crate (the two environment names are this port's).
pub fn constants() -> Record {
    let mut map = Record::Object(Vec::new());
    map.set("EXIT_OK", record_int(EXIT_OK));
    map.set("EXIT_USAGE", record_int(EXIT_USAGE));
    map.set("EXIT_UNTERRAFORMED", record_int(EXIT_UNTERRAFORMED));
    map.set("EXIT_UNRESOLVED", record_int(EXIT_UNRESOLVED));
    map.set("PARITY_REL", record_text(PARITY_REL));
    map.set("TAG", record_text(TAG));
    map.set("PYTHON_ENV", record_text(PYTHON_ENV));
    map.set("DEFAULT_PYTHON", record_text(DEFAULT_PYTHON));
    map
}

const MANIFESTS: Signature = owner_signature!("_manifests"; ["repo"], []);
const MANIFEST_TOPOLOGY_LINE: Signature = owner_signature!("_manifest_topology_line"; ["path"], []);
const RUN: Signature = owner_signature!("_run"; ["argv", "timeout": optional], []);
const RESOLVE: Signature = owner_signature!("resolve"; ["repo", "python": optional], []);
const CONSTANTS: Signature = owner_signature!("constants"; [], []);

/// The default of `_run`'s `timeout` parameter.
const DEFAULT_TIMEOUT_SECONDS: i64 = 60;

/// One operation of the original module.
pub fn evaluate_operation(
    operation: &str,
    arguments: &[(Text<'static>, Record)],
    context: &ResolveContext,
) -> Result<Record, Failure> {
    dispatch(operation, RecordArguments::Records(arguments), context)
}

fn dispatch(
    operation: &str,
    arguments: RecordArguments<'_>,
    context: &ResolveContext,
) -> Result<Record, Failure> {
    match operation {
        "_manifests" => {
            let call = MANIFESTS.bind_records(arguments)?;
            let found = manifests_of(&crate::ospath::fspath_field(CampaignField::Open(
                &call.get("repo"),
            ))?);
            Ok(Record::Array(
                found.into_iter().map(record_points).collect(),
            ))
        }
        "_manifest_topology_line" => {
            let call = MANIFEST_TOPOLOGY_LINE.bind_records(arguments)?;
            Ok(
                manifest_topology_field(CampaignField::Open(&call.get("path")))?
                    .map_or(Record::Null, record_points),
            )
        }
        "_run" => {
            let call = RUN.bind_records(arguments)?;
            let default = record_int(DEFAULT_TIMEOUT_SECONDS);
            let timeout = call.get_or("timeout", default);
            Ok(run_command(&call.get("argv"), &timeout)?.to_value())
        }
        "resolve" => {
            let call = RESOLVE.bind_records(arguments)?;
            let resolved = resolve_fields(
                CampaignField::Open(&call.get("repo")),
                CampaignField::Open(&call.get("python")),
                context,
            )?;
            Ok(Record::Array(vec![
                record_int(resolved.code),
                resolved.topology.into_open(),
                record_points(resolved.why),
            ]))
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

fn evaluate_row(row: RequestRow<'_>, context: &ResolveContext) -> Record {
    let id = row.id_record();
    let wire = row.output();
    let outcome = (|| {
        let operation = row.operation()?;
        let arguments = row.arguments()?;
        dispatch(&operation, RecordArguments::Wire(&arguments), context)
    })();
    match outcome {
        Ok(value) => record_result(id, value, wire),
        Err(failure) => record_exception(id, &failure, wire),
    }
}

fn run_jsonl(io: &mut Streams<'_>, context: &ResolveContext) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(
            io,
            &wire_text(&format!("[resolve_topology_api] ERROR stdin: {error}\n")),
        );
        return 2;
    }
    // The transport is deliberately strict UTF-8 in and ASCII out; it is not the legacy stream behaviour.
    let text = match agent_runtime_support::encoding::decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &wire_text(&format!("[resolve_topology_api] ERROR stdin: {error}\n")),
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
