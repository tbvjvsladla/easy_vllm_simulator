//! `bench_reporting_api`: the Rust-only surface of the reporting and naming owners, a separate program so that the
//! four legacy command lines keep answering exactly what the originals did.
//!
//! * `evaluate-jsonl` - every function of the five original modules that a bridge or a differential check needs,
//!   as a transport. Each stdin line is `{id, operation, arguments}` where `operation` is `<owner>.<function>`
//!   (`render_report.build_md`, `doc_naming.bench_filename`, ...) or a bare function name together with an
//!   `owner` field. A line yields `{id, kind: value, value}` or `{id, kind: exception, type, message}`, plus
//!   `stderr` when the call wrote to standard error before returning or raising (the `SystemExit` of a failed
//!   `load`). Owners: `render_report`, `render_sweep_map`, `render_max_report`, `publish_benchmark_record`,
//!   `doc_naming`. Arguments follow the Python signatures (names, defaults and the `TypeError` a wrong call
//!   raises); tuples come back as JSON arrays; path arguments are relative to the working directory and the files
//!   they name are read when the operation runs. The naming exceptions are reported by their own class names
//!   (`NamingCollisionExhausted`, `NamingSourceUnreadable`), the map's by `RenderError`, the lite identity's by
//!   `LiteIdentityError`.
//!   Opt-in: `arguments_json` (each argument as raw JSON text, decoded separately) and `result_json: true` (the
//!   result as compact ASCII JSON text in `value_json`).
//! * `constants` - the module constants as one JSON object, read from this crate.
//! * `native-help` - this list.
use crate::error::ErrorKind;

use crate::bench_naming::{
    bench_filename, gpu_key, kst_tokens, measurement_ts, scan_bench_dir, KIND_DEFAULT_EXTENSIONS,
};
use crate::campaign_record::{CampaignField, CampaignRecord};
use crate::cli::{on_large_stack, write_stderr, Streams};
use crate::guidellm::Failure;
use crate::render_max_report;
use crate::render_report::{
    bench_mode_view, build_lite_md, build_md, full_measurement_config, label_path_value,
    lite_identity_with_environment, lite_measurement_config, manifest_path_labels_value,
    measurement_config_section, repetition_section, DEFAULT_RECORD_STATUS, LITE_BENCH_TOOL,
    LITE_BENCH_TOOL_VERSION_SOURCE, LITE_DECLARED_DETAIL, LITE_REPEATS_SOURCE,
    MEASUREMENT_CONFIG_KEYS, MEASUREMENT_CONFIG_TITLE,
};
use crate::render_sweep_map::{
    assert_no_ranking, build, render_markdown, FORBIDDEN_HEADERS, FORBIDDEN_KEYS,
};
use crate::repeat_api_cli::owner_signature;
use crate::repeat_api_cli::{
    ascii_record, print_failed, record_exception, record_operation_lines, record_result,
    RecordArguments, RequestRow,
};
use crate::report_support::{
    format_numeric, grep_env, grep_yaml, load_json_or_exit, read_text_or_empty, repo_root,
    Diagnostics, ReportValue,
};
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::encoding::decode_file_utf8;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::exact;
use std::ffi::OsString;

const NATIVE_HELP: &str = "bench_reporting_api Rust-only commands:\n  bench_reporting_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments} (API differential transport)\n  bench_reporting_api constants        the module constants as one JSON object\n  bench_reporting_api native-help      this text\n";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[WireText], io: &mut Streams<'_>) -> i32 {
    let command = match args {
        [command] => command.to_utf8(),
        _ => None,
    };
    run_command(command.as_deref(), io)
}

/// Process entry point. Only one exact ASCII subcommand is accepted.
pub fn run_os(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let command = match args {
        [command] => command.to_str(),
        _ => None,
    };
    run_command(command, io)
}

fn run_command(command: Option<&str>, io: &mut Streams<'_>) -> i32 {
    let status = match command {
        Some("evaluate-jsonl") => run_jsonl(io),
        Some("constants") => {
            let text = ascii_record(&constants()).unwrap_or_default();
            match io.print_encoded(text.as_bytes()) {
                Ok(()) => 0,
                Err(failure) => print_failed(io, &failure),
            }
        }
        Some("native-help") => print_lines(io, NATIVE_HELP),
        _ => {
            write_stderr(io, &wire_text(NATIVE_HELP));
            2
        }
    };
    io.finish(status)
}

