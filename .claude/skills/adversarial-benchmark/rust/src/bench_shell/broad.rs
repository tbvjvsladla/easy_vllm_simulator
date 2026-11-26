//! The operations that write a sweep state: opening a Broad Search (`broad-init`), recording one finished cell of it
//! (`broad-cell`), and recording the cell a standalone `sweep_bench.sh --campaign-cell` measured
//! (`campaign-cell-record` · plan_26111708 B L12) with the same record builder.

use super::document::{load_file, load_text, write_pretty_record};
use super::{Console, Context, Done, Stop};
use crate::assemble_sweep_meta::is_digit_text;
use crate::campaign_record::{CampaignField as Field, CampaignRecord as Record};
use crate::guidellm::Failure;
use crate::ospath;
use crate::pynumber::int_from_str;
use crate::pystr::PyStr;
use crate::pyvalue::PyValue;
use crate::repeat_text::cat;
use crate::report_support::ReportValue;
use agent_runtime_support::serde_json::Value;
use num_bigint::BigInt;

const NULL: Field<'static> = Field::Native(&Value::Null);

fn or_empty_object(value: Option<Record>) -> Record {
    value
        .filter(|value| value.value().truthy())
        .unwrap_or_else(Record::object)
}

fn get_or_empty_object<'a>(value: Field<'a>, key: &str) -> Result<Field<'a>, Failure> {
    let field = value.get_or_null(key)?;
    Ok(if field.truthy() {
        field
    } else {
        Field::Native(Value::empty_object())
    })
}

/// The value of a declared positive count variable: digits only, and above zero; anything else ends the run with 2.
/// `isdigit()` also accepts superscripts, which `int()` then refuses with its own `ValueError`.
fn positive(context: &Context<'_>, console: &mut Console, name: &str) -> Result<Record, Stop> {
    let raw = context.required(name)?;
    let number = if is_digit_text(&raw) {
        let number = int_from_str(&raw).map_err(Failure::from)?;
        (number > BigInt::from(0)).then_some(number)
    } else {
        None
    };
    match number {
        Some(number) => Ok(Record::from_integer(number)),
        None => {
            console.warn(&format!(
                "[broad_search] ERROR {name} 는 양의 정수여야 한다(받은 값: {})\n",
                raw.repr()
            ));
            Err(Stop::Exit(2))
        }
    }
}

/// `broad-init STATE`: the declared budget and the cells to run, written as a fresh state file.
pub(super) fn init(context: &Context<'_>, console: &mut Console) -> Done {
    let listed = context.required("CELLS")?;
    let cells: Vec<PyStr> = split_commas(&listed)
        .into_iter()
        .map(|cell| cell.strip())
        .filter(|cell| !cell.is_empty())
        .collect();
    if cells.is_empty() {
        console.warn("[broad_search] ERROR --cells 가 비었다\n");
        return Err(Stop::Exit(2));
    }
    let sweep_id = context.required("SWEEP_ID")?;
    let topology = context.required("TOPO")?;
    let control = context.required("CTRL")?;
    let authority = context.required("AUTHORITY")?;
    let started = context.required("NOW")?;
    let mut budget = Record::object();
    for (key, variable) in [
        ("max_cells", "MAX_CELLS"),
        ("wall_clock_budget_s", "WALL"),
        ("consecutive_failure_limit", "FAILLIMIT"),
        ("repeats", "REP_N"),
    ] {
        budget.set_record(key, positive(context, console, variable)?);
    }
    for (key, variable) in [
        ("repeats_source", "REP_SRC"),
        ("declared_by", "DECLARED_BY"),
        ("basis", "BASIS"),
    ] {
        budget.set_record(key, Record::from_text(context.required(variable)?));
    }
    let planned = cells.len();
    let mut state = Record::object();
    state.set("schema_version", 1.into());
    state.set_record("sweep_id", Record::from_text(sweep_id.clone()));
    state.set_record("topology", Record::from_text(topology));
    state.set_record("control_variable", Record::from_text(control));
    state.set_record("rubric_authority", Record::from_text(authority));
    state.set_record("started_utc", Record::from_text(started));
    state.set_record("declared_budget", budget);
    state.set("cells_planned", planned.into());
    state.set_record(
        "cells_remaining",
        Record::array(cells.into_iter().map(Record::from_text).collect()),
    );
    state.set("cells", Value::Array(Vec::new()));
    write_pretty_record(context.argument(0)?, &state, false)?;
    let shown = match state.value().required("declared_budget")? {
        Field::Native(value) => value.dumps()?,
        Field::Wire(value) => value.dumps()?,
    };
    console.print(cat!(
        "[broad_search] init — sweep=",
        sweep_id,
        " cells=",
        planned.to_string(),
        " 예산=",
        shown
    ));
    Ok(())
}

