//! The operations that read one JSON document (a file, an argument or standard input) and print a value from it or
//! derive a line or a file from it. Each is one former inline program; the document's shape is whatever the
//! program tolerated, so a document of an unexpected type fails exactly where the original's expression did.
use crate::error::ErrorKind;

use super::document::{
    left_justified, load_failure, load_record, set_member, write_compact, write_pretty,
};
use super::{Console, Context, Done, Stop};
use crate::campaign_record::{CampaignField as JsonField, CampaignRecord as JsonRecord};
use crate::dataset_prep::dump_failure;
use crate::guidellm::Failure;
use crate::native_guidellm::Runner;
use crate::repeat_text::native_text as cat;
use crate::report_support::ReportValue;
use agent_runtime_support::json::wire::{Record, Text};
use agent_runtime_support::repr_text::exact::repr_str;
use agent_runtime_support::serde_json::Value;
use num_traits::Signed;

fn display_or_empty(field: JsonField<'_>) -> String {
    if field.truthy() {
        field.display_text()
    } else {
        String::new()
    }
}

/// `print(d.get("status") if isinstance(d, dict) and isinstance(d.get("status"), str) else "")` for the document on
/// standard input; an unparsable document is read as `None`.
pub(super) fn provenance_status(context: &Context<'_>, console: &mut Console) -> Done {
    let document = match JsonRecord::parse_stdin(&context.stdin) {
        Ok(document) => document,
        Err(error) if error.is_value_error() => JsonRecord::NULL,
        Err(error) => return Err(super::document::load_failure(error).into()),
    };
    let status = document
        .value()
        .get("status")
        .and_then(JsonField::text)
        .unwrap_or_default();
    console.print(status.into_owned());
    Ok(())
}

/// `sys.exit(0 if json.load(open(path)).get("measurement_ok") else 1)`.
pub(super) fn measurement_ok(context: &Context<'_>) -> Done {
    let document = load_record(context.path(0)?)?;
    if document.value().get_or_null("measurement_ok")?.truthy() {
        Ok(())
    } else {
        Err(Stop::Exit(1))
    }
}

/// `broad-measurement-ok PATH`: the measurement check of `broad_search.sh`. The original pasted the path into Python
/// source between single quotes, so a quote, a backslash or a line end in the path changed what was read (or did not
/// compile). Under the recorded value contract the path is the literal argument, and the check is exactly
/// [`measurement_ok`]: the same loader, JSON, type, truth and error behaviour, with no second evaluator.
pub(super) fn broad_measurement_ok(context: &Context<'_>) -> Done {
    measurement_ok(context)
}

/// The outcome of the last recorded cell with this key (`""` when there is none).
pub(super) fn cell_outcome(context: &Context<'_>, console: &mut Console) -> Done {
    let state = load_record(context.path(0)?)?;
    let cells = state.value().get_or_null("cells")?;
    let wanted = context.argument(1)?;
    let mut outcome = JsonRecord::NULL;
    if cells.truthy() {
        cells.visit_items(|cell| {
            let key = cell.get_or_null("cell_key")?;
            if key.text_is(wanted) {
                outcome = cell.get_or_null("cell_outcome")?.to_record();
            }
            Ok(())
        })?;
    }
    console.print(display_or_empty(outcome.value()));
    Ok(())
}

/// The cell classification's `void_reason` when its source names the blackbox events or the lite raw.
pub(super) fn event_reason(context: &Context<'_>, console: &mut Console) -> Done {
    let classification = JsonRecord::parse_stdin(&context.stdin).map_err(load_failure)?;
    let record = classification.value();
    let source = record.get_or_null("void_reason_source")?;
    let text = if source.truthy() {
        source.text().ok_or_else(|| {
            Failure::builtin(
                ErrorKind::AttributeError,
                &format!(
                    "'{}' object has no attribute 'startswith'",
                    source.type_name()
                ),
            )
        })?
    } else {
        std::borrow::Cow::Borrowed("")
    };
    let line = if text.starts_with("events(") || text.starts_with("lite_raw(") {
        display_or_empty(record.get_or_null("void_reason")?)
    } else {
        String::new()
    };
    console.print(line);
    Ok(())
}

/// `print(json.load(sys.stdin).get(key) or "")`.
pub(super) fn stdin_member(context: &Context<'_>, console: &mut Console, key: &str) -> Done {
    let document = JsonRecord::parse_stdin(&context.stdin).map_err(load_failure)?;
    console.print(display_or_empty(document.value().get_or_null(key)?));
    Ok(())
}