/// The constants of the original modules, from this crate.
pub fn constants() -> Record {
    let mut map = Record::Object(Vec::new());
    let kinds: Vec<(&str, &str)> = KIND_DEFAULT_EXTENSIONS.to_vec();
    let mut extensions = Record::Object(Vec::new());
    for (kind, extension) in kinds {
        extensions.set(kind, Record::string(extension));
    }
    map.set("BENCH_KIND_DEFAULT_EXT", extensions);
    map.set(
        "MEASUREMENT_CONFIG_TITLE",
        Record::string(MEASUREMENT_CONFIG_TITLE),
    );
    map.set("MEASUREMENT_CONFIG_KEYS", strings(&MEASUREMENT_CONFIG_KEYS));
    map.set("LITE_BENCH_TOOL", Record::string(LITE_BENCH_TOOL));
    map.set(
        "LITE_BENCH_TOOL_VERSION_SOURCE",
        Record::string(LITE_BENCH_TOOL_VERSION_SOURCE),
    );
    map.set("LITE_DECLARED_DETAIL", Record::string(LITE_DECLARED_DETAIL));
    map.set("LITE_REPEATS_SOURCE", Record::string(LITE_REPEATS_SOURCE));
    map.set("FORBIDDEN_KEYS", strings(&FORBIDDEN_KEYS));
    map.set("FORBIDDEN_HEADERS", strings(&FORBIDDEN_HEADERS));
    map.set(
        "ENTRY_BETA",
        Record::string(crate::publish_record::ENTRY_LITE_ONLY),
    );
    map.set(
        "ENTRY_GAMMA",
        Record::string(crate::publish_record::ENTRY_DEMOTED),
    );
    map.set(
        "LITE_CERT_SOFT_KEYS",
        strings(&crate::publish_record::LITE_CERT_SOFT_KEYS),
    );
    map
}

// ── Python call binding ─────────────────────────────────────────────────────────

fn strings(values: &[&str]) -> Record {
    Record::Array(values.iter().map(|value| Record::string(value)).collect())
}

fn str_result(value: WireText) -> Record {
    Record::from_text(value)
}

fn lines_value(lines: Vec<WireText>) -> Record {
    Record::Array(lines.into_iter().map(Record::from_text).collect())
}

macro_rules! reporting_call {
    ($function:path, $convert:expr; $($name:ident = $value:expr),+ $(,)?) => {{
        let ($($name,)+) = ($($value,)+);
        $function($(&$name),+).map($convert)
    }};
}

pub fn evaluate_operation(
    operation: &str,
    arguments: &Record,
    diagnostics: &mut Diagnostics,
) -> Result<Record, Failure> {
    let Record::Object(fields) = arguments else {
        return Err(Failure::builtin(
            ErrorKind::TypeError,
            "arguments must be an object",
        ));
    };
    dispatch(operation, RecordArguments::Records(fields), diagnostics)
}