/// `CELLS.split(",")`.
fn split_commas(value: &PyStr) -> Vec<PyStr> {
    let comma = u32::from(',');
    value
        .code_points()
        .split(|&point| point == comma)
        .map(|part| PyStr::from_code_points(part.to_vec()))
        .collect()
}

/// `_load(name)`: a JSON document of the sweep directory, or nothing for an unreadable or damaged one.
fn load_sweep_file(sweep_dir: &PyStr, name: &[&str]) -> Result<Option<Record>, Failure> {
    let mut path = sweep_dir.clone();
    for part in name {
        path = ospath::join_all(&path, &[*part]);
    }
    Ok(crate::pyfs::load_json_or_none(&path)?.map(Record::from_wire))
}

const BENCH_MODE_KEYS: [&str; 5] = [
    "bench_mode",
    "bench_mode_source",
    "downgrade_reason",
    "downgrade_reason_source",
    "downgrade_correlation",
];

/// The five bench-mode fields of a cell: the classifier's record when this sweep measured, otherwise `null`s with the
/// reason they are empty.
fn bench_mode_fields(
    context: &Context<'_>,
    outcome: Field<'_>,
    sweep_dir: &PyStr,
    index: Field<'_>,
) -> Result<Record, Failure> {
    let empty = |source: PyStr| {
        let mut fields = Record::object();
        for key in BENCH_MODE_KEYS {
            fields.set(key, Value::Null);
        }
        fields.set_record("bench_mode_source", Record::from_text(source));
        fields
    };
    if !outcome.text_is("measured") {
        return Ok(empty(cat!(
            "not_applicable(cell_outcome=",
            outcome.display_text(),
            " — 측정이 성립하지 않은 셀에는 bench_mode 가 없다)"
        )));
    }
    // The original added the scripts directory to its import path here; the variable is still part of the contract.
    context.required("SDIR")?;
    let index_path = ospath::join_all(sweep_dir, &["sweep_index.json"]);
    let pair = crate::classify_cell::read_bench_mode_record_for(
        &PyValue::Str(index_path),
        &PyValue::None,
        || index.get("generated_utc").unwrap_or(NULL).to_wire(),
    )?;
    let PyValue::Tuple(parts) = &pair else {
        unreachable!("the record reader returns a pair")
    };
    let (record, status) = (&parts[0], &parts[1]);
    if matches!(record, PyValue::None) {
        return Ok(empty(cat!(
            "not_evaluated(판정 기록 ",
            status.display_text(),
            ")"
        )));
    }
    let record = Record::from_wire(record.clone());
    pick(record.value(), &BENCH_MODE_KEYS)
}

/// `get(key)` of every key, in order, as a new object.
fn pick(source: Field<'_>, keys: &[&str]) -> Result<Record, Failure> {
    let mut picked = Record::object();
    for key in keys {
        picked.set_record(key, source.get_or_null(key)?.to_record());
    }
    Ok(picked)
}