/// `print(json.load(open(path)).get(key) or "")`.
pub(super) fn file_member(context: &Context<'_>, console: &mut Console, key: &str) -> Done {
    let document = load_record(context.path(0)?)?;
    console.print(display_or_empty(document.value().get_or_null(key)?));
    Ok(())
}

/// `print(json.load(sys.stdin)[key])`.
pub(super) fn stdin_required(context: &Context<'_>, console: &mut Console, key: &str) -> Done {
    let document = JsonRecord::parse_stdin(&context.stdin).map_err(load_failure)?;
    console.print(document.value().required(key)?.display_text());
    Ok(())
}

/// `print("\n".join(json.load(sys.stdin).get("events_scanned") or []))`.
pub(super) fn events_scanned(context: &Context<'_>, console: &mut Console) -> Done {
    let document = JsonRecord::parse_stdin(&context.stdin).map_err(load_failure)?;
    let scanned = document.value().get_or_null("events_scanned")?;
    if !scanned.truthy() {
        console.print("");
        return Ok(());
    }
    if !(scanned.is_array() || scanned.is_object() || scanned.type_name() == "str") {
        return Err(
            Failure::Builtin(ErrorKind::TypeError, "can only join an iterable".into()).into(),
        );
    }
    let mut paths = Vec::new();
    scanned.visit_items(|field| {
        if field.type_name() != "str" {
            return Err(Failure::Builtin(
                ErrorKind::TypeError,
                format!(
                    "sequence item {}: expected str instance, {} found",
                    paths.len(),
                    field.type_name()
                ),
            ));
        }
        paths.push(field.path()?);
        Ok(())
    })?;
    console.print_paths(paths);
    Ok(())
}

/// The model path and tensor-parallel size of a sweep index's `meta`, as the two words the judge script reads.
pub(super) fn judge_model_tp(context: &Context<'_>, console: &mut Console) -> Done {
    let document = load_record(context.path(0)?)?;
    let meta = document.value().get_or_null("meta")?;
    let size = if meta.truthy() {
        meta.checked_get("tensor_parallel_size")?
            .or_else(|| meta.get("tp"))
            .unwrap_or(JsonField::NULL)
    } else {
        JsonField::NULL
    };
    let size = match size.coerce_integer() {
        Ok(number) => Some(number),
        Err(error) if error.is_type_or_value_error() => None,
        Err(error) => return Err(Failure::from(error).into()),
    };
    let model_path = meta.optional_member("model_path")?;
    let model_path = if model_path.truthy() {
        model_path.display_text()
    } else {
        String::from("NA")
    };
    let size = match size {
        Some(number) if number.is_positive() => number.to_string(),
        _ => "-".to_string(),
    };
    console.print(cat!(model_path, " ", size));
    Ok(())
}

/// The one-line verdict summary of a judged index.
pub(super) fn judge_log(context: &Context<'_>, console: &mut Console) -> Done {
    let document = load_record(context.path(0)?)?;
    let document = document.value();
    let verdict = document.get_or_null("verdict")?;
    let rubric = document.get_or_null("rubric")?;
    let authority = rubric.optional_member("authority")?;
    let source = rubric.optional_member("source")?;
    let floor = rubric.optional_member("floor")?;
    let reason_code = document.get_or_null("reason_code")?;
    console.print(cat!(
        "[judge_bench] verdict=",
        verdict.display_text(),
        " authority=",
        authority.display_text(),
        " source=",
        source.display_text(),
        " floor=",
        floor.display_text(),
        " reason_code=",
        reason_code.display_text()
    ));
    Ok(())
}

/// `print(((json.load(open(path)).get("rubric") or {}).get("authority")) or "")`.
pub(super) fn authority(context: &Context<'_>, console: &mut Console) -> Done {
    let document = load_record(context.path(0)?)?;
    let rubric = document.value().get_or_null("rubric")?;
    console.print(display_or_empty(rubric.optional_member("authority")?));
    Ok(())
}

/// `print(json.dumps(sys.stdin.read()))`: the text as one ASCII JSON string.
pub(super) fn json_escape_stdin(context: &Context<'_>, console: &mut Console) -> Done {
    let text = Text::from_os_bytes(&context.stdin).into_owned();
    let escaped = crate::repeat_api_cli::ascii_record(&Record::String(text))?;
    console.print(escaped);
    Ok(())
}

