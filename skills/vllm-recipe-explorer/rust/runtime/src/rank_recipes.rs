//! `rank_recipes.py`: the default candidate grid, the ranking of estimated candidates by the hard gate, and the report
//! table. Values are the dynamic JSON values the original handled; ordering is a stable sort of the passing results by
//! (headroom, max_model_len) descending, so equal keys keep their candidate order.

use crate::error::{Error, ErrorKind};
use crate::gmu_policy::MemoryModel;
use crate::estimate_vram::{
    estimate_candidate, Candidate, Estimate, EstimateBudget, EstimateLimits, EstimateModel,
    OFFLINE_QUANT_WARNING,
};
use crate::model_files::ModelValue;
use crate::operation_record::{
    display, float_of, get, integer, is_null, items, multiply, optional_field, string, truthy,
    Members,
};
use crate::pyexpr::{big, exception, Res};
use agent_runtime_support::decimal::int_from_float;
use agent_runtime_support::json::wire::{Record, Text};
use agent_runtime_support::repr_text::format_fixed_decimal;
use agent_runtime_support::sort_schedule::sort_indices;
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive};

/// The deterministic grid. `gpu_memory_model` is the node's manifest fact (`unified` / `discrete`); anything else fails
/// closed (plan_26120817 D6''). The numeric API accepts an unused TP argument.
pub fn auto_candidates(parsed: &Record, _tp: &Record, gpu_memory_model: &Record) -> Res<Record> {
    let model = EstimateModel::Report(ModelValue::Wire(parsed));
    let memory = match gpu_memory_model {
        Record::String(text) => text.as_str().and_then(MemoryModel::parse),
        _ => None,
    }
    .ok_or_else(|| {
        Error::new(
            ErrorKind::Value,
            crate::gmu_policy::uninitialized_message(&agent_runtime_support::serde_json::Value::from(
                gpu_memory_model.repr(),
            )),
        )
    })?;
    Ok(Record::Array(
        auto_candidates_for(model, memory)?
            .into_iter()
            .map(|candidate| Record::Object(candidate.into_record()))
            .collect(),
    ))
}

/// The first context of the doubling grid (a local constant of this grid: the lengths are 4096·2^k up to the model context).
const GRID_FIRST_LENGTH: i64 = 4096;

/// The Phase-1 grid: one candidate per (quantization × context length). The context lengths double from
/// [`GRID_FIRST_LENGTH`] up to the context the model derives (`context_length` — no hand cap); a model without one takes the
/// tracked conservative substitute with its provenance. The gmu is not a ranked axis: it is the node rule of
/// [`crate::gmu_policy`] (unified → the one constant, discrete → not emitted).
pub(crate) fn auto_candidates_for(model: EstimateModel<'_>, memory: MemoryModel) -> Res<Vec<Candidate>> {
    let quantizations = if model.prequantized()? {
        vec![model.native_quant()?]
    } else {
        vec![string("none"), string("fp8")]
    };
    let (lengths, length_source) = if let Some((cap, source)) = model.context_cap()? {
        let mut lengths = Vec::new();
        let mut length = big(GRID_FIRST_LENGTH);
        while length <= cap {
            lengths.push(length.clone());
            length *= 2;
        }
        if lengths.is_empty() {
            lengths.push(cap);
        }
        (lengths, source)
    } else {
        let substitute = crate::serving_substitute::lookup("max_model_len")
            .map_err(|message| Error::new(ErrorKind::Runtime, message))?;
        let length = substitute
            .as_i64()
            .map_err(|message| Error::new(ErrorKind::Runtime, message))?;
        (
            vec![big(length)],
            format!("{} · config has no max_position_embeddings", substitute.source),
        )
    };
    let gmu = memory.default_gmu();
    let gmu_source = memory.default_gmu_source();
    let mut candidates = Vec::new();
    for quantization in quantizations {
        for length in &lengths {
            let number = candidates.len() + 1;
            candidates.push(Candidate {
                id: string(&format!("r{number}")),
                quantization: quantization.clone(),
                max_model_len: length.clone(),
                gmu,
                gmu_source: Some(gmu_source.to_owned()),
                max_model_len_source: Some(length_source.clone()),
            });
        }
    }
    Ok(candidates)
}

