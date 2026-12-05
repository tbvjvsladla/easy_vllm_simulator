//! `lite_metrics_api`: the Rust-only surface of the lite metrics contract, a separate program so that the
//! `lite_metrics` command line keeps answering exactly what the original did.
//!
//! * `evaluate-jsonl` - every public and needed private operation of the original module as a differential and bridge
//!   transport. Each stdin line is `{id, operation, arguments}`; each yields one line `{id, kind: value, value}` or
//!   `{id, kind: exception, type, message}` (`SystemExit` is its own `type`). Operations: `gen_tps_from_bench`,
//!   `accept_len_from_bench`, `cold_ttft_ms`, `parse_engine_log`, `node_capacity`, `render_single`, `render_multi`,
//!   `build`, `judge_lite`, `read_lite_verdict`, `_load_json`, `_num`, `_requests_ok`, `_verdict` and `constants`.
//!   Arguments follow the Python signatures (names and the `TypeError` a wrong call raises); path arguments are
//!   relative to the process's working directory and the files they name are read when the operation runs.
//!   Opt-in: `arguments_json` (each argument as raw JSON text, decoded separately) and `result_json: true` (the result
//!   as compact ASCII JSON text in `value_json`), so the envelope never adds depth to a deep document.
//! * `constants` - the module constants as one JSON object, read from this crate.
//! * `self-test` - native checks of the core operations and of the owner's D1 fixture (`LITE_METRICS_FIXTURE`).
//! * `native-help` - this list.
use crate::error::ErrorKind;

use crate::campaign_record::CampaignField;
use crate::cli::{on_large_stack, write_stderr, Streams};
use crate::guidellm::Failure;
use crate::lite_metrics::{
    accept_len_from_bench, build_reading, cold_ttft_ms, gen_tps_from_bench, judge_lite, load_json,
    node_capacity, number_or_none, parse_engine_log, read_lite_verdict_record, render_multi,
    render_single, requests_ok, verdict_record, CONNECT_ERROR_PATTERN, GIB, INITIAL_TEST_FAILED,
    KV_PATTERNS, KV_TOKENS_PATTERN, LITE_EXIT_CODES, LITE_VERDICT_NAMES, NONTORCH_PATTERN,
    VERDICT_SOURCE, WEIGHTS_PATTERN,
};
use crate::lite_metrics_selftest::run_self_test;
use crate::repeat_api_cli::owner_signature;
use crate::repeat_api_cli::{
    ascii_record, print_failed, print_text, record_exception, record_operation_lines,
    record_result, BoundRecords, RecordArguments, RequestRow, Signature,
};
use crate::report_support::ReportValue;
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::Record;