/// The verdict line of a cell: `verdict · authority · source · floor` and the reason code when there is one.
fn verdict_narrative(verdict: Field<'_>) -> Result<Record, Failure> {
    if !verdict.truthy() {
        return Ok(NULL.to_record());
    }
    let headline = verdict.get_or_null("verdict")?;
    let rubric = get_or_empty_object(verdict, "rubric")?;
    let authority = rubric.get_or_null("authority")?;
    let source = rubric.get_or_null("source")?;
    let floor = rubric.get_or_null("floor")?;
    let code = verdict.get_or_null("reason_code")?;
    let suffix = if code.truthy() {
        cat!(" · reason_code=", code.display_text())
    } else {
        PyStr::default()
    };
    Ok(Record::from_text(cat!(
        headline.display_text(),
        " · authority=",
        authority.display_text(),
        " · source=",
        source.display_text(),
        " · floor=",
        floor.display_text(),
        suffix
    )))
}

/// `broad-cell STATE`: records one cell in the state file (a cell with the same key is replaced).
pub(super) fn cell(context: &Context<'_>, console: &mut Console) -> Done {
    let state_path = context.argument(0)?;
    let mut state = Record::from_wire(load_file(state_path)?);
    let (cell, outcome) = cell_record(context, Citation::Declared)?;
    replace_cell(&mut state, cell)?;
    write_pretty_record(state_path, &state, false)?;
    let key = context.required("CELL_KEY")?;
    console.print(cat!(
        "[broad_search] cell ",
        key,
        " → ",
        outcome.value().display_text()
    ));
    Ok(())
}

/// Where a cell record's axis citation comes from: the `--axis-citation` argument of the Broad Search cell, or nowhere (a
/// standalone campaign-cell sweep has no axis argument — plan_26111708 B L12).
#[derive(Clone, Copy)]
enum Citation {
    Declared,
    Absent,
}

/// What a standalone campaign-cell record says about the fields only a Broad Search declares (plan_26111708 B L12): the
/// value is `null` and this sentence is its source, so an absent declaration never reads as a declared one.
const STANDALONE_ORIGIN: &str = "sweep_bench --campaign-cell";
const AXIS_CITATION_ABSENT: &str =
    "absent(단독 sweep_bench --campaign-cell — 축 인용은 broad_search cell 의 --axis-citation 선언이다 · plan_26111708 B L12)";
const DECLARED_BUDGET_ABSENT: &str =
    "absent(단독 sweep_bench --campaign-cell — 스윕 예산 선언은 broad_search init 의 몫이다 · 이 상태는 셀 기록만 든다 · plan_26111708 B L12)";

/// `campaign-cell-record STATE`: the record of one cell measured by `sweep_bench.sh --campaign-cell`, written into the
/// campaign's sweep state — the record `campaign_init --cell-set --sweep-state` reads. plan_26111708 B L12: only the Broad
/// Search transaction wrote it, so a campaign measured with sweep_bench alone (P2 single · P3 multi) left `sweeps/` empty
/// and its measurement was entered by hand. The record is the one `broad-cell` builds ([`cell_record`]); the place is
/// never the caller's choice: STATE is the derivation of `campaigns/ACTIVE` (`campaign_init --derive sweep`), so it must be
/// `campaigns/<id>/sweeps/<name>.json`, and outside a campaign (`_bootstrap`) the writer is a no-op. A state that does not
/// exist yet is opened as a standalone state whose absent budget says so.
pub(super) fn campaign_cell(context: &Context<'_>, console: &mut Console) -> Done {
    let state_path = context.argument(0)?;
    let campaign = match campaign_of_state(state_path) {
        Ok(campaign) => campaign,
        Err(reason) => {
            console.warn(&format!(
                "[sweep_bench] ERROR campaign-cell-record: {reason}\n"
            ));
            return Err(Stop::Exit(2));
        }
    };
    let Some(campaign) = campaign else {
        console.print(cat!(
            "[sweep_bench] ⓘ 캠페인 밖(ACTIVE=_bootstrap) — 캠페인 sweep 기록을 쓰지 않는다(writer no-op): ",
            state_path.clone()
        ));
        return Ok(());
    };
    let fresh = !ospath::lexists(state_path);
    let mut state = if fresh {
        standalone_state(context, state_path)?
    } else {
        Record::from_wire(load_file(state_path)?)
    };
    let (mut cell, outcome) = cell_record(context, Citation::Absent)?;
    cell.set("axis_citation_source", AXIS_CITATION_ABSENT.into());
    replace_cell(&mut state, cell)?;
    if fresh {
        crate::pyfs::mkdir_parents_exist_ok(&ospath::split(state_path).0)?;
    }
    write_pretty_record(state_path, &state, false)?;
    let key = context.required("CELL_KEY")?;
    let shown = ospath::relpath(state_path, &context.required("REPO")?)?;
    console.print(cat!(
        "[sweep_bench] 캠페인 sweep 기록(",
        PyStr::new(&campaign),
        "): ",
        shown.clone(),
        " · cell ",
        key.clone(),
        " → ",
        outcome.value().display_text()
    ));
    console.print(cat!(
        "[sweep_bench]   셀 상태는 이 기록에서 읽는다: campaign_init.sh --cell-set ",
        key,
        " --outcome ",
        outcome.value().display_text(),
        " --sweep-state ",
        shown,
        " --utc <UTC>"
    ));
    Ok(())
}