/// Estimate candidates, preserving their order for equal ranking keys.
pub fn rank(
    parsed: &Record,
    candidates: &Record,
    tp: &Record,
    budget_gib: &Record,
    margin: &Record,
    kv_dtype_bytes: &Record,
) -> Res<Record> {
    let candidates = items(candidates)?;
    let model = EstimateModel::Report(ModelValue::Wire(parsed));
    let budget = EstimateBudget::NumericApi {
        tp,
        budget_gib,
        margin,
        kv_dtype_bytes,
    };
    let inputs = candidates
        .iter()
        .map(|item| Candidate::from_input(ModelValue::Wire(item)));
    Ok(Record::Object(
        rank_candidates(model, inputs, budget)?.to_record(),
    ))
}

pub(crate) struct Ranking {
    all: Vec<Estimate>,
    passing: Vec<usize>,
    failed: Vec<usize>,
}

impl Ranking {
    pub(crate) fn to_record(&self) -> Members {
        let members = |indices: &[usize]| {
            Record::Array(
                indices
                    .iter()
                    .map(|&index| Record::Object(self.all[index].to_record()))
                    .collect(),
            )
        };
        fields([
            ("ranked", members(&self.passing)),
            ("failed", members(&self.failed)),
            (
                "all",
                Record::Array(
                    self.all
                        .iter()
                        .map(|estimate| Record::Object(estimate.to_record()))
                        .collect(),
                ),
            ),
        ])
    }
}

pub(crate) fn rank_candidates(
    model: EstimateModel<'_>,
    candidates: impl IntoIterator<Item = Res<Candidate>>,
    budget: EstimateBudget<'_>,
) -> Res<Ranking> {
    let mut all = Vec::new();
    let mut passing = Vec::new();
    let mut failed = Vec::new();
    for candidate in candidates {
        let estimate = estimate_candidate(model, candidate?, budget)?;
        match &estimate.outcome {
            Ok(usage) if usage.gate_pass => {
                passing.push((usage.headroom_gib, all.len()));
            }
            _ => failed.push(all.len()),
        }
        all.push(estimate);
    }
    if passing.iter().any(|(headroom, _)| headroom.is_nan()) {
        // Nonfinite inputs can produce a passing NaN headroom. Preserve
        // Python's comparison schedule for those heterogeneous numeric inputs.
        passing.reverse();
        let order = sort_indices::<Error>(passing.len(), &|left, right| {
            let (a, i) = passing[left];
            let (b, j) = passing[right];
            Ok(if a == b {
                all[i].candidate.max_model_len < all[j].candidate.max_model_len
            } else {
                a < b
            })
        })?;
        passing = order.into_iter().map(|index| passing[index]).collect();
        passing.reverse();
    } else {
        passing.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .expect("rank keys cannot be NaN here")
                .then_with(|| {
                    all[b.1]
                        .candidate
                        .max_model_len
                        .cmp(&all[a.1].candidate.max_model_len)
                })
        });
    }
    Ok(Ranking {
        all,
        passing: passing.into_iter().map(|(_, index)| index).collect(),
        failed,
    })
}

/// `_fmt_num(value, ndigits=2)`: `-` for `None`, the fixed-point number for anything `float()` accepts, otherwise the
/// value's own text. The formatting is inside the original's `try`, so a bad `ndigits` also gives the value's text.
pub fn fmt_num(value: &Record, ndigits: &Record) -> Res<String> {
    if is_null(value) {
        return Ok(String::from("-"));
    }
    let number = match float_of(value) {
        Ok(number) => number,
        Err(failure) if failure.kind() == ErrorKind::Type || failure.kind() == ErrorKind::Value => {
            return Ok(display(value));
        }
        Err(failure) => return Err(failure),
    };
    let places = match ndigits {
        Record::Integer(count) => count.parse().expect("validated integer"),
        Record::Bool(flag) => BigInt::from(u8::from(*flag)),
        _ => return Ok(display(value)),
    };
    // The precision is a C int: outside its signed range is an `OverflowError` for either sign; a negative one in range
    // formats with no decimals.
    let places = match places.to_i32() {
        Some(places) => u32::try_from(places).unwrap_or(0),
        None => {
            return Err(Error::new(
                ErrorKind::Overflow,
                "Python int too large to convert to C int",
            ));
        }
    };
    Ok((format_fixed_decimal(number, places)).to_string())
}

fn fmt2(value: &Record) -> Res<String> {
    fmt_num(value, &integer(2))
}

fn fixed2(number: f64) -> String {
    (format_fixed_decimal(number, 2)).to_string()
}

/// `"{:,}".format(number)`.
fn with_thousands(number: &BigInt) -> String {
    let digits = number.abs().to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if number.is_negative() {
        format!("-{grouped}")
    } else {
        grouped
    }
}