const NATIVE_HELP: &str = "lite_metrics_api Rust-only commands:\n  lite_metrics_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments} (API differential transport)\n  lite_metrics_api constants        the module constants as one JSON object\n  lite_metrics_api self-test        native checks of the core operations and the owner's D1 fixture (LITE_METRICS_FIXTURE)\n  lite_metrics_api native-help      this text\n";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[WireText], io: &mut Streams<'_>) -> i32 {
    let status = match args.first().and_then(WireText::to_utf8).as_deref() {
        Some("evaluate-jsonl") if args.len() == 1 => run_jsonl(io),
        Some("constants") if args.len() == 1 => {
            print_text(io, &ascii_record(&constants()).unwrap_or_default())
        }
        Some("self-test") if args.len() == 1 => {
            let report = run_self_test(std::env::var_os("LITE_METRICS_FIXTURE"));
            match io.print_lines(&wire_text(&report.stdout)) {
                Ok(()) => {
                    write_stderr(io, &wire_text(&report.stderr));
                    report.exit_code
                }
                Err(failure) => print_failed(io, &failure),
            }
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
    let mut exits = Record::Object(Vec::new());
    for (name, code) in LITE_EXIT_CODES {
        exits.set(name, Record::int(code));
    }
    let mut map = Record::Object(Vec::new());
    map.set("GIB", Record::Float(GIB));
    map.set("LITE_VERDICTS", record_strings(&LITE_VERDICT_NAMES));
    map.set("LITE_EXIT", exits);
    map.set("_KV_PATTERNS", record_strings(&KV_PATTERNS));
    map.set("_KV_TOKENS_PAT", Record::string(KV_TOKENS_PATTERN));
    map.set("_WEIGHTS_PAT", Record::string(WEIGHTS_PATTERN));
    map.set("_NONTORCH_PAT", Record::string(NONTORCH_PATTERN));
    map.set("_INITIAL_TEST_FAILED", Record::string(INITIAL_TEST_FAILED));
    map.set("_CONNECT_ERROR_RE", Record::string(CONNECT_ERROR_PATTERN));
    map.set("VERDICT_SOURCE", Record::string(VERDICT_SOURCE));
    map
}

fn record_strings(values: &[&str]) -> Record {
    Record::Array(values.iter().map(|value| Record::string(value)).collect())
}

// ── Python call binding ─────────────────────────────────────────────────────────

const GEN_TPS: Signature = owner_signature!("gen_tps_from_bench"; ["bench"], []);
const ACCEPT_LEN: Signature = owner_signature!("accept_len_from_bench"; ["bench", "leg"], []);
const COLD_TTFT: Signature = owner_signature!("cold_ttft_ms"; ["bench_cold"], []);
const PARSE_ENGINE_LOG: Signature = owner_signature!("parse_engine_log"; ["path"], []);
const NODE_CAPACITY: Signature =
    owner_signature!("node_capacity"; ["node", "engine", "is_master"], []);
const RENDER_SINGLE: Signature = owner_signature!("render_single"; ["gen", "gen_src", "ttft", "cap", "kv_gib", "gpu_total_gib"], []);
const RENDER_MULTI: Signature =
    owner_signature!("render_multi"; ["gen", "ttft", "caps", "kv_gib"], []);
const BUILD: Signature = owner_signature!("build"; ["raw"], []);
const JUDGE_LITE: Signature = owner_signature!("judge_lite"; ["raw", "built"], []);
const READ_LITE_VERDICT: Signature = owner_signature!("read_lite_verdict"; ["raw"], []);
const LOAD_JSON: Signature = owner_signature!("_load_json"; ["path"], []);
const NUM: Signature = owner_signature!("_num"; ["v"], []);
const REQUESTS_OK: Signature = owner_signature!("_requests_ok"; ["bench", "expected"], []);
const VERDICT: Signature = owner_signature!("_verdict"; ["v", "reasons"], []);
const CONSTANTS: Signature = owner_signature!("constants"; [], []);

fn pair(first: Record, second: Record) -> Record {
    Record::Array(vec![first, second])
}

/// One operation of the module by name, with the arguments as a Python call gives them.
pub fn evaluate_operation(operation: &str, arguments: &Record) -> Result<Record, Failure> {
    dispatch(operation, RecordArguments::Records(arguments.members()))
}

fn dispatch(operation: &str, arguments: RecordArguments<'_>) -> Result<Record, Failure> {
    match operation {
        "gen_tps_from_bench" => {
            let call: BoundRecords<'_> = GEN_TPS.bind_records(arguments)?;
            Ok(match gen_tps_from_bench(&call.get("bench"))? {
                Some(gen) => pair(
                    Record::Float(gen.tokens_per_second),
                    Record::string(gen.source.label()),
                ),
                None => pair(Record::Null, Record::Null),
            })
        }
        "accept_len_from_bench" => {
            let call = ACCEPT_LEN.bind_records(arguments)?;
            Ok(
                match accept_len_from_bench(&call.get("bench"), &call.get("leg"))? {
                    Some(accept) => pair(accept.value(), Record::from_text(accept.source)),
                    None => pair(Record::Null, Record::Null),
                },
            )
        }
        "cold_ttft_ms" => {
            let call = COLD_TTFT.bind_records(arguments)?;
            Ok(cold_ttft_ms(&call.get("bench_cold"))?.map_or(Record::Null, Record::Float))
        }
        "parse_engine_log" => {
            let call = PARSE_ENGINE_LOG.bind_records(arguments)?;
            Ok(parse_engine_log(&call.get("path"))?.to_value())
        }
        "node_capacity" => {
            let call = NODE_CAPACITY.bind_records(arguments)?;
            Ok(node_capacity(
                &call.get("node"),
                &call.get("engine"),
                &call.get("is_master"),
            )?
            .to_value())
        }
        "render_single" => {
            let call = RENDER_SINGLE.bind_records(arguments)?;
            Ok(Record::from_text(render_single(
                &call.get("gen"),
                &call.get("cap"),
                &call.get("ttft"),
                &call.get("kv_gib"),
                &call.get("gpu_total_gib"),
            )?))
        }
        "render_multi" => {
            let call = RENDER_MULTI.bind_records(arguments)?;
            Ok(Record::from_text(render_multi(
                &call.get("gen"),
                &call.get("ttft"),
                &call.get("caps"),
                &call.get("kv_gib"),
            )?))
        }
        "build" => {
            let call = BUILD.bind_records(arguments)?;
            Ok(build_reading(CampaignField::Open(&call.get("raw")))?.to_value())
        }
        "judge_lite" => {
            let call = JUDGE_LITE.bind_records(arguments)?;
            Ok(judge_lite(&call.get("raw"), &call.get("built"))?.to_value())
        }
        "read_lite_verdict" => {
            let call = READ_LITE_VERDICT.bind_records(arguments)?;
            Ok(
                read_lite_verdict_record(CampaignField::Open(&call.get("raw")))
                    .map_or(Record::Null, |verdict| Record::string(verdict.label())),
            )
        }
        "_load_json" => {
            let call = LOAD_JSON.bind_records(arguments)?;
            Ok(load_json(&call.get("path"))?.unwrap_or(Record::Null))
        }
        "_num" => {
            let call = NUM.bind_records(arguments)?;
            Ok(number_or_none(&call.get("v"))?.map_or(Record::Null, Record::Float))
        }
        "_requests_ok" => {
            let call = REQUESTS_OK.bind_records(arguments)?;
            Ok(requests_ok(&call.get("bench"), &call.get("expected"))?.to_value())
        }
        "_verdict" => {
            let call = VERDICT.bind_records(arguments)?;
            verdict_record(&call.get("v"), &call.get("reasons"))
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

// ── evaluate-jsonl ──────────────────────────────────────────────────────────────

fn evaluate_row(row: RequestRow<'_>) -> Record {
    let id = row.id_record();
    let wire = row.output();
    let outcome = (|| {
        let operation = row.operation()?;
        let arguments = row.arguments()?;
        dispatch(&operation, RecordArguments::Wire(&arguments))
    })();
    match outcome {
        Ok(value) => record_result(id, value, wire),
        Err(failure) => record_exception(id, &failure, wire),
    }
}

fn run_jsonl(io: &mut Streams<'_>) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(
            io,
            &wire_text(&format!("[lite_metrics_api] ERROR stdin: {error}\n")),
        );
        return 2;
    }
    // The transport is deliberately strict UTF-8 in and ASCII out; it is not the legacy stream behaviour.
    let text = match agent_runtime_support::encoding::decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &wire_text(&format!("[lite_metrics_api] ERROR stdin: {error}\n")),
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