/// `print(json.load(open(path)).get("lite_verdict", ""))`: the stored value as it is (a stored `null` prints `None`).
/// This is not [`read_lite_verdict`], which accepts only the vocabulary.
pub(super) fn lite_verdict(context: &Context<'_>, console: &mut Console) -> Done {
    let document = load_record(context.path(0)?)?;
    let stored = document.value().checked_get("lite_verdict")?;
    console.print(stored.map_or_else(String::new, |value| value.display_text()));
    Ok(())
}

/// `print(json.load(open(path))["dataset_kind"])`.
pub(super) fn dataset_kind(context: &Context<'_>, console: &mut Console) -> Done {
    let document = load_record(context.path(0)?)?;
    console.print(document.value().required("dataset_kind")?.display_text());
    Ok(())
}

/// The sidecar of the measuring tool: the pin document from standard input plus the request format and where it came
/// from, written beside the run.
pub(super) fn tool_sidecar(context: &Context<'_>) -> Done {
    write_tool_sidecar(
        context,
        JsonRecord::parse_stdin(&context.stdin).map_err(load_failure)?,
    )
}

fn write_tool_sidecar(context: &Context<'_>, mut document: JsonRecord) -> Done {
    let endpoint = context.required("GL_ENDPOINT")?;
    set_member(&mut document, "endpoint", JsonRecord::from_text(endpoint))?;
    let source = context
        .non_empty("GL_BACKEND_SOURCE")?
        .unwrap_or_else(|| "unknown".into());
    document.set_record("backend_source", JsonRecord::from_text(source));
    let output = context.required_path("GL_OUT")?;
    write_pretty(&output, &document, true)?;
    Ok(())
}

pub(super) fn native_tool_installation(context: &Context<'_>, console: &mut Console) -> Done {
    let install = crate::native_guidellm_install::installed(
        context.path(0)?,
        context.path(1)?,
        context.argument(2)?,
    )
    .map_err(|e| Failure::builtin(ErrorKind::NativeGuideLlmError, &e))?;
    console.print_path("", &install.client, "");
    console.print_path("", &install.supervisor, "");
    Ok(())
}

pub(super) fn native_tool_version(context: &Context<'_>, console: &mut Console) -> Done {
    let runner = Runner::from_env()?;
    let expected = runner.version();
    let requested = context.argument(0)?;
    if !requested.is_empty() && requested != expected {
        return Err(Failure::builtin(
            ErrorKind::NativeGuideLlmError,
            "requested Native GuideLLM version differs from the installed distribution — stage the requested release into the managed venv first",
        )
        .into());
    }
    console.print(expected);
    Ok(())
}

pub(super) fn native_tool_sidecar(context: &Context<'_>) -> Done {
    let report = load_record(context.path(0)?)?;
    let installed = context.argument(1)?;
    let reported = report
        .value()
        .required("metadata")?
        .required("guidellm_version")?;
    if !reported.text_is(installed) {
        return Err(Failure::builtin(
            ErrorKind::NativeGuideLlmError,
            &format!(
                "GuideLLM report version {} differs from the installed version {}",
                reported.repr(),
                repr_str(installed)
            ),
        )
        .into());
    }
    let mut document = JsonRecord::object();
    document.set("tool", "guidellm".into());
    document.set("execution_plane", "native".into());
    document.set_record(
        "native_run_id",
        JsonRecord::from_text(context.argument(2)?.to_owned()),
    );
    document.set_record(
        "native_campaign_id",
        JsonRecord::from_text(context.argument(3)?.to_owned()),
    );
    document.set_record(
        "native_process_id",
        JsonRecord::from_text(context.argument(4)?.to_owned()),
    );
    // The identity and the installed version come from the managed installation (measured), not a compiled-in pin.
    let install = crate::native_guidellm_install::installed(std::path::Path::new(""), std::path::Path::new(""), installed)
        .map_err(|e| Failure::builtin(ErrorKind::NativeGuideLlmError, &e))?;
    document.set("tool_origin", Value::String(install.origin));
    document.set("native_supervisor", Value::String(install.supervisor_id));
    document.set_record("version", JsonRecord::from_text(installed.to_owned()));
    document.set("version_source", "measured(selected venv distribution metadata and GuideLLM report metadata.guidellm_version)".into());
    document.set_record(
        "executable",
        JsonRecord::from_path(&context.required_path("NATIVE_GUIDELLM_CLIENT")?),
    );
    write_tool_sidecar(context, document)
}