fn dispatch(
    operation: &str,
    arguments: RecordArguments<'_>,
    diagnostics: &mut Diagnostics,
) -> Result<Record, Failure> {
    let (owner, function) = operation.split_once('.').ok_or_else(|| {
        Failure::builtin(
            ErrorKind::ValueError,
            &format!(
                "operation {} is not <owner>.<function>",
                wire_text(operation).repr()
            ),
        )
    })?;
    match (owner, function) {
        ("render_report", "load") => load_operation(arguments, "[render_report]", diagnostics),
        ("render_max_report", "load") => load_operation(arguments, "[render_max]", diagnostics),
        ("publish_benchmark_record", "load") => {
            load_operation(arguments, "[publish_record]", diagnostics)
        }
        ("render_report", "na") => {
            let call =
                owner_signature!("na"; ["v", "suffix": optional], []).bind_records(arguments)?;
            let suffix = call.get_or("suffix", Record::string(""));
            let value = call.get("v");
            if value.is_missing() {
                return Ok(Record::string("N/A"));
            }
            let mut text = value.display();
            text.push_text(&suffix.display());
            Ok(str_result(text))
        }
        ("render_max_report", "na") => {
            let call = owner_signature!("na"; ["v"], []).bind_records(arguments)?;
            Ok(str_result(call.get("v").na()))
        }
        ("render_sweep_map", "_na") => {
            let call = owner_signature!("_na"; ["v"], []).bind_records(arguments)?;
            let value = call.get("v");
            Ok(if matches!(value, Record::Null) {
                Record::string("N/A")
            } else {
                value
            })
        }
        ("render_report", "fnum") => {
            let call = owner_signature!("fnum"; ["v", "fmt": optional, "suffix": optional], [])
                .bind_records(arguments)?;
            let fmt = call.get_or("fmt", Record::string("%.2f"));
            let suffix = call.get_or("suffix", Record::string(""));
            format_numeric(
                CampaignField::Open(&call.get("v")),
                CampaignField::Open(&fmt),
                CampaignField::Open(&suffix),
            )
            .map(CampaignRecord::into_open)
        }
        ("render_report", "_cell") => {
            let call = owner_signature!("_cell"; ["v"], []).bind_records(arguments)?;
            Ok(str_result(call.get("v").table_cell()))
        }
        ("publish_benchmark_record", "scalar") => {
            let call = owner_signature!("scalar"; ["v"], []).bind_records(arguments)?;
            Ok(str_result(call.get("v").yaml_scalar()))
        }
        ("render_report" | "render_max_report" | "publish_benchmark_record", "repo_root") => {
            let call = owner_signature!("repo_root"; ["start"], []).bind_records(arguments)?;
            Ok(str_result(repo_root(&call.get("start"))?))
        }
        ("render_report", "_grep_yaml") | ("render_report", "_grep_env") => {
            let is_yaml = function == "_grep_yaml";
            let call = owner_signature!(if is_yaml { "_grep_yaml" } else { "_grep_env" }; ["text", "key"], [])
            .bind_records(arguments)?;
            let (body, key) = (call.get("text"), call.get("key"));
            // `re.escape(key)` runs before `re.search(..., text)`.
            let Some(key_text) = key.as_text() else {
                return Err(Failure::builtin(
                    ErrorKind::TypeError,
                    &format!(
                        "decoding to str: need a bytes-like object, {} found",
                        key.type_name()
                    ),
                ));
            };
            let Some(body_text) = body.as_text() else {
                return Err(Failure::builtin(
                    ErrorKind::TypeError,
                    &format!(
                        "expected string or bytes-like object, got '{}'",
                        body.type_name()
                    ),
                ));
            };
            let found = if is_yaml {
                grep_yaml(&body_text, &key_text)
            } else {
                grep_env(&body_text, &key_text)
            };
            Ok(found.map_or(Record::Null, Record::from_text))
        }
        ("render_report", "_read_text") => {
            let call = owner_signature!("_read_text"; ["path"], []).bind_records(arguments)?;
            Ok(str_result(read_text_or_empty(&call.get("path"))?))
        }
        ("render_report", "manifest_path_labels") => {
            let call = owner_signature!("manifest_path_labels"; ["manifest_path"], [])
                .bind_records(arguments)?;
            manifest_path_labels_value(&call.get("manifest_path"))
        }
        ("render_report", "_label_path") => {
            let call =
                owner_signature!("_label_path"; ["value", "labels"], []).bind_records(arguments)?;
            reporting_call!(label_path_value, std::convert::identity;
                value = call.get("value"),
                labels = call.get("labels"),
            )
        }
        ("render_report", "_bench_mode_view") => {
            let call =
                owner_signature!("_bench_mode_view"; ["index", "record", "record_status"], [])
                    .bind_records(arguments)?;
            reporting_call!(bench_mode_view, str_result;
                record = call.get("record"),
                status = call.get("record_status"),
            )
        }
        ("render_report", "_repetition_section") => {
            let call = owner_signature!("_repetition_section"; ["index", "bench_mode_record", "bench_mode_status"], [])
            .bind_records(arguments)?;
            reporting_call!(repetition_section, lines_value;
                index = call.get("index"),
                record = call.get("bench_mode_record"),
                status = call.get("bench_mode_status"),
            )
        }
        ("render_report", "measurement_config_section") => {
            let call = owner_signature!("measurement_config_section"; ["values"], [])
                .bind_records(arguments)?;
            reporting_call!(measurement_config_section, lines_value; values = call.get("values"))
        }
        ("render_report", "full_measurement_config") => {
            let call = owner_signature!("full_measurement_config"; ["index", "bench_mode_record", "bench_mode_status"], [])
            .bind_records(arguments)?;
            reporting_call!(full_measurement_config, std::convert::identity;
                index = call.get("index"),
                record = call.get("bench_mode_record"),
                status = call.get("bench_mode_status"),
            )
        }
        ("render_report", "lite_measurement_config") => {
            owner_signature!("lite_measurement_config"; [], []).bind_records(arguments)?;
            lite_measurement_config::<agent_runtime_support::serde_json::Value>().map(Record::from)
        }
        ("render_report", "build_md") => {
            let call = owner_signature!("build_md"; ["index", "verdict", "roofline", "bench_mode_record": optional, "bench_mode_status": optional, "path_labels": optional], [])
            .bind_records(arguments)?;
            let record = call.get("bench_mode_record");
            let status = call.get_or("bench_mode_status", Record::string(DEFAULT_RECORD_STATUS));
            let labels = call.get("path_labels");
            reporting_call!(build_md, str_result;
                index = call.get("index"),
                verdict = call.get("verdict"),
                roofline = call.get("roofline"),
                record = record,
                status = status,
                labels = labels,
            )
        }
        ("render_report", "lite_identity") => {
            let call = owner_signature!("lite_identity"; ["raw", "environ": optional], [])
                .bind_records(arguments)?;
            let environ = call.get("environ");
            let environ = (!matches!(environ, Record::Null)).then_some(&environ);
            lite_identity_with_environment(&call.get("raw"), environ)
        }
        ("render_report", "build_lite_md") => {
            let call = owner_signature!("build_lite_md"; ["raw", "lite", "identity"], [])
                .bind_records(arguments)?;
            reporting_call!(build_lite_md, str_result;
                raw = call.get("raw"),
                lite = call.get("lite"),
                identity = call.get("identity"),
            )
        }
        ("render_sweep_map", "assert_no_ranking") => {
            let call = owner_signature!("assert_no_ranking"; ["payload", "path": optional], [])
                .bind_records(arguments)?;
            let path = call.get_or("path", Record::string("$"));
            let Some(path) = path.as_text() else {
                return Err(Failure::builtin(
                    ErrorKind::TypeError,
                    "path must be a string",
                ));
            };
            let path = path.to_utf8().unwrap_or_default();
            let payload = call.get("payload");
            assert_no_ranking(&payload, &path)?;
            Ok(Record::Null)
        }
        ("render_sweep_map", "build") => {
            let call = owner_signature!("build"; ["state", "stop"], []).bind_records(arguments)?;
            reporting_call!(build, std::convert::identity;
                state = call.get("state"),
                stop = call.get("stop"),
            )
        }
        ("render_sweep_map", "render_markdown") => {
            let call = owner_signature!("render_markdown"; ["doc"], []).bind_records(arguments)?;
            reporting_call!(render_markdown, str_result; doc = call.get("doc"))
        }
        ("render_max_report", "build_md") => {
            let call = owner_signature!("build_md"; ["idx"], []).bind_records(arguments)?;
            Ok(str_result(render_max_report::render(CampaignField::Open(
                &call.get("idx"),
            ))?))
        }
        ("publish_benchmark_record", "build_yaml") => {
            let call =
                owner_signature!("build_yaml"; ["index", "verdict"], []).bind_records(arguments)?;
            reporting_call!(crate::publish_record::build_yaml, str_result;
                index = call.get("index"),
                verdict = call.get("verdict"),
            )
        }
        ("publish_benchmark_record", "build_lite_yaml") => {
            let call = owner_signature!("build_lite_yaml"; ["meta", "lite", "measured_utc", "entry_path", "verdict_source"], [])
            .bind_records(arguments)?;
            reporting_call!(crate::publish_record::build_lite_yaml, str_result;
                meta = call.get("meta"),
                lite = call.get("lite"),
                measured = call.get("measured_utc"),
                entry = call.get("entry_path"),
                source = call.get("verdict_source"),
            )
        }
        ("doc_naming", "kst_tokens") => {
            let call =
                owner_signature!("kst_tokens"; ["generated_utc"], []).bind_records(arguments)?;
            let (token, minute, second) = kst_tokens(&call.get("generated_utc"));
            Ok(Record::Array(vec![
                str_result(token),
                str_result(minute),
                str_result(second),
            ]))
        }
        ("doc_naming", "gpu_key") => {
            let call = owner_signature!("gpu_key"; ["gpu_model"], []).bind_records(arguments)?;
            Ok(str_result(gpu_key(&call.get("gpu_model"))))
        }
        ("doc_naming", "measurement_ts") => {
            let call = owner_signature!("measurement_ts"; ["text"], []).bind_records(arguments)?;
            Ok(measurement_ts(&call.get("text"))?.map_or(Record::Null, Record::from_text))
        }
        ("doc_naming", "scan_bench_dir") => {
            let call = owner_signature!("scan_bench_dir"; ["out_dir", "kind": optional], [])
                .bind_records(arguments)?;
            let kind = call.get("kind");
            scan_bench_dir(&call.get("out_dir"), &kind)
        }
        ("doc_naming", "bench_filename") => {
            let call = owner_signature!("bench_filename"; ["kind", "meta", "generated_utc", "existing": optional, "ext": optional], [])
            .bind_records(arguments)?;
            let existing = call.get("existing");
            let ext = call.get("ext");
            Ok(str_result(bench_filename(
                &call.get("kind"),
                &call.get("meta"),
                &call.get("generated_utc"),
                &existing,
                &ext,
            )?))
        }
        _ => Err(Failure::builtin(
            ErrorKind::ValueError,
            &format!("unknown operation {}", exact::repr_str(operation)),
        )),
    }
}

