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

use crate::bench_naming::{
    bench_filename, gpu_key, kst_tokens, measurement_ts, scan_bench_dir, KIND_DEFAULT_EXTENSIONS,
};
use crate::campaign_record::CampaignRecord;
use crate::cli::{on_large_stack, write_stderr, Streams};
use crate::guidellm::Failure;
use agent_runtime_support::text::CodePointString as PyStr;
use crate::pyvalue::{PyDict, PyValue};
use crate::render_max_report;
use crate::render_report::{
    bench_mode_view, build_lite_md, build_md, full_measurement_config, label_path_value,
    lite_identity_compat, lite_measurement_config, manifest_path_labels_value,
    measurement_config_section, repetition_section, DEFAULT_RECORD_STATUS, LITE_BENCH_TOOL,
    LITE_BENCH_TOOL_VERSION_SOURCE, LITE_DECLARED_DETAIL, LITE_REPEATS_SOURCE,
    MEASUREMENT_CONFIG_KEYS, MEASUREMENT_CONFIG_TITLE,
};
use crate::render_sweep_map::{
    assert_no_ranking, build, render_markdown, FORBIDDEN_HEADERS, FORBIDDEN_KEYS,
};
use crate::repeat_api_cli::{
    exception_record, operation_lines, print_failed, strings, value_record, Bound, CallArguments,
    RequestRow, Signature,
};
use crate::report_support::{
    format_numeric, grep_env, grep_yaml, load_json_or_exit, na_with_suffix, native_inputs,
    read_text_or_empty, repo_root, table_cell, yaml_scalar, Diagnostics,
};
use agent_runtime_support::repr_text::exact;
use agent_runtime_support::text::decode_file_utf8;
use std::ffi::OsString;

const NATIVE_HELP: &str = "bench_reporting_api Rust-only commands:\n  bench_reporting_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments} (API differential transport)\n  bench_reporting_api constants        the module constants as one JSON object\n  bench_reporting_api native-help      this text\n";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[PyStr], io: &mut Streams<'_>) -> i32 {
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
            let text = constants().dumps_ascii().unwrap_or_default();
            match io.print_encoded(text.as_bytes()) {
                Ok(()) => 0,
                Err(failure) => print_failed(io, &failure),
            }
        }
        Some("native-help") => print_lines(io, NATIVE_HELP),
        _ => {
            write_stderr(io, &PyStr::new(NATIVE_HELP));
            2
        }
    };
    io.finish(status)
}

/// The constants of the original modules, from this crate.
pub fn constants() -> PyValue {
    let mut map = PyDict::new();
    let kinds: Vec<(&str, &str)> = KIND_DEFAULT_EXTENSIONS.to_vec();
    let mut extensions = PyDict::new();
    for (kind, extension) in kinds {
        extensions.set(kind, PyValue::str(extension));
    }
    map.set("BENCH_KIND_DEFAULT_EXT", PyValue::Dict(extensions));
    map.set(
        "MEASUREMENT_CONFIG_TITLE",
        PyValue::str(MEASUREMENT_CONFIG_TITLE),
    );
    map.set("MEASUREMENT_CONFIG_KEYS", strings(&MEASUREMENT_CONFIG_KEYS));
    map.set("LITE_BENCH_TOOL", PyValue::str(LITE_BENCH_TOOL));
    map.set(
        "LITE_BENCH_TOOL_VERSION_SOURCE",
        PyValue::str(LITE_BENCH_TOOL_VERSION_SOURCE),
    );
    map.set("LITE_DECLARED_DETAIL", PyValue::str(LITE_DECLARED_DETAIL));
    map.set("LITE_REPEATS_SOURCE", PyValue::str(LITE_REPEATS_SOURCE));
    map.set("FORBIDDEN_KEYS", strings(&FORBIDDEN_KEYS));
    map.set("FORBIDDEN_HEADERS", strings(&FORBIDDEN_HEADERS));
    map.set(
        "ENTRY_BETA",
        PyValue::str(crate::publish_record::ENTRY_LITE_ONLY),
    );
    map.set(
        "ENTRY_GAMMA",
        PyValue::str(crate::publish_record::ENTRY_DEMOTED),
    );
    map.set(
        "LITE_CERT_SOFT_KEYS",
        strings(&crate::publish_record::LITE_CERT_SOFT_KEYS),
    );
    PyValue::Dict(map)
}