/// The campaign a sweep state belongs to, from its place: `campaigns/<id>/sweeps/<name>.json` → `Some(id)`, the reserved
/// `_bootstrap` instance → `None` (no campaign); any other place is refused (it was not derived from the declaration).
fn campaign_of_state(path: &PyStr) -> Result<Option<String>, String> {
    let shown = path.to_utf8().unwrap_or_default();
    let parts: Vec<&str> = shown
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let refuse = || {
        format!("{shown:?} 는 campaigns/<id>/sweeps/<name>.json 이 아니다 — 자리는 campaign_init.sh --derive sweep 의 파생이다(호출자가 고르지 않는다)")
    };
    if parts.len() < 4 || parts.contains(&"..") {
        return Err(refuse());
    }
    let tail = &parts[parts.len() - 4..];
    let named = tail[3]
        .strip_suffix(".json")
        .is_some_and(|stem| !stem.is_empty());
    if tail[0] != "campaigns" || tail[2] != "sweeps" || !named {
        return Err(refuse());
    }
    match tail[1] {
        "_bootstrap" => Ok(None),
        "_template" => Err(format!(
            "{shown:?} 는 뼈대(_template)다 — 인스턴스가 아니다"
        )),
        id => Ok(Some(id.to_string())),
    }
}

/// The state a standalone campaign-cell sweep opens: no declared budget (said so), no planned cells, the record list.
fn standalone_state(context: &Context<'_>, state_path: &PyStr) -> Result<Record, Failure> {
    let name = ospath::split(state_path).1.to_utf8().unwrap_or_default();
    let sweep_id = name.strip_suffix(".json").unwrap_or(&name).to_string();
    let mut state = Record::object();
    state.set("schema_version", 1.into());
    state.set("sweep_id", sweep_id.into());
    state.set_record("topology", Record::from_text(context.required("TOPO")?));
    state.set("origin", STANDALONE_ORIGIN.into());
    state.set_record(
        "started_utc",
        Record::from_text(context.required("STARTED")?),
    );
    state.set("declared_budget", Value::Null);
    state.set("declared_budget_source", DECLARED_BUDGET_ABSENT.into());
    state.set("cells_remaining", Value::Array(Vec::new()));
    state.set("cells", Value::Array(Vec::new()));
    Ok(state)
}

