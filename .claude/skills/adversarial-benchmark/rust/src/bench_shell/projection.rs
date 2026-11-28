//! The operations that read one JSON document (a file, an argument or standard input) and print a value from it or
//! derive a line or a file from it. Each is one former inline program; the document's shape is whatever the
//! program tolerated, so a document of an unexpected type fails exactly where the original's expression did.

use super::document::{
    left_justified, load_file, load_text, set_member, starts_with, write_compact, write_pretty,
};
use super::{Console, Context, Done, Stop};
use crate::campaign_record::{CampaignField as JsonField, CampaignRecord as JsonRecord};
use crate::dataset_prep::dump_failure;
use crate::guidellm::Failure;
use crate::native_guidellm::Runner;
use crate::pystr::PyStr;
use crate::pyvalue::PyValue;
use crate::repeat_text::cat;
use crate::report_support::ReportValue;
use agent_runtime_support::serde_json::Value;
use num_traits::Signed;

fn empty_text() -> PyStr {
    PyStr::default()
}

fn display_or_empty(field: JsonField<'_>) -> PyStr {
    if field.truthy() {
        field.display_text()
    } else {
        empty_text()
    }
}

fn attribute_error(value: &PyValue, name: &str) -> Failure {
    Failure::new(
        "AttributeError",
        &format!("'{}' object has no attribute '{name}'", value.type_name()),
    )
}

/// `print(d.get("status") if isinstance(d, dict) and isinstance(d.get("status"), str) else "")` for the document on
/// standard input; an unparsable document is read as `None`.
pub(super) fn provenance_status(context: &Context<'_>, console: &mut Console) -> Done {
    let document = match crate::pyjson::loads_text(&context.stdin) {
        Ok(document) => JsonRecord::from_wire(document),
        Err(error) if error.is_value_error() => JsonRecord::NULL,
        Err(error) => return Err(super::document::load_failure(error).into()),
    };
    let status = document
        .value()
        .get("status")
        .and_then(JsonField::text_points)
        .unwrap_or_default();
    console.print(status);
    Ok(())
}