/// `"%d" % value`. (Visible to the crate: the RAM gate formats its raw values with the same conversion.)
pub(crate) fn percent_d(value: &Record) -> Res<String> {
    match value {
        Record::Integer(number) => Ok(number.to_string()),
        Record::Bool(flag) => Ok(u8::from(*flag).to_string()),
        Record::Float(number) => int_from_float(*number)
            .map(|n| n.to_string())
            .map_err(exception),
        other => Err(Error::new(
            ErrorKind::Type,
            format!(
                "%d format: a real number is required, not {}",
                other.type_name()
            ),
        )),
    }
}

fn fields<const N: usize>(entries: [(&str, Record); N]) -> Members {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_owned().into(), value))
        .collect()
}

/// `len(value)`.
fn length_of(value: &Record) -> Res<usize> {
    match value {
        Record::Array(items) => Ok(items.len()),
        Record::Object(map) => Ok(map.len()),
        Record::String(text) => Ok(text.code_points().count()),
        other => Err(Error::new(
            ErrorKind::Type,
            format!("object of type '{}' has no len()", other.type_name()),
        )),
    }
}

/// `value[0]` of a truthy sequence (a list, a string or an object).
fn first_item(value: &Record) -> Res<Record> {
    match value {
        Record::Array(items) => Ok(items[0].clone()),
        Record::String(text) => Ok(Record::String(Text::from_code_points(
            text.code_points().take(1).collect(),
        ))),
        Record::Object(_) => Err(Error::new(ErrorKind::MissingKey, "0")),
        other => Err(Error::new(
            ErrorKind::Type,
            format!("'{}' object is not subscriptable", other.type_name()),
        )),
    }
}

/// `"{:<width}".format(text)`.
fn padded(text: String, width: usize) -> String {
    let mut out = text;
    for _ in out.chars().map(u32::from).count()..width {
        out.push(' ');
    }
    out
}

const WIDTHS: [usize; 7] = [5, 18, 8, 6, 13, 13, 7];

/// `row_fmt.format(*cells)`: the cells left-aligned in the seven column widths, two spaces apart.
fn row(cells: [String; 7]) -> String {
    let mut line = String::new();
    for (index, cell) in cells.into_iter().enumerate() {
        if index > 0 {
            line.push_str("  ");
        }
        line.push_str(&padded(cell, WIDTHS[index]));
    }
    line
}

/// One table row of a result (`_row` of the original).
fn result_row(result: &Record) -> Res<String> {
    let mut verdict = (if truthy(get(result, "gate_pass")?) {
        "PASS"
    } else {
        "FAIL"
    })
    .to_owned();
    let error = get(result, "error")?;
    if truthy(get(result, "warning")?) {
        verdict.push_str("(!)");
    }
    let mut estimated = fmt2(get(result, "estimated_total_gib")?)?;
    let headroom = fmt2(get(result, "headroom_gib")?)?;
    if truthy(error) && estimated == "-" {
        estimated = String::from("ERR");
    }
    let id = display(optional_field(result, "id", string("-"))?.as_ref());
    let quantization = display(optional_field(result, "quantization", string("-"))?.as_ref());
    let max_len = display(optional_field(result, "max_model_len", string("-"))?.as_ref());
    let gmu = fmt2(get(result, "gpu_memory_utilization")?)?;
    Ok(row([
        id,
        quantization,
        max_len,
        gmu,
        estimated,
        headroom,
        verdict,
    ]))
}

fn rule(character: &str, count: usize) -> String {
    character.repeat(count)
}

fn line(parts: &[&str], literal: &[&str]) -> String {
    let mut out = String::new();
    for (index, text) in literal.iter().enumerate() {
        out.push_str(text);
        if let Some(part) = parts.get(index) {
            out.push_str(part);
        }
    }
    out
}

/// `render_report(result, parsed, budget_gib, margin, tp)`: the header and the ranking table as text.
pub fn render_report(
    result: &Record,
    parsed: &Record,
    budget_gib: &Record,
    margin: &Record,
    tp: &Record,
) -> Res<String> {
    let model = EstimateModel::Report(ModelValue::Wire(parsed));
    let mut lines = report_header(model, || {
        Ok(ReportNumbers {
            budget: fmt2(budget_gib)?,
            margin: fmt2(margin)?,
            ceiling: fmt2(&multiply(budget_gib, margin)?)?,
            tp: percent_d(tp)?,
        })
    })?;
    render_wire_rows(result, &mut lines)?;
    Ok(finish_report(lines))
}