/// The record of one finished cell from the classification (`CLS`), the sweep directory and the shell's variables, and
/// the outcome it carries. plan_26111708 B L12: the one record builder — `broad-cell` and `campaign-cell-record` both
/// write what this returns (the citation is the only field whose source differs).
fn cell_record(context: &Context<'_>, citation: Citation) -> Result<(Record, Record), Failure> {
    let classification = Record::from_wire(load_text(&context.required("CLS")?)?);
    let classification = classification.value();
    let sweep_dir = context.required("SWEEPDIR")?;
    let index = or_empty_object(load_sweep_file(&sweep_dir, &["sweep_index.json"])?);
    let verdict = or_empty_object(load_sweep_file(&sweep_dir, &["verdict.json"])?);
    let outcome = classification.get_or_null("cell_outcome")?;
    let carried = outcome.text_is("measured");
    let (index, verdict) = if carried {
        (index, verdict)
    } else {
        (Record::object(), Record::object())
    };
    let judged = if carried {
        or_empty_object(load_sweep_file(&sweep_dir, &["level_01", "measured.json"])?)
    } else {
        Record::object()
    };
    let index = index.value();
    let meta = get_or_empty_object(index, "meta")?;
    let mut vector = Record::object();
    let mut has_levels = false;
    visit_present_items(index.get_or_null("levels")?, |level| {
        let measured = get_or_empty_object(level, "measured")?;
        let key = level.get_or_null("level")?.display_text();
        vector.set_text_key(key, measured.get_or_null("decode_tps")?.to_record());
        has_levels = true;
        Ok(())
    })?;
    let mut cell = Record::object();
    cell.set_record("cell_key", Record::from_text(context.required("CELL_KEY")?));
    cell.set_record(
        "sweep_dir",
        if carried {
            Record::from_text(ospath::relpath(&sweep_dir, &context.required("REPO")?)?)
        } else {
            NULL.to_record()
        },
    );
    cell.set_record(
        "sweep_generated_utc",
        if carried {
            index.get_or_null("generated_utc")?.to_record()
        } else {
            NULL.to_record()
        },
    );
    for (key, variable) in [
        ("config", "CONFIG"),
        ("started_utc", "STARTED"),
        ("ended_utc", "ENDED"),
    ] {
        cell.set_record(key, Record::from_text(context.required(variable)?));
    }
    let outcome = classification.required("cell_outcome")?;
    cell.set_record("cell_outcome", outcome.to_record());
    for key in ["void_reason", "void_reason_source", "note", "kill_events"] {
        cell.set_record(key, classification.get_or_null(key)?.to_record());
    }
    cell.set_record(
        "sweep_artifacts_carried",
        if carried {
            Record::Native(Value::Bool(true))
        } else {
            Record::from_text(cat!(
                "false(cell_outcome=",
                outcome.display_text(),
                " — 이 셀은 index·판정점·verdict 를 쓰지 않았다 · 디렉터리의 것은 이전 스윕)"
            ))
        },
    );
    for key in ["lite_verdict", "lite_verdict_source", "lite_raw_status"] {
        cell.set_record(key, classification.get_or_null(key)?.to_record());
    }
    cell.set_record(
        "coordinates",
        pick(
            meta,
            &[
                "quantization",
                "max_model_len",
                "kv_cache_dtype",
                "tensor_parallel_size",
                "image_tag",
                "image_digest",
                "moe_backend",
                "attention_backend",
                "gpu_memory_utilization",
                "max_num_seqs",
            ],
        )?,
    );
    cell.set_record(
        "concurrency_vector",
        if has_levels { vector } else { NULL.to_record() },
    );
    cell.set_record(
        "repetition",
        if carried {
            index.get_or_null("repetition")?.to_record()
        } else {
            NULL.to_record()
        },
    );
    let bench_mode = bench_mode_fields(context, outcome, &sweep_dir, index)?;
    for key in BENCH_MODE_KEYS {
        cell.set_record(key, bench_mode.value().required(key)?.to_record());
    }
    cell.set_record(
        "capacity",
        pick(meta, &["kv_cache_memory_bytes", "max_model_len"])?,
    );
    let mut measurement = pick(
        meta,
        &[
            "bench_tool",
            "bench_tool_version",
            "bench_tool_version_source",
            "vllm_version",
            "gpu_model",
            "attention_backend_source",
            "attention_backend_declared",
            "attention_backend_mismatch",
            "attention_backend_candidates",
            "moe_backend_source",
            "moe_backend_declared",
            "moe_backend_mismatch",
        ],
    )?;
    for (name, key) in [
        ("error_rate", "error_rate"),
        ("server_error_rate", "server_error_rate"),
        ("tool_boundary_errors", "tool_boundary_errors"),
        ("server_errors", "server_errors"),
        ("error_split_source", "error_split_source"),
        ("completed_requests", "completed"),
        ("num_prompts", "num_prompts"),
    ] {
        measurement.set_record(name, judged.value().get_or_null(key)?.to_record());
    }
    cell.set_record("measurement", measurement);
    cell.set_record("verdict_narrative", verdict_narrative(verdict.value())?);
    cell.set_record(
        "axis_citation",
        match citation {
            Citation::Declared => Record::from_text(context.required("CITATION")?),
            Citation::Absent => NULL.to_record(),
        },
    );
    cell.set_record(
        "next_intent",
        context
            .non_empty("NEXT_INTENT")
            .map_or_else(|| NULL.to_record(), Record::from_text),
    );
    cell.set_record("thermal_uncalibrated", uncalibrated(context));
    cell.set(
        "thermal_uncalibrated_ack",
        Value::Bool(
            context
                .env
                .get("ACK_UNCAL")
                .is_some_and(|own| own.equals("1")),
        ),
    );
    cell.set_record("cell_provenance", provenance(context)?);
    if let Some(reason) = context.non_empty("SERVE_FAILED_REASON") {
        cell.set_record("serve_failed_reason", Record::from_text(reason.clone()));
        let note = cell.value().required("note")?;
        let earlier = if note.truthy() {
            note.display_text()
        } else {
            PyStr::default()
        };
        cell.set_record("note", Record::from_text(cat!(earlier, " / ", reason)));
    }
    Ok((cell, outcome.to_record()))
}