// ── Python call binding ─────────────────────────────────────────────────────────

const fn signature(function: &'static str, positional: &'static [&'static str]) -> Signature {
    Signature {
        function,
        positional,
        keyword_only: &[],
        optional: &[],
    }
}

const fn with_defaults(
    function: &'static str,
    positional: &'static [&'static str],
    optional: &'static [&'static str],
) -> Signature {
    Signature {
        function,
        positional,
        keyword_only: &[],
        optional,
    }
}

/// The argument as given, or `default` when the call left it out.
fn given(call: &Bound<'_>, arguments: CallArguments<'_>, name: &str, default: PyValue) -> PyValue {
    if arguments.contains(name) {
        call.get(name)
    } else {
        default
    }
}

fn text(value: &str) -> PyValue {
    PyValue::str(value)
}

fn str_result(value: PyStr) -> PyValue {
    PyValue::Str(value)
}

fn lines_value(lines: Vec<PyStr>) -> PyValue {
    PyValue::List(lines.into_iter().map(PyValue::Str).collect())
}

/// One operation of one owner, with the arguments as a Python call gives them. Whatever the call wrote to
/// standard error is appended to `diagnostics`.
// Wire fields feed the report layouts directly. In-process fixtures can still supply
// non-JSON values through their existing library API.
macro_rules! reporting_call {
    ($function:path, $convert:expr; $($name:ident = $value:expr),+ $(,)?) => {{
        let ($($name,)+) = ($($value,)+);
        match ($($name.open(),)+) {
            ($(Ok($name),)+) => $function($(&$name),+).map($convert),
            ($($name,)+) => {
                let ($($name,)+) = ($($name.map_or_else(std::convert::identity, |record| CampaignRecord::Open(record).into_wire()),)+);
                match native_inputs([$(&$name),+]) {
                    Some([$($name),+]) => $function($(&$name),+).map($convert),
                    None => $function($(&$name),+).map($convert),
                }
            }
        }
    }};
}

macro_rules! reporting_value {
    ($function:path; $($name:ident = $value:expr),+ $(,)?) => {{
        let ($($name,)+) = ($($value,)+);
        match ($($name.open(),)+) {
            ($(Ok($name),)+) => $function($(&$name),+)
                .map(|result| CampaignRecord::Open(result).into_wire()),
            ($($name,)+) => {
                let ($($name,)+) = ($($name.map_or_else(std::convert::identity, |record| CampaignRecord::Open(record).into_wire()),)+);
                match native_inputs([$(&$name),+]) {
                    Some([$($name),+]) => $function($(&$name),+).map(PyValue::from),
                    None => $function($(&$name),+),
                }
            }
        }
    }};
}

fn report_default(
    call: &Bound<'_>,
    arguments: CallArguments<'_>,
    name: &str,
    default: &str,
) -> CampaignRecord {
    if arguments.contains(name) {
        call.record(name)
    } else {
        CampaignRecord::from_text(PyStr::new(default))
    }
}

pub fn evaluate_operation(
    operation: &str,
    arguments: &PyDict,
    diagnostics: &mut Diagnostics,
) -> Result<PyValue, Failure> {
    dispatch(operation, CallArguments::Compat(arguments), diagnostics)
}