struct ReportNumbers {
    budget: String,
    margin: String,
    ceiling: String,
    tp: String,
}

fn report_header(
    model: EstimateModel<'_>,
    numbers: impl FnOnce() -> Res<ReportNumbers>,
) -> Res<Vec<String>> {
    let mut lines: Vec<String> = Vec::new();
    lines.push(rule("=", 72));
    let model_id = match model {
        EstimateModel::Parsed(model) => model.model_id.clone(),
        EstimateModel::Report(report) => report
            .mapping("get")?
            .get("model_id")
            .map_or_else(|| String::from("?"), ModelValue::display_text),
    };
    lines.push(line(&[&model_id], &["vLLM Recipe Ranking — "]));
    lines.push(rule("=", 72));

    let params = model
        .parameters()?
        .as_ref()
        .map_or_else(|| "unknown".to_string(), with_thousands);
    lines.push(line(&[&model_id], &["model_id     : "]));
    lines.push(format!("num_params   : {params}"));
    let numbers = numbers()?;
    lines.push(line(
        &[&numbers.budget, &numbers.margin, &numbers.ceiling],
        &[
            "budget (GiB) : ",
            "   safety_margin: ",
            "   hard-gate: ",
            " GiB",
        ],
    ));
    lines.push(format!("tensor_parallel_size: {}", numbers.tp));

    let warnings = match model {
        EstimateModel::Parsed(model) => {
            if !model.warnings.is_empty() {
                lines.push(String::from("warnings:"));
                for warning in &model.warnings {
                    lines.push(line(&[warning], &["  - "]));
                }
            }
            None
        }
        EstimateModel::Report(report) => Some(report.get("warnings")?.to_record()),
    };
    if let Some(warnings) = warnings.filter(truthy) {
        lines.push(String::from("warnings:"));
        for warning in items(&warnings)?.iter() {
            lines.push(line(&[&display(warning)], &["  - "]));
        }
    }
    lines.push(rule("-", 72));

    let header = [
        "id",
        "quant",
        "max_len",
        "gmu",
        "est_vram_gib",
        "headroom_gib",
        "verdict",
    ]
    .map(|text| text.to_owned());
    lines.push(row(header));
    lines.push(row(WIDTHS.map(|width| rule("-", width))));
    Ok(lines)
}

fn render_wire_rows(result: &Record, lines: &mut Vec<String>) -> Res<()> {
    let ranked = optional_field(result, "ranked", Record::Array(Vec::new()))?;
    let failed = optional_field(result, "failed", Record::Array(Vec::new()))?;
    for item in items(&ranked)?.iter() {
        lines.push(result_row(item)?);
    }
    if truthy(&failed) {
        if truthy(&ranked) {
            lines.push(result_separator());
        }
        for item in items(&failed)?.iter() {
            lines.push(result_row(item)?);
        }
    }

    let mut warned = Vec::new();
    let all = optional_field(result, "all", Record::Array(Vec::new()))?;
    let all_items = items(&all)?;
    for item in all_items.iter() {
        if truthy(get(item, "warning")?) {
            warned.push(item);
        }
    }
    if !warned.is_empty() {
        lines.push(rule("-", 72));
        lines.push(String::from("recipe warnings (결정론 계층):"));
        for item in &warned {
            let id = display(optional_field(item, "id", string("-"))?.as_ref());
            let quantization = display(optional_field(item, "quantization", string("-"))?.as_ref());
            let warning = display(get(item, "warning")?);
            lines.push(line(
                &[&id, &quantization, &warning],
                &["  ! ", " quant=", ": "],
            ));
        }
        let mut offline = false;
        for item in &warned {
            if matches!(get(item, "warning")?, Record::String(own) if own.as_str() == Some(OFFLINE_QUANT_WARNING))
            {
                offline = true;
                break;
            }
        }
        if offline {
            lines.push(offline_quant_explanation());
        }
    }

    lines.push(rule("-", 72));
    let passed_count = length_of(&ranked)?;
    let total_count = length_of(&all)?;
    lines.push(format!("PASS: {passed_count} / {total_count} candidates"));
    if truthy(&ranked) {
        let top = first_item(&ranked)?;
        let id = display(get(&top, "id")?);
        let quantization = display(get(&top, "quantization")?);
        let max_len = display(get(&top, "max_model_len")?);
        let gmu = fmt2(get(&top, "gpu_memory_utilization")?)?;
        let headroom = fmt2(get(&top, "headroom_gib")?)?;
        lines.push(top_recipe(&id, &quantization, &max_len, &gmu, &headroom));
    } else {
        lines.push(no_top_recipe());
    }
    Ok(())
}