/// The GuideLLM column mapper of a dataset spec, with the token-count columns (the measuring form).
pub(super) fn column_mapper(context: &Context<'_>, console: &mut Console) -> Done {
    let spec = load_record(context.path(0)?)?;
    console.print(crate::dataset_prep::column_mapper(spec.value(), true)?);
    Ok(())
}

/// The `--data` argument for a dataset file of the given kind.
pub(super) fn data_arg(context: &Context<'_>, console: &mut Console) -> Done {
    let kind = JsonRecord::from_text(context.argument(0)?.to_owned());
    let path = JsonRecord::from_path(context.path(1)?);
    console.print(crate::dataset_prep::dataset_argument(
        kind.value(),
        path.value(),
    )?);
    Ok(())
}

/// Writes the `dataset` member of a knob record to a file (no indent, no final newline).
pub(super) fn extract_dataset(context: &Context<'_>) -> Done {
    let record = load_record(context.path(0)?)?;
    let dataset = record.value().required("dataset")?;
    write_compact(context.path(1)?, dataset)?;
    Ok(())
}

/// The knob resolution a dry run reports: a header, one line per knob, the dataset.
pub(super) fn dry_knobs(context: &Context<'_>, console: &mut Console) -> Done {
    let record = load_record(context.path(0)?)?;
    let record = record.value();
    let preset = record.get_or_null("preset")?;
    let cap = record.get_or_null("serving_cap")?;
    let cap_source = if cap.truthy() {
        cap.get_or_null("source")?
    } else {
        JsonField::Native(&Value::Null)
    };
    console.print(cat!(
        "[sweep_bench] DRY-RUN knob 해소(프리셋 ",
        preset.display_text(),
        " · 상한 ",
        cap_source.display_text(),
        "):"
    ));
    let knobs = record.required("knobs")?;
    match knobs {
        JsonField::Native(Value::Object(knobs)) => {
            for (name, knob) in knobs {
                console.print(dry_knob_line(name, knob)?);
            }
        }
        JsonField::Open(value) if knobs.is_object() => {
            for (name, knob) in value.members() {
                console.print(dry_knob_line(
                    name.as_str().ok_or_else(|| {
                        Failure::Builtin(
                            ErrorKind::UnicodeError,
                            "knob name is not valid UTF-8".into(),
                        )
                    })?,
                    knob,
                )?);
            }
        }
        other => {
            return Err(Failure::builtin(
                ErrorKind::AttributeError,
                &format!("'{}' object has no attribute 'items'", other.type_name()),
            )
            .into());
        }
    };
    let dataset = record
        .get_or_null("dataset")?
        .dumps_compact()
        .map_err(dump_failure)?;
    console.print_json_with_prefix("  dataset          = ".to_owned(), &dataset);
    Ok(())
}

fn dry_knob_line<V: ReportValue>(name: &str, knob: &V) -> Result<String, Failure> {
    let value = knob.get_or_null("value")?;
    let source = knob.get_or_null("source")?;
    let grade = knob.get_or_null("grade")?;
    let reason = knob.get_or_null("reason")?;
    let filtered = knob.get_or_null("filtered_out")?;
    let excluded = if filtered.truthy() {
        let items = filtered.items()?;
        let values = items
            .iter()
            .map(|item| item.required("value").cloned())
            .collect::<Result<Vec<_>, _>>()?;
        cat!(" · 제외 ", V::array(values).display())
    } else {
        String::new()
    };
    Ok(cat!(
        "  ",
        left_justified(name.to_owned(), 16),
        " = ",
        left_justified(value.display(), 18),
        " source=",
        left_justified(source.display(), 8),
        " grade=",
        grade.display(),
        " reason=",
        reason.display(),
        excluded
    ))
}

/// The recorded levels of an existing sweep index that are plain integers, space separated.
pub(super) fn prior_levels(context: &Context<'_>, console: &mut Console) -> Done {
    let document = load_record(context.path(0)?)?;
    let levels = document.value().get_or_null("levels")?;
    let mut words = Vec::new();
    if levels.truthy() {
        levels.visit_items(|entry| {
            if let Some(level) = entry.get("level").and_then(JsonField::plain_integer) {
                words.push(level.to_string());
            }
            Ok(())
        })?;
    }
    console.print(words.join(" "));
    Ok(())
}

