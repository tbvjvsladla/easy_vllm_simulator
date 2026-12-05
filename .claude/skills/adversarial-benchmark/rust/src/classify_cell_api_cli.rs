//! `classify_cell_api`: the Rust-only surface of the classifier, a separate program so that the `classify_cell` command
//! line keeps answering exactly what the original did.
//!
//! * `evaluate-jsonl` - every public and needed private function of the original module as a differential and bridge
//!   transport. Each stdin line is `{id, operation, arguments}`; each yields one line `{id, kind: value, value}` or
//!   `{id, kind: exception, type, message}` (`ClassifyError` keeps its own `type`). A row also carries `"stderr": text`
//!   when the call wrote warnings to stderr (the original's `sys.stderr.write`), so a batch keeps them apart.
//!   Operations: `classify`, `events_node_plan`, `scan_node_events`, `correlate_nodes`, `kill_events_in_window`,
//!   `events_scan_summary`, `bench_mode_record_path`, `read_bench_mode_record`, `write_bench_mode_record`,
//!   `read_cell_lite`, `classify_bench_mode`, `declared_lite_record`, `bench_mode_kind`, `resolve_self_node` and the
//!   helpers `_utc`, `_iso`, `_path_segment`, `_newest_event_ts`, `_miss_source`, `_read_events`, `_scan_desc`,
//!   `_bench_mode_record`, `_node_identity_resolver`, `_node_role_contract`, and `constants`. Arguments follow the Python
//!   signatures (names, defaults and the `TypeError` a wrong call raises); path arguments are relative to the
//!   process's working directory and the files they name are read or written when the operation runs.
//!   Opt-in: `arguments_json` (each argument as raw JSON text, decoded separately) and `result_json: true` (the result
//!   as compact ASCII JSON text in `value_json`), so the envelope never adds depth to a deep document.
//! * **datetime transport**: JSON has no `datetime`. An argument or result that is one is the object
//!   `{"datetime_utc": "<isoformat>"}` (an aware ISO-8601 text the original's `_utc` accepts; results are written as
//!   `datetime.isoformat()` of the UTC value, `+00:00`). `started`, `ended`, `lo`, `hi` and the result of `_utc` and
//!   `_newest_event_ts` use it; `None` is `null`. A value of any other type where the original expects a `datetime`
//!   raises the `TypeError` Python's arithmetic raises.
//! * **owners** (`OPEN_S3`): operations that ask `node_identity.sh` or `node_role_contract` need
//!   `CLASSIFY_CELL_SCRIPTS_DIR` (or the installed layout, or `EASY_VLLM_SOURCE_ROOT`); the role contract is the
//!   native `role-contract` library (the owner file is only looked up, `isfile`); a missing configuration is the named
//!   `ClassifyCellConfigurationError`.
//! * `constants` - the module constants as one JSON object, read from this crate.
//! * `self-test` - the original's own checks, run for real against the installed owners.
//! * `native-help` - this list.
use crate::error::ErrorKind;

use crate::campaign_record::CampaignField;
use crate::classify_cell::{
    bench_mode_kind_field, bench_mode_record_path, classify, classify_bench_mode, constants,
    correlate_nodes, declared_lite_record, events_node_plan, events_scan_summary,
    kill_window_events, newest_event_field, parse_event_utc, path_segment, read_bench_mode_record,
    read_cell_lite, read_events, scan_node_events, write_bench_mode_record, BenchModeFields,
    BenchModeRequest, Diagnostics, Moment,
};
use crate::classify_cell_owner::Owners;
use crate::classify_cell_selftest::run_self_test;
use crate::cli::{on_large_stack, write_stderr, Streams};
use crate::guidellm::Failure;
use crate::repeat_api_cli::owner_signature;
use crate::repeat_api_cli::{
    ascii_record, print_failed, print_text, record_exception, record_operation_lines,
    record_result, wire_load_failure, BoundRecords, RecordArguments, RequestRow, Signature,
};
use crate::report_support::ReportValue;
use crate::utc::UtcInstant;
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::encoding::decode_file_utf8;
use agent_runtime_support::json::wire::{self, Record};