fn dispatch(
    operation: &str,
    arguments: CallArguments<'_>,
    diagnostics: &mut Diagnostics,
) -> Result<PyValue, Failure> {
    let (owner, function) = operation.split_once('.').ok_or_else(|| {
        Failure::new(
            "ValueError",
            &format!(
                "operation {} is not <owner>.<function>",
                PyStr::new(operation).repr()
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
                with_defaults("na", &["v", "suffix"], &["suffix"]).bind_arguments(arguments)?;
            let suffix = given(&call, arguments, "suffix", text(""));
            Ok(str_result(na_with_suffix(call.get_ref("v"), &suffix)))
        }
        ("render_max_report", "na") => {
            let call = signature("na", &["v"]).bind_arguments(arguments)?;
            Ok(str_result(render_max_report::na_compat(call.get_ref("v"))))
        }
        ("render_sweep_map", "_na") => {
            let call = signature("_na", &["v"]).bind_arguments(arguments)?;
            let value = call.get("v");
            Ok(if matches!(value.peel(), PyValue::None) {
                text("N/A")
            } else {
                value
            })
        }
        ("render_report", "fnum") => {
            let call = with_defaults("fnum", &["v", "fmt", "suffix"], &["fmt", "suffix"])
                .bind_arguments(arguments)?;
            let fmt = report_default(&call, arguments, "fmt", "%.2f");
            let suffix = report_default(&call, arguments, "suffix", "");
            format_numeric(call.record("v").value(), fmt.value(), suffix.value())
                .map(CampaignRecord::into_wire)
        }
        ("render_report", "_cell") => {
            let call = signature("_cell", &["v"]).bind_arguments(arguments)?;
            Ok(str_result(table_cell(call.get_ref("v"))))
        }
        ("publish_benchmark_record", "scalar") => {
            let call = signature("scalar", &["v"]).bind_arguments(arguments)?;
            Ok(str_result(yaml_scalar(call.get_ref("v"))))
        }
        ("render_report" | "render_max_report" | "publish_benchmark_record", "repo_root") => {
            let call = signature("repo_root", &["start"]).bind_arguments(arguments)?;
            Ok(str_result(repo_root(call.get_ref("start"))?))
        }
        ("render_report", "_grep_yaml") | ("render_report", "_grep_env") => {
            let is_yaml = function == "_grep_yaml";
            let call = signature(
                if is_yaml { "_grep_yaml" } else { "_grep_env" },
                &["text", "key"],
            )
            .bind_arguments(arguments)?;
            let (body, key) = (call.get("text"), call.get("key"));
            // `re.escape(key)` runs before `re.search(..., text)`.
            let PyValue::Str(key) = key.peel() else {
                return Err(Failure::new(
                    "TypeError",
                    &format!(
                        "decoding to str: need a bytes-like object, {} found",
                        key.type_name()
                    ),
                ));
            };
            let PyValue::Str(body) = body.peel() else {
                return Err(Failure::new(
                    "TypeError",
                    &format!(
                        "expected string or bytes-like object, got '{}'",
                        body.type_name()
                    ),
                ));
            };
            let found = if is_yaml {
                grep_yaml(body, key)
            } else {
                grep_env(body, key)
            };
            Ok(found.map_or(PyValue::None, PyValue::Str))
        }
        ("render_report", "_read_text") => {
            let call = signature("_read_text", &["path"]).bind_arguments(arguments)?;
            Ok(str_result(read_text_or_empty(call.get_ref("path"))?))
        }
        ("render_report", "manifest_path_labels") => {
            let call =
                signature("manifest_path_labels", &["manifest_path"]).bind_arguments(arguments)?;
            manifest_path_labels_value(call.get_ref("manifest_path"))
        }
        ("render_report", "_label_path") => {
            let call = signature("_label_path", &["value", "labels"]).bind_arguments(arguments)?;
            reporting_value!(label_path_value;
                value = call.record("value"),
                labels = call.record("labels"),
            )
        }
        ("render_report", "_bench_mode_view") => {
            let call = signature("_bench_mode_view", &["index", "record", "record_status"])
                .bind_arguments(arguments)?;
            reporting_call!(bench_mode_view, str_result;
                record = call.record("record"),
                status = call.record("record_status"),
            )
        }
        ("render_report", "_repetition_section") => {
            let call = signature(
                "_repetition_section",
                &["index", "bench_mode_record", "bench_mode_status"],
            )
            .bind_arguments(arguments)?;
            reporting_call!(repetition_section, lines_value;
                index = call.record("index"),
                record = call.record("bench_mode_record"),
                status = call.record("bench_mode_status"),
            )
        }
        ("render_report", "measurement_config_section") => {
            let call =
                signature("measurement_config_section", &["values"]).bind_arguments(arguments)?;
            reporting_call!(measurement_config_section, lines_value; values = call.record("values"))
        }
        ("render_report", "full_measurement_config") => {
            let call = signature(
                "full_measurement_config",
                &["index", "bench_mode_record", "bench_mode_status"],
            )
            .bind_arguments(arguments)?;
            reporting_value!(full_measurement_config;
                index = call.record("index"),
                record = call.record("bench_mode_record"),
                status = call.record("bench_mode_status"),
            )
        }
        ("render_report", "lite_measurement_config") => {
            signature("lite_measurement_config", &[]).bind_arguments(arguments)?;
            lite_measurement_config::<agent_runtime_support::serde_json::Value>().map(PyValue::from)
        }
        ("render_report", "build_md") => {
            let call = with_defaults(
                "build_md",
                &[
                    "index",
                    "verdict",
                    "roofline",
                    "bench_mode_record",
                    "bench_mode_status",
                    "path_labels",
                ],
                &["bench_mode_record", "bench_mode_status", "path_labels"],
            )
            .bind_arguments(arguments)?;
            let record = call.record("bench_mode_record");
            let status =
                report_default(&call, arguments, "bench_mode_status", DEFAULT_RECORD_STATUS);
            let labels = call.record("path_labels");
            reporting_call!(build_md, str_result;
                index = call.record("index"),
                verdict = call.record("verdict"),
                roofline = call.record("roofline"),
                record = record,
                status = status,
                labels = labels,
            )
        }
        ("render_report", "lite_identity") => {
            let call = with_defaults("lite_identity", &["raw", "environ"], &["environ"])
                .bind_arguments(arguments)?;
            let environ = given(&call, arguments, "environ", PyValue::None);
            let environ = (!matches!(environ.peel(), PyValue::None)).then_some(&environ);
            lite_identity_compat(call.get_ref("raw"), environ)
        }
        ("render_report", "build_lite_md") => {
            let call = signature("build_lite_md", &["raw", "lite", "identity"])
                .bind_arguments(arguments)?;
            reporting_call!(build_lite_md, str_result;
                raw = call.record("raw"),
                lite = call.record("lite"),
                identity = call.record("identity"),
            )
        }
        ("render_sweep_map", "assert_no_ranking") => {
            let call = with_defaults("assert_no_ranking", &["payload", "path"], &["path"])
                .bind_arguments(arguments)?;
            let path = given(&call, arguments, "path", text("$"));
            let PyValue::Str(path) = path.peel() else {
                return Err(Failure::new("TypeError", "path must be a string"));
            };
            let path = path.to_utf8().unwrap_or_default();
            let payload = call.record("payload");
            match payload.open() {
                Ok(payload) => assert_no_ranking(&payload, &path)?,
                Err(payload) => match native_inputs([&payload]) {
                    Some([payload]) => assert_no_ranking(&payload, &path)?,
                    None => assert_no_ranking(&payload, &path)?,
                },
            }
            Ok(PyValue::None)
        }
        ("render_sweep_map", "build") => {
            let call = signature("build", &["state", "stop"]).bind_arguments(arguments)?;
            reporting_value!(build;
                state = call.record("state"),
                stop = call.record("stop"),
            )
        }
        ("render_sweep_map", "render_markdown") => {
            let call = signature("render_markdown", &["doc"]).bind_arguments(arguments)?;
            reporting_call!(render_markdown, str_result; doc = call.record("doc"))
        }
        ("render_max_report", "build_md") => {
            let call = signature("build_md", &["idx"]).bind_arguments(arguments)?;
            Ok(str_result(render_max_report::build_md_compat(
                call.get_ref("idx"),
            )?))
        }
        ("publish_benchmark_record", "build_yaml") => {
            let call = signature("build_yaml", &["index", "verdict"]).bind_arguments(arguments)?;
            reporting_call!(crate::publish_record::build_yaml, str_result;
                index = call.record("index"),
                verdict = call.record("verdict"),
            )
        }
        ("publish_benchmark_record", "build_lite_yaml") => {
            let call = signature(
                "build_lite_yaml",
                &[
                    "meta",
                    "lite",
                    "measured_utc",
                    "entry_path",
                    "verdict_source",
                ],
            )
            .bind_arguments(arguments)?;
            reporting_call!(crate::publish_record::build_lite_yaml, str_result;
                meta = call.record("meta"),
                lite = call.record("lite"),
                measured = call.record("measured_utc"),
                entry = call.record("entry_path"),
                source = call.record("verdict_source"),
            )
        }
        ("doc_naming", "kst_tokens") => {
            let call = signature("kst_tokens", &["generated_utc"]).bind_arguments(arguments)?;
            let (token, minute, second) = kst_tokens(call.get_ref("generated_utc"));
            Ok(PyValue::Tuple(vec![
                str_result(token),
                str_result(minute),
                str_result(second),
            ]))
        }
        ("doc_naming", "gpu_key") => {
            let call = signature("gpu_key", &["gpu_model"]).bind_arguments(arguments)?;
            Ok(str_result(gpu_key(call.get_ref("gpu_model"))))
        }
        ("doc_naming", "measurement_ts") => {
            let call = signature("measurement_ts", &["text"]).bind_arguments(arguments)?;
            Ok(measurement_ts(call.get_ref("text"))?.map_or(PyValue::None, PyValue::Str))
        }
        ("doc_naming", "scan_bench_dir") => {
            let call = with_defaults("scan_bench_dir", &["out_dir", "kind"], &["kind"])
                .bind_arguments(arguments)?;
            let kind = given(&call, arguments, "kind", PyValue::None);
            Ok(PyValue::Dict(scan_bench_dir(
                call.get_ref("out_dir"),
                &kind,
            )?))
        }
        ("doc_naming", "bench_filename") => {
            let call = with_defaults(
                "bench_filename",
                &["kind", "meta", "generated_utc", "existing", "ext"],
                &["existing", "ext"],
            )
            .bind_arguments(arguments)?;
            let existing = given(&call, arguments, "existing", PyValue::None);
            let ext = given(&call, arguments, "ext", PyValue::None);
            Ok(str_result(bench_filename(
                call.get_ref("kind"),
                call.get_ref("meta"),
                call.get_ref("generated_utc"),
                &existing,
                &ext,
            )?))
        }
        _ => Err(Failure::new(
            "ValueError",
            &format!("unknown operation {}", exact::repr_str(operation)),
        )),
    }
}

fn load_operation(
    arguments: CallArguments<'_>,
    tag: &str,
    diagnostics: &mut Diagnostics,
) -> Result<PyValue, Failure> {
    let call = signature("load", &["path", "label"]).bind_arguments(arguments)?;
    load_json_or_exit(
        call.get_ref("path"),
        tag,
        call.get_ref("label"),
        diagnostics,
    )
}

// ── evaluate-jsonl ──────────────────────────────────────────────────────────────

fn evaluate_row(row: RequestRow<'_>) -> PyValue {
    let id = row.id();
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
            CallArguments::Wire(&arguments),
            &mut diagnostics,
        )
    })();
    let mut record = match outcome {
        Ok(value) => value_record(id, value, wire),
        Err(failure) => exception_record(id, &failure, wire),
    };
    if !diagnostics.text().is_empty() {
        if let PyValue::Dict(fields) = &mut record {
            fields.set("stderr", PyValue::Str(diagnostics.text().clone()));
        }
    }
    record
}

fn run_jsonl(io: &mut Streams<'_>) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(
            io,
            &PyStr::new(&format!("[bench_reporting_api] ERROR stdin: {error}\n")),
        );
        return 2;
    }
    // The transport is deliberately strict UTF-8 in and ASCII out; it is not the legacy stream behaviour.
    let text = match decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &PyStr::new(&format!("[bench_reporting_api] ERROR stdin: {error}\n")),
            );
            return 2;
        }
    };
    let output = on_large_stack(|| operation_lines(&text, true, evaluate_row));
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