/// The stored lite verdict if it is one of the vocabulary, else nothing; an unreadable record is nothing too.
pub(super) fn read_lite_verdict(context: &Context<'_>, console: &mut Console) -> Done {
    let raw = load_record(context.path(0)?).unwrap_or(JsonRecord::NULL);
    let verdict = crate::lite_metrics::read_lite_verdict_record(raw.value())
        .map_or_else(String::new, |verdict| verdict.label().to_owned());
    console.print(verdict);
    Ok(())
}

/// The log lines of the bench-mode record the classifier printed, read from standard input.
pub(super) fn bench_mode_log(context: &Context<'_>, console: &mut Console) -> Done {
    let record = JsonRecord::parse_stdin(&context.stdin).map_err(load_failure)?;
    let record = record.value();
    let mode = record.get_or_null("bench_mode")?;
    let reason = record.get_or_null("downgrade_reason")?;
    let correlation = record.get_or_null("downgrade_correlation")?;
    let path = record.get_or_null("record_path")?;
    let source = record.get_or_null("bench_mode_source")?;
    let scan = record.get_or_null("events_scan")?;
    let summary = crate::classify_cell::summarize_events_scan(scan)?
        .unwrap_or_else(|| String::from("대조 노드 기록 없음"));
    console.print(cat!(
        "[sweep_bench] bench_mode=",
        mode.display_text(),
        " · 사유 ",
        reason.display_text(),
        " · 대조 ",
        correlation.display_text(),
        " · 기록 ",
        path.display_text(),
        "\n[sweep_bench]   출처: ",
        source.display_text(),
        "\n[sweep_bench]   ",
        summary
    ));
    Ok(())
}

/// The module files a checkpoint's `tokenizer_config.json` names under `auto_map.AutoTokenizer` (`<module>.<Class>`, a
/// string or a `[slow, fast]` list with `null` holes), one `<module>` per line, sorted and unique; nothing when it names
/// none (a stock tokenizer). The GuideLLM client stage copies exactly these files beside the tokenizer and loads it with
/// `trust_remote_code` — the serve side already trusts the same checkpoint code (`trust-remote-code`), so the client
/// trusts nothing the server does not (camp-26123121 · MiniCPM-o-5_5 `MiniCPMOTokenizerFast`). Fails closed (exit 2) on a
/// shape it cannot read, on a reference into another repository (`repo--module.Class`) and on a module name that is not a
/// plain file stem: the stage holds only this checkpoint's files, and a guessed name would load the wrong code.
pub(super) fn tokenizer_remote_modules(context: &Context<'_>, console: &mut Console) -> Done {
    let path = context.path(0)?;
    let refuse = |console: &mut Console, why: String| -> Done {
        console.warn(&format!("[bench_shell] ERROR tokenizer-remote-modules {}: {why}\n", path.display()));
        Err(Stop::Exit(2))
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => return refuse(console, format!("읽기 실패 ({error})")),
    };
    let config: Value = match agent_runtime_support::serde_json::from_str(&text) {
        Ok(config) => config,
        Err(error) => return refuse(console, format!("JSON 아님 ({error})")),
    };
    let entry = config.get("auto_map").and_then(|map| map.get("AutoTokenizer"));
    let references: Vec<&str> = match entry {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::String(one)) => vec![one.as_str()],
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                match item {
                    Value::Null => {}
                    Value::String(one) => out.push(one.as_str()),
                    other => return refuse(console, format!("auto_map.AutoTokenizer 항목이 문자열이 아니다: {other}")),
                }
            }
            out
        }
        Some(other) => return refuse(console, format!("auto_map.AutoTokenizer 모양을 읽지 못한다: {other}")),
    };
    let mut modules: Vec<String> = Vec::new();
    for reference in references {
        if reference.contains("--") {
            return refuse(console, format!("다른 저장소 참조 {reference:?} — 클라이언트 스테이지는 이 체크포인트 파일만 든다"));
        }
        let Some((module, class)) = reference.rsplit_once('.') else {
            return refuse(console, format!("<module>.<Class> 형식이 아니다: {reference:?}"));
        };
        let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !plain(module) || !plain(class) {
            return refuse(console, format!("모듈/클래스 이름이 평범한 식별자가 아니다: {reference:?}"));
        }
        modules.push(module.to_string());
    }
    modules.sort();
    modules.dedup();
    for module in modules {
        console.print(module);
    }
    Ok(())
}