/// `sys.exit(0 if json.load(open(path)).get("measurement_ok") else 1)`.
pub(super) fn measurement_ok(context: &Context<'_>) -> Done {
    let document = JsonRecord::from_wire(load_file(context.argument(0)?)?);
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
    let state = JsonRecord::from_wire(load_file(context.argument(0)?)?);
    let cells = state.value().get_or_null("cells")?;
    let wanted = context.argument(1)?;
    let mut outcome = JsonRecord::NULL;
    if cells.truthy() {
        cells.visit_items(|cell| {
            let key = cell.get_or_null("cell_key")?;
            if key.text_points().as_ref() == Some(wanted) {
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
    let classification = JsonRecord::from_wire(load_text(&context.stdin)?);
    let record = classification.value();
    let source = record.get_or_null("void_reason_source")?;
    let text = if source.truthy() {
        source.text_points().ok_or_else(|| {
            Failure::new(
                "AttributeError",
                &format!(
                    "'{}' object has no attribute 'startswith'",
                    source.type_name()
                ),
            )
        })?
    } else {
        empty_text()
    };
    let line = if starts_with(&text, "events(") || starts_with(&text, "lite_raw(") {
        display_or_empty(record.get_or_null("void_reason")?)
    } else {
        empty_text()
    };
    console.print(line);
    Ok(())
}

/// `print(json.load(sys.stdin).get(key) or "")`.
pub(super) fn stdin_member(context: &Context<'_>, console: &mut Console, key: &str) -> Done {
    let document = JsonRecord::from_wire(load_text(&context.stdin)?);
    console.print(display_or_empty(document.value().get_or_null(key)?));
    Ok(())
}

/// `print(json.load(open(path)).get(key) or "")`.
pub(super) fn file_member(context: &Context<'_>, console: &mut Console, key: &str) -> Done {
    let document = JsonRecord::from_wire(load_file(context.argument(0)?)?);
    console.print(display_or_empty(document.value().get_or_null(key)?));
    Ok(())
}

/// `print(json.load(sys.stdin)[key])`.
pub(super) fn stdin_required(context: &Context<'_>, console: &mut Console, key: &str) -> Done {
    let document = JsonRecord::from_wire(load_text(&context.stdin)?);
    console.print(document.value().required(key)?.display_text());
    Ok(())
}

/// `print("\n".join(json.load(sys.stdin).get("events_scanned") or []))`.
pub(super) fn events_scanned(context: &Context<'_>, console: &mut Console) -> Done {
    let document = JsonRecord::from_wire(load_text(&context.stdin)?);
    let scanned = document.value().get_or_null("events_scanned")?;
    let lines = if scanned.truthy() {
        scanned.join_text("\n")?
    } else {
        empty_text()
    };
    console.print(lines);
    Ok(())
}

/// The model path and tensor-parallel size of a sweep index's `meta`, as the two words the judge script reads.
pub(super) fn judge_model_tp(context: &Context<'_>, console: &mut Console) -> Done {
    let document = JsonRecord::from_wire(load_file(context.argument(0)?)?);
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
        PyStr::new("NA")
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
    let document = JsonRecord::from_wire(load_file(context.argument(0)?)?);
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
    let document = JsonRecord::from_wire(load_file(context.argument(0)?)?);
    let rubric = document.value().get_or_null("rubric")?;
    console.print(display_or_empty(rubric.optional_member("authority")?));
    Ok(())
}

/// `print(json.dumps(sys.stdin.read()))`: the text as one ASCII JSON string.
pub(super) fn json_escape_stdin(context: &Context<'_>, console: &mut Console) -> Done {
    let escaped = PyValue::Str(context.stdin.clone())
        .dumps_ascii()
        .map_err(dump_failure)?;
    console.print(PyStr::new(&escaped));
    Ok(())
}

/// `print(json.load(open(path)).get("lite_verdict", ""))`: the stored value as it is (a stored `null` prints `None`).
/// This is not [`read_lite_verdict`], which accepts only the vocabulary.
pub(super) fn lite_verdict(context: &Context<'_>, console: &mut Console) -> Done {
    let document = JsonRecord::from_wire(load_file(context.argument(0)?)?);
    let stored = document.value().checked_get("lite_verdict")?;
    console.print(stored.map_or_else(empty_text, JsonField::display_text));
    Ok(())
}

/// `print(json.load(open(path))["dataset_kind"])`.
pub(super) fn dataset_kind(context: &Context<'_>, console: &mut Console) -> Done {
    let document = JsonRecord::from_wire(load_file(context.argument(0)?)?);
    console.print(document.value().required("dataset_kind")?.display_text());
    Ok(())
}

/// The sidecar of the measuring tool: the pin document from standard input plus the request format and where it came
/// from, written beside the run.
pub(super) fn tool_sidecar(context: &Context<'_>) -> Done {
    write_tool_sidecar(context, JsonRecord::from_wire(load_text(&context.stdin)?))
}

fn write_tool_sidecar(context: &Context<'_>, mut document: JsonRecord) -> Done {
    let endpoint = context.required("GL_ENDPOINT")?;
    set_member(&mut document, "endpoint", JsonRecord::from_text(endpoint))?;
    let source = context
        .non_empty("GL_BACKEND_SOURCE")
        .unwrap_or_else(|| PyStr::new("unknown"));
    document.set_record("backend_source", JsonRecord::from_text(source));
    let output = context.required("GL_OUT")?;
    write_pretty(&output, &document, true)?;
    Ok(())
}

pub(super) fn native_tool_installation(context: &Context<'_>, console: &mut Console) -> Done {
    let arg = |index| {
        context.argument(index)?.to_utf8().ok_or_else(|| {
            Failure::new(
                "NativeGuideLlmError",
                "managed installation paths and version must be UTF-8",
            )
        })
    };
    let install = crate::native_guidellm_install::installed(
        std::path::Path::new(&arg(0)?),
        std::path::Path::new(&arg(1)?),
        &arg(2)?,
    )
    .map_err(|e| Failure::new("NativeGuideLlmError", &e))?;
    console.print(PyStr::new(
        install
            .client
            .to_str()
            .expect("validated managed client path"),
    ));
    console.print(PyStr::new(
        install
            .supervisor
            .to_str()
            .expect("validated managed supervisor path"),
    ));
    Ok(())
}

pub(super) fn native_tool_version(context: &Context<'_>, console: &mut Console) -> Done {
    let runner = Runner::from_env()?;
    let expected = runner.version();
    if context
        .argument(0)?
        .to_utf8()
        .is_none_or(|requested| !requested.is_empty() && requested != expected)
    {
        return Err(Failure::new(
            "NativeGuideLlmError",
            "requested Native GuideLLM version differs from the tracked pin",
        )
        .into());
    }
    let installed = runner.installed_version()?;
    if expected != installed {
        return Err(Failure::new(
            "NativeGuideLlmError",
            &format!(
                "GuideLLM installed version {installed:?} differs from the selected pin {}",
                expected
            ),
        )
        .into());
    }
    console.print(PyStr::new(expected));
    Ok(())
}

pub(super) fn native_tool_sidecar(context: &Context<'_>) -> Done {
    let report = JsonRecord::from_wire(load_file(context.argument(0)?)?);
    let installed = context.argument(1)?;
    let reported = report
        .value()
        .required("metadata")?
        .required("guidellm_version")?;
    if reported.text_points().as_ref() != Some(installed) {
        return Err(Failure::new(
            "NativeGuideLlmError",
            &format!(
                "GuideLLM report version {} differs from the installed version {}",
                reported.repr(),
                installed.repr()
            ),
        )
        .into());
    }
    let mut document = JsonRecord::object();
    document.set("tool", "guidellm".into());
    document.set("execution_plane", "native".into());
    document.set_record(
        "native_run_id",
        JsonRecord::from_text(context.argument(2)?.clone()),
    );
    document.set_record(
        "native_campaign_id",
        JsonRecord::from_text(context.argument(3)?.clone()),
    );
    document.set_record(
        "native_process_id",
        JsonRecord::from_text(context.argument(4)?.clone()),
    );
    let pin: Value =
        agent_runtime_support::json::from_str_unique(crate::native_guidellm_install::PIN)
            .map_err(|e| Failure::new("NativeGuideLlmError", &e.to_string()))?;
    document.set("tool_origin", pin["origin"].clone());
    document.set("native_supervisor", pin["supervisor"].clone());
    document.set_record("version", JsonRecord::from_text(installed.clone()));
    document.set("version_source", "measured(selected venv distribution metadata and GuideLLM report metadata.guidellm_version)".into());
    document.set_record(
        "executable",
        JsonRecord::from_text(context.required("NATIVE_GUIDELLM_CLIENT")?),
    );
    write_tool_sidecar(context, document)
}

/// The GuideLLM column mapper of a dataset spec, with the token-count columns (the measuring form).
pub(super) fn column_mapper(context: &Context<'_>, console: &mut Console) -> Done {
    let spec = JsonRecord::from_wire(load_file(context.argument(0)?)?);
    console.print(crate::dataset_prep::column_mapper(spec.value(), true)?);
    Ok(())
}

/// The `--data` argument for a dataset file of the given kind.
pub(super) fn data_arg(context: &Context<'_>, console: &mut Console) -> Done {
    let kind = JsonRecord::from_text(context.argument(0)?.clone());
    let path = JsonRecord::from_text(context.argument(1)?.clone());
    console.print(crate::dataset_prep::dataset_argument(
        kind.value(),
        path.value(),
    )?);
    Ok(())
}

/// Writes the `dataset` member of a knob record to a file (no indent, no final newline).
pub(super) fn extract_dataset(context: &Context<'_>) -> Done {
    let record = JsonRecord::from_wire(load_file(context.argument(0)?)?);
    let dataset = record.value().required("dataset")?;
    write_compact(context.argument(1)?, dataset)?;
    Ok(())
}

/// The knob resolution a dry run reports: a header, one line per knob, the dataset.
pub(super) fn dry_knobs(context: &Context<'_>, console: &mut Console) -> Done {
    let record = JsonRecord::from_wire(load_file(context.argument(0)?)?);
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
                console.print(dry_knob_line(PyStr::new(name), knob)?);
            }
        }
        JsonField::Wire(value) => {
            let PyValue::Dict(knobs) = value.peel() else {
                return Err(attribute_error(value, "items").into());
            };
            for (name, knob) in knobs.iter() {
                console.print(dry_knob_line(name.clone(), knob)?);
            }
        }
        JsonField::Native(value) => {
            return Err(Failure::new(
                "AttributeError",
                &format!("'{}' object has no attribute 'items'", value.type_name()),
            )
            .into());
        }
    };
    let dataset = match record.get_or_null("dataset")? {
        JsonField::Native(value) => value.dumps()?,
        JsonField::Wire(value) => value.dumps_unicode().map_err(dump_failure)?,
    };
    console.print(cat!("  dataset          = ", dataset));
    Ok(())
}

fn dry_knob_line<V: ReportValue>(name: PyStr, knob: &V) -> Result<PyStr, Failure> {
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
        PyStr::default()
    };
    Ok(cat!(
        "  ",
        left_justified(name, 16),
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
    let document = JsonRecord::from_wire(load_file(context.argument(0)?)?);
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
    console.print(PyStr::new(&words.join(" ")));
    Ok(())
}

/// The stored lite verdict if it is one of the vocabulary, else nothing; an unreadable record is nothing too.
pub(super) fn read_lite_verdict(context: &Context<'_>, console: &mut Console) -> Done {
    let raw = load_file(context.argument(0)?).map_or(JsonRecord::NULL, JsonRecord::from_wire);
    let verdict = crate::lite_metrics::read_lite_verdict_record(raw.value())
        .map_or_else(empty_text, |verdict| PyStr::new(verdict.label()));
    console.print(verdict);
    Ok(())
}

/// The log lines of the bench-mode record the classifier printed, read from standard input.
pub(super) fn bench_mode_log(context: &Context<'_>, console: &mut Console) -> Done {
    let record = JsonRecord::from_wire(load_text(&context.stdin)?);
    let record = record.value();
    let mode = record.get_or_null("bench_mode")?;
    let reason = record.get_or_null("downgrade_reason")?;
    let correlation = record.get_or_null("downgrade_correlation")?;
    let path = record.get_or_null("record_path")?;
    let source = record.get_or_null("bench_mode_source")?;
    let scan = record.get_or_null("events_scan")?;
    let summary = crate::classify_cell::summarize_events_scan(scan)?
        .unwrap_or_else(|| PyStr::new("대조 노드 기록 없음"));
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