fn result_separator() -> String {
    format!("  {}", "-".repeat(68))
}

fn offline_quant_explanation() -> String {
    String::from("    (awq/gptq 류는 사전양자화 체크포인트 필수 — 이 비prequantized 모델에 지정 시 `vllm serve` 실패 가능. fp8·bitsandbytes 는 온라인 가능.)")
}

fn top_recipe(id: &str, quant: &str, max_len: &str, gmu: &str, headroom: &str) -> String {
    line(
        &[id, quant, max_len, gmu, headroom],
        &[
            "top recipe: ",
            " (quant=",
            ", max_len=",
            ", gmu=",
            ", headroom=",
            " GiB)",
        ],
    )
}

fn no_top_recipe() -> String {
    String::from("top recipe: (none passed the hard-gate — relax budget/margin or quantize)")
}

fn finish_report(mut lines: Vec<String>) -> String {
    lines.push(rule("=", 72));
    let mut report = String::new();
    for (index, text) in lines.iter().enumerate() {
        if index > 0 {
            report.push('\n');
        }
        report.push_str(text);
    }
    report
}

pub(crate) fn render_ranking(
    ranking: &Ranking,
    model: EstimateModel<'_>,
    limits: &EstimateLimits,
) -> Res<String> {
    let mut lines = report_header(model, || {
        Ok(ReportNumbers {
            budget: fixed2(limits.budget_gib),
            margin: fixed2(limits.margin),
            ceiling: fixed2(limits.budget_gib * limits.margin),
            tp: limits.tp.to_string(),
        })
    })?;
    for (section, indices) in [&ranking.passing, &ranking.failed].into_iter().enumerate() {
        if section == 1 && !ranking.passing.is_empty() && !indices.is_empty() {
            lines.push(result_separator());
        }
        for &index in indices {
            let estimate = &ranking.all[index];
            let candidate = &estimate.candidate;
            let (passed, total, headroom) = match &estimate.outcome {
                Ok(usage) => (
                    usage.gate_pass,
                    fixed2(usage.total_gib),
                    fixed2(usage.headroom_gib),
                ),
                Err(_) => (false, String::from("ERR"), String::from("-")),
            };
            let mut verdict = (if passed { "PASS" } else { "FAIL" }).to_owned();
            if estimate.offline_quant_warning {
                verdict.push_str("(!)");
            }
            lines.push(row([
                display(&candidate.id),
                display(&candidate.quantization),
                candidate.max_model_len.to_string(),
                candidate.gmu.map_or_else(|| String::from("-"), fixed2),
                total,
                headroom,
                verdict,
            ]));
        }
    }
    let mut warned = ranking
        .all
        .iter()
        .filter(|estimate| estimate.offline_quant_warning)
        .peekable();
    if warned.peek().is_some() {
        lines.push(rule("-", 72));
        lines.push(String::from("recipe warnings (결정론 계층):"));
        for estimate in warned {
            lines.push(line(
                &[
                    &display(&estimate.candidate.id),
                    &display(&estimate.candidate.quantization),
                    &String::from(OFFLINE_QUANT_WARNING),
                ],
                &["  ! ", " quant=", ": "],
            ));
        }
        lines.push(offline_quant_explanation());
    }
    lines.push(rule("-", 72));
    lines.push(format!(
        "PASS: {} / {} candidates",
        ranking.passing.len(),
        ranking.all.len()
    ));
    // The explorer-chosen axes say where they came from (plan_26120817 D5·D6); the numbers are estimates, not measurements.
    if let Some(first) = ranking.all.first().map(|estimate| &estimate.candidate) {
        if let (Some(gmu), Some(context)) = (&first.gmu_source, &first.max_model_len_source) {
            lines.push(format!("출처: gmu ← {gmu} · max_model_len 상한 ← {context} · provenance=estimate"));
        }
    }
    if let Some(&index) = ranking.passing.first() {
        let estimate = &ranking.all[index];
        let usage = estimate
            .outcome
            .as_ref()
            .ok()
            .expect("passing estimate has usage");
        let candidate = &estimate.candidate;
        lines.push(top_recipe(
            &display(&candidate.id),
            &display(&candidate.quantization),
            &candidate.max_model_len.to_string(),
            &candidate.gmu.map_or_else(|| String::from("-"), fixed2),
            &fixed2(usage.headroom_gib),
        ));
    } else {
        lines.push(no_top_recipe());
    }
    Ok(finish_report(lines))
}