fn load_operation(
    arguments: RecordArguments<'_>,
    tag: &str,
    diagnostics: &mut Diagnostics,
) -> Result<Record, Failure> {
    let call = owner_signature!("load"; ["path", "label"], []).bind_records(arguments)?;
    load_json_or_exit(&call.get("path"), tag, &call.get("label"), diagnostics)
}

// ── evaluate-jsonl ──────────────────────────────────────────────────────────────

fn evaluate_row(row: RequestRow<'_>) -> Record {
    let id = row.id_record();
    let wire = row.output();
    let mut diagnostics = Diagnostics::default();
    let outcome = (|| {
        let mut operation = row.operation()?;
        if !operation.contains('.') {
            if let Some(owner) = row.text_field("owner") {
                operation = format!("{owner}.{operation}");
            }
        }
        let arguments = row.arguments()?;
        dispatch(
            &operation,
            RecordArguments::Wire(&arguments),
            &mut diagnostics,
        )
    })();
    let mut record = match outcome {
        Ok(value) => record_result(id, value, wire),
        Err(failure) => record_exception(id, &failure, wire),
    };
    if !diagnostics.text().is_empty() {
        record.set("stderr", Record::from_text(diagnostics.text().clone()));
    }
    record
}

fn run_jsonl(io: &mut Streams<'_>) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(
            io,
            &wire_text(&format!("[bench_reporting_api] ERROR stdin: {error}\n")),
        );
        return 2;
    }
    // The transport is deliberately strict UTF-8 in and ASCII out; it is not the legacy stream behaviour.
    let text = match decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &wire_text(&format!("[bench_reporting_api] ERROR stdin: {error}\n")),
            );
            return 2;
        }
    };
    let output = on_large_stack(|| record_operation_lines(&text, evaluate_row));
    print_lines(io, &output)
}

fn print_lines(io: &mut Streams<'_>, text: &str) -> i32 {
    // Keep each line and its newline as separate writes to the stdout model.
    for line in text.split_terminator('\n') {
        if let Err(failure) = io.print_encoded(line.as_bytes()) {
            return print_failed(io, &failure);
        }
    }
    0
}