const NATIVE_HELP: &str = "classify_cell_api Rust-only commands:\n  classify_cell_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments} (API differential transport)\n  classify_cell_api constants        the module constants as one JSON object\n  classify_cell_api self-test        the original's own checks, run against the installed owners (CLASSIFY_CELL_SCRIPTS_DIR)\n  classify_cell_api native-help      this text\n";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[WireText], owners: &Owners, io: &mut Streams<'_>) -> i32 {
    let status = match args.first().and_then(WireText::to_utf8).as_deref() {
        Some("evaluate-jsonl") if args.len() == 1 => run_jsonl(owners, io),
        Some("constants") if args.len() == 1 => {
            print_text(io, &ascii_record(&constants()).unwrap_or_default())
        }
        Some("self-test") if args.len() == 1 => {
            let report = on_large_stack(|| run_self_test(owners));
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

// ── Python call binding ─────────────────────────────────────────────────────────

const CLASSIFY: Signature = owner_signature!("classify"; ["serve_rc", "measure_rc", "kill_hits", "events_scanned", "correlation": optional, "lite": optional], []);
const KILL_EVENTS_IN_WINDOW: Signature = owner_signature!("kill_events_in_window"; ["event_lines", "started", "ended", "tolerance_s": optional], []);
const CORRELATE_NODES: Signature = owner_signature!("correlate_nodes"; ["node_scans", "lo", "hi", "tolerance_s": optional, "cross_node_tolerance_s": optional, "cross_node_tolerance_source": optional], []);
const EVENTS_SCAN_SUMMARY: Signature = owner_signature!("events_scan_summary"; ["scan_doc"], []);
const BENCH_MODE_RECORD_PATH: Signature =
    owner_signature!("bench_mode_record_path"; ["sweep_index_path"], []);
const READ_BENCH_MODE_RECORD: Signature = owner_signature!("read_bench_mode_record"; ["sweep_index_path", "index_doc", "record_path": optional], []);
const WRITE_BENCH_MODE_RECORD: Signature =
    owner_signature!("write_bench_mode_record"; ["sweep_index_path", "record"], []);
const READ_CELL_LITE: Signature = owner_signature!("read_cell_lite"; ["raw_path", "started"], []);
const CLASSIFY_BENCH_MODE: Signature = owner_signature!("classify_bench_mode"; ["index", "event_lines", "events_scanned", "tolerance_s": optional, "node_scans": optional, "plan": optional, "cross_node_tolerance_s": optional, "cross_node_tolerance_source": optional], []);
const DECLARED_LITE_RECORD: Signature = owner_signature!("declared_lite_record"; ["detail"], []);
const BENCH_MODE_KIND: Signature = owner_signature!("bench_mode_kind"; ["record"], []);
const EVENTS_NODE_PLAN: Signature = owner_signature!("events_node_plan"; ["topology", "measured_node": optional, "measured_node_source": optional, "manifest_path": optional, "repo": optional], []);
const SCAN_NODE_EVENTS: Signature = owner_signature!("scan_node_events"; ["repo", "plan"], []);
const RESOLVE_SELF_NODE: Signature = owner_signature!("resolve_self_node"; ["repo"], []);
const PATH_SEGMENT: Signature = owner_signature!("_path_segment"; ["value"], []);
const UTC: Signature = owner_signature!("_utc"; ["value", "field"], []);
const ISO: Signature = owner_signature!("_iso"; ["ts"], []);
const NEWEST_EVENT_TS: Signature = owner_signature!("_newest_event_ts"; ["lines"], []);
const MISS_SOURCE: Signature =
    owner_signature!("_miss_source"; ["correlation", "events_scanned"], []);
const READ_EVENTS: Signature = owner_signature!("_read_events"; ["paths"], []);
const SCAN_DESC: Signature = owner_signature!("_scan_desc"; ["scans", "plan"], []);
const BENCH_MODE_RECORD: Signature = owner_signature!("_bench_mode_record"; ["mode", "source", "reason": optional, "reason_source": optional, "repetition": optional, "kill_hits": optional, "correlation": optional, "events_scan": optional], []);
const NODE_IDENTITY_RESOLVER: Signature = owner_signature!("_node_identity_resolver"; [], []);
const NODE_ROLE_CONTRACT: Signature = owner_signature!("_node_role_contract"; [], []);
const CONSTANTS: Signature = owner_signature!("constants"; [], []);

/// The default `tolerance_s=0`.
static ZERO: std::sync::LazyLock<Record> = std::sync::LazyLock::new(|| Record::int(0));

fn pair(first: Record, second: Record) -> Record {
    Record::Array(vec![first, second])
}

/// `{"datetime_utc": text}` for an instant.
fn datetime_value(instant: UtcInstant) -> Record {
    let mut map = Record::Object(Vec::new());
    map.set("datetime_utc", Record::string(&instant.iso_text()));
    map
}

fn instant_or_none(instant: Option<UtcInstant>) -> Record {
    instant.map_or(Record::Null, datetime_value)
}

/// A `datetime` argument: the transport object, else a value of another type (which fails where Python's arithmetic on
/// it would - see [`Moment`]).
fn datetime_argument(value: CampaignField<'_>) -> Result<Moment, Failure> {
    if value.is_object() && value.length() == Some(1) {
        if let Some(text) = value.get("datetime_utc") {
            return parse_event_utc(text, "datetime_utc").map(Moment::At);
        }
    }
    Ok(Moment::Other(value.type_name()))
}

/// One operation of the module by name, with the arguments as a Python call gives them. Warnings the call writes to
/// stderr are appended to `diagnostics`.
pub fn evaluate_operation(
    operation: &str,
    arguments: &Record,
    owners: &Owners,
    diagnostics: &mut Diagnostics,
) -> Result<Record, Failure> {
    dispatch(
        operation,
        RecordArguments::Records(arguments.members()),
        owners,
        diagnostics,
    )
}

fn dispatch(
    operation: &str,
    arguments: RecordArguments<'_>,
    owners: &Owners,
    diagnostics: &mut Diagnostics,
) -> Result<Record, Failure> {
    match operation {
        "classify" => {
            let call: BoundRecords<'_> = CLASSIFY.bind_records(arguments)?;
            classify(
                &call.get("serve_rc"),
                &call.get("measure_rc"),
                &call.get("kill_hits"),
                &call.get("events_scanned"),
                &call.get("correlation"),
                &call.get("lite"),
            )
        }
        "kill_events_in_window" => {
            let call = KILL_EVENTS_IN_WINDOW.bind_records(arguments)?;
            let tolerance = call.get_or("tolerance_s", Record::int(0));
            let started = datetime_argument(CampaignField::Open(&call.get("started")))?;
            let ended = datetime_argument(CampaignField::Open(&call.get("ended")))?;
            kill_window_events(
                CampaignField::Open(&call.get("event_lines")),
                started,
                ended,
                &tolerance,
            )
        }
        "correlate_nodes" => {
            let call = CORRELATE_NODES.bind_records(arguments)?;
            let lo = datetime_argument(CampaignField::Open(&call.get("lo")))?;
            let hi = datetime_argument(CampaignField::Open(&call.get("hi")))?;
            let (hits, correlation, per_node) = correlate_nodes(
                &call.get("node_scans"),
                lo,
                hi,
                &call.get_or("tolerance_s", Record::int(0)),
                &call.get("cross_node_tolerance_s"),
                &call.get("cross_node_tolerance_source"),
            )?;
            Ok(Record::Array(vec![
                Record::Array(hits),
                Record::string(correlation),
                Record::Array(per_node),
            ]))
        }
        "events_scan_summary" => {
            let call = EVENTS_SCAN_SUMMARY.bind_records(arguments)?;
            events_scan_summary(&call.get("scan_doc"))
        }
        "bench_mode_record_path" => {
            let call = BENCH_MODE_RECORD_PATH.bind_records(arguments)?;
            Ok(Record::from_text(bench_mode_record_path(
                &call.get("sweep_index_path"),
            )?))
        }
        "read_bench_mode_record" => {
            let call = READ_BENCH_MODE_RECORD.bind_records(arguments)?;
            read_bench_mode_record(
                &call.get("sweep_index_path"),
                &call.get("index_doc"),
                &call.get("record_path"),
            )
        }
        "write_bench_mode_record" => {
            let call = WRITE_BENCH_MODE_RECORD.bind_records(arguments)?;
            Ok(Record::from_text(write_bench_mode_record(
                &call.get("sweep_index_path"),
                &call.get("record"),
            )?))
        }
        "read_cell_lite" => {
            let call = READ_CELL_LITE.bind_records(arguments)?;
            let started = call.get("started");
            let started = if matches!(started, Record::Null) {
                None
            } else {
                Some(datetime_argument(CampaignField::Open(&started))?)
            };
            read_cell_lite(&call.get("raw_path"), started)
        }
        "classify_bench_mode" => {
            let call = CLASSIFY_BENCH_MODE.bind_records(arguments)?;
            let tolerance = call.get_or("tolerance_s", (*ZERO).clone());
            classify_bench_mode(&BenchModeRequest {
                index: &call.get("index"),
                event_lines: &call.get("event_lines"),
                events_scanned: &call.get("events_scanned"),
                tolerance_s: &tolerance,
                node_scans: &call.get("node_scans"),
                plan: &call.get("plan"),
                cross_node_tolerance_s: &call.get("cross_node_tolerance_s"),
                cross_node_tolerance_source: &call.get("cross_node_tolerance_source"),
            })
        }
        "declared_lite_record" => {
            let call = DECLARED_LITE_RECORD.bind_records(arguments)?;
            declared_lite_record(&call.get("detail"))
        }
        "bench_mode_kind" => {
            let call = BENCH_MODE_KIND.bind_records(arguments)?;
            Ok(Record::string(bench_mode_kind_field(CampaignField::Open(
                &call.get("record"),
            ))))
        }
        "events_node_plan" => {
            let call = EVENTS_NODE_PLAN.bind_records(arguments)?;
            events_node_plan(
                &call.get("topology"),
                &call.get("measured_node"),
                &call.get("measured_node_source"),
                &call.get("manifest_path"),
                &call.get("repo"),
                owners,
            )
        }
        "scan_node_events" => {
            let call = SCAN_NODE_EVENTS.bind_records(arguments)?;
            scan_node_events(&call.get("repo"), &call.get("plan"), diagnostics)
        }
        "resolve_self_node" => {
            let call = RESOLVE_SELF_NODE.bind_records(arguments)?;
            let (node, source) = owners.resolve_self_node(&call.get("repo"))?;
            Ok(pair(
                node.map_or(Record::Null, Record::from_text),
                Record::from_text(source),
            ))
        }
        "_path_segment" => {
            let call = PATH_SEGMENT.bind_records(arguments)?;
            Ok(Record::Bool(path_segment(&call.get("value"))))
        }
        "_utc" => {
            let call = UTC.bind_records(arguments)?;
            let field = call.get("field").display().to_utf8().unwrap_or_default();
            Ok(datetime_value(parse_event_utc(
                CampaignField::Open(&call.get("value")),
                &field,
            )?))
        }
        "_iso" => {
            let call = ISO.bind_records(arguments)?;
            let ts = call.get("ts");
            if matches!(ts, Record::Null) {
                return Ok(Record::Null);
            }
            match datetime_argument(CampaignField::Open(&ts))? {
                Moment::At(instant) => Ok(Record::string(&instant.evaluated_text())),
                Moment::Other(type_name) => Err(Failure::builtin(
                    ErrorKind::AttributeError,
                    &format!("'{type_name}' object has no attribute 'strftime'"),
                )),
            }
        }
        "_newest_event_ts" => {
            let call = NEWEST_EVENT_TS.bind_records(arguments)?;
            Ok(instant_or_none(newest_event_field(CampaignField::Open(
                &call.get("lines"),
            ))?))
        }
        "_miss_source" => {
            let call = MISS_SOURCE.bind_records(arguments)?;
            let miss = classify_miss_source(&call.get("correlation"), &call.get("events_scanned"))?;
            Ok(Record::from_text(miss))
        }
        "_read_events" => {
            let call = READ_EVENTS.bind_records(arguments)?;
            let paths = call.get("paths");
            let paths = ReportValue::items(&paths)?;
            let (lines, scanned) = read_events(&paths, diagnostics)?;
            Ok(pair(Record::Array(lines), Record::Array(scanned)))
        }
        "_scan_desc" => {
            let call = SCAN_DESC.bind_records(arguments)?;
            let mut files: Vec<Record> = Vec::new();
            let scans = call.get("scans");
            for scan in ReportValue::items(&scans)?.iter() {
                if let Some(found) = scan
                    .checked_field("files")?
                    .filter(|found| found.is_truthy())
                {
                    files.extend(ReportValue::items(found)?.iter().cloned());
                }
            }
            if files.is_empty() {
                Ok(pair(Record::Array(files), Record::string("none")))
            } else {
                let files = Record::Array(files);
                let text = CampaignField::Open(&files).join_text(",")?;
                Ok(pair(files, Record::from_text(text)))
            }
        }
        "_bench_mode_record" => {
            let call = BENCH_MODE_RECORD.bind_records(arguments)?;
            let mut fields = BenchModeFields::new(call.get("mode"), call.get("source"));
            fields.reason = call.get("reason");
            fields.reason_source = call.get("reason_source");
            fields.repetition = call.get("repetition");
            fields.kill_hits = call.get("kill_hits");
            fields.correlation = call.get_or("correlation", Record::string("not_applicable"));
            fields.events_scan = call.get("events_scan");
            Ok(fields.into_record())
        }
        "_node_identity_resolver" => {
            NODE_IDENTITY_RESOLVER.bind_records(arguments)?;
            Ok(owners
                .node_identity_resolver()?
                .map_or(Record::Null, Record::from_text))
        }
        "_node_role_contract" => {
            // The module itself cannot cross a JSON boundary: the answer is whether the original would have one.
            NODE_ROLE_CONTRACT.bind_records(arguments)?;
            Ok(Record::Bool(owners.open_role_contract()?.is_some()))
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

/// `_miss_source` is private to the original module; the operation exposes it through the cell classification's own
/// use (not-scanned / correlation-unavailable / correlation-miss).
fn classify_miss_source(
    correlation: &Record,
    events_scanned: &Record,
) -> Result<WireText, Failure> {
    crate::classify_cell::miss_source(correlation, events_scanned)
}

// ── evaluate-jsonl ──────────────────────────────────────────────────────────────

fn evaluate_row(row: RequestRow<'_>, owners: &Owners) -> Record {
    let id = row.id_record();
    let wire = row.output();
    let mut diagnostics = Diagnostics::default();
    let outcome = (|| {
        let operation = row.operation()?;
        let arguments = row.arguments()?;
        dispatch(
            &operation,
            RecordArguments::Wire(&arguments),
            owners,
            &mut diagnostics,
        )
    })();
    let mut record = match outcome {
        Ok(value) => record_result(id, value, wire),
        Err(failure) => record_exception(id, &failure, wire),
    };
    if !diagnostics.stderr.is_empty() {
        record.set("stderr", Record::from_text(diagnostics.stderr));
    }
    record
}

fn run_jsonl(owners: &Owners, io: &mut Streams<'_>) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(
            io,
            &wire_text(&format!("[classify_cell_api] ERROR stdin: {error}\n")),
        );
        return 2;
    }
    // The transport is deliberately strict UTF-8 in and ASCII out; it is not the legacy stream behaviour.
    let text = match decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &wire_text(&format!("[classify_cell_api] ERROR stdin: {error}\n")),
            );
            return 2;
        }
    };
    let output = on_large_stack(|| record_operation_lines(&text, |row| evaluate_row(row, owners)));
    match io.print_lines(&wire_text(&output)) {
        Ok(()) => 0,
        Err(failure) => print_failed(io, &failure),
    }
}

/// A row decoded for the timing harness: JSON text -> value (kept for symmetry with the other `*_api` programs).
pub fn decode_row(line: &str) -> Result<Record, Failure> {
    wire::from_str(line)
        .map(|doc| Record::decode(doc.root()))
        .map_err(|error| wire_load_failure(&error))
}