/// `[x for x in THERMAL_UNCAL.split(",") if x] or None`.
fn uncalibrated(context: &Context<'_>) -> Record {
    let listed = context.env.get("THERMAL_UNCAL").unwrap_or_default();
    let names: Vec<Record> = split_commas(&listed)
        .into_iter()
        .filter(|name| !name.is_empty())
        .map(Record::from_text)
        .collect();
    if names.is_empty() {
        NULL.to_record()
    } else {
        Record::array(names)
    }
}

/// The precheck verdict of the cell as the shell passed it: its JSON, or an `unreadable` note holding the raw text.
fn provenance(context: &Context<'_>) -> Result<Record, Failure> {
    let raw = context
        .non_empty("CELL_PROV")
        .unwrap_or_else(|| PyStr::new("null"));
    match crate::pyjson::loads_text(&raw) {
        Ok(parsed) => Ok(Record::from_wire(parsed)),
        Err(error) if error.is_value_error() => {
            let mut note = Record::object();
            note.set("status", "unreadable".into());
            note.set_record(
                "raw",
                context
                    .env
                    .get("CELL_PROV")
                    .map_or_else(|| NULL.to_record(), Record::from_text),
            );
            Ok(note)
        }
        Err(error) => Err(super::document::load_failure(error)),
    }
}

/// Replaces the cell with the same key (or appends it) and takes the key out of the remaining cells.
fn replace_cell(state: &mut Record, cell: Record) -> Result<(), Failure> {
    let key = cell.value().required("cell_key")?;
    let mut kept = Vec::new();
    visit_present_items(state.value().get_or_null("cells")?, |old| {
        if !old.get_or_null("cell_key")?.same_value(key) {
            kept.push(old.to_record());
        }
        Ok(())
    })?;
    let mut still = Vec::new();
    visit_present_items(state.value().get_or_null("cells_remaining")?, |name| {
        if !name.same_value(key) {
            still.push(name.to_record());
        }
        Ok(())
    })?;
    kept.push(cell);
    state.set_record("cells", Record::array(kept));
    state.set_record("cells_remaining", Record::array(still));
    Ok(())
}

fn visit_present_items(
    field: Field<'_>,
    mut visit: impl FnMut(Field<'_>) -> Result<(), Failure>,
) -> Result<(), Failure> {
    if field.truthy() {
        match field {
            Field::Native(value) => {
                for item in value.items()?.iter() {
                    visit(Field::Native(item))?;
                }
            }
            Field::Wire(value) => {
                for item in value.items()?.iter() {
                    visit(Field::Wire(item))?;
                }
            }
        }
    }
    Ok(())
}
