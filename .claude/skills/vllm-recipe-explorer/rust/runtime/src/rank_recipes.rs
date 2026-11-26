//! `rank_recipes.py`: the default candidate grid, the ranking of estimated candidates by the hard gate, and the report
//! table. Values are the dynamic JSON values the original handled; ordering is a stable sort of the passing results by
//! (headroom, max_model_len) descending, so equal keys keep their candidate order.

use crate::estimate_vram::{
    estimate_candidate, Candidate, Estimate, EstimateBudget, EstimateLimits, EstimateModel,
    OFFLINE_QUANT_WARNING,
};
use crate::model_files::ModelValue;
use crate::pyexpr::{big, float_of, get, get_or, int_of, is_none, items_of, mul, object, Res};
use agent_runtime_support::failure::Failure;
use agent_runtime_support::pysort::sorted_by_key;
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use agent_runtime_support::repr_text::format_fixed_decimal;
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive};

/// The deterministic grid. The numeric API accepts an unused TP argument.
pub fn auto_candidates(parsed: &PyValue, _tp: &PyValue) -> Res<PyValue> {
    let model = EstimateModel::Report(ModelValue::Legacy(parsed));
    Ok(PyValue::List(
        auto_candidates_for(model)?
            .into_iter()
            .map(|candidate| PyValue::Dict(candidate.into_record()))
            .collect(),
    ))
}

pub(crate) fn auto_candidates_for(model: EstimateModel<'_>) -> Res<Vec<Candidate>> {
    let quantizations = if model.prequantized()? {
        vec![model.native_quant()?]
    } else {
        vec![PyValue::str("none"), PyValue::str("fp8")]
    };
    let lengths = if let Some(cap) = model.context_cap()? {
        let cap = cap.min(big(131072));
        let mut lengths = Vec::new();
        let mut length = big(4096);
        while length <= cap {
            lengths.push(length.clone());
            length *= 2;
        }
        if lengths.is_empty() {
            lengths.push(cap);
        }
        lengths
    } else {
        [4096, 8192, 16384, 32768].into_iter().map(big).collect()
    };
    let mut candidates = Vec::new();
    for quantization in quantizations {
        for length in &lengths {
            for gmu in [0.85, 0.90, 0.95] {
                let number = candidates.len() + 1;
                candidates.push(Candidate {
                    id: PyValue::str(&format!("r{number}")),
                    quantization: quantization.clone(),
                    max_model_len: length.clone(),
                    gmu,
                });
            }
        }
    }
    Ok(candidates)
}

/// Estimate candidates, preserving their order for equal ranking keys.
pub fn rank(
    parsed: &PyValue,
    candidates: &PyValue,
    tp: &PyValue,
    budget_gib: &PyValue,
    margin: &PyValue,
    kv_dtype_bytes: &PyValue,
) -> Res<PyValue> {
    let candidates = items_of(candidates)?;
    let model = EstimateModel::Report(ModelValue::Legacy(parsed));
    let budget = EstimateBudget::NumericApi {
        tp,
        budget_gib,
        margin,
        kv_dtype_bytes,
    };
    let inputs = candidates
        .iter()
        .map(|item| Candidate::from_input(ModelValue::Legacy(item)));
    Ok(PyValue::Dict(
        rank_candidates(model, inputs, budget)?.to_record(),
    ))
}

pub(crate) struct Ranking {
    all: Vec<Estimate>,
    passing: Vec<usize>,
    failed: Vec<usize>,
}

impl Ranking {
    pub(crate) fn to_record(&self) -> PyDict {
        let members = |indices: &[usize]| {
            PyValue::List(
                indices
                    .iter()
                    .map(|&index| PyValue::Dict(self.all[index].to_record()))
                    .collect(),
            )
        };
        object(vec![
            ("ranked", members(&self.passing)),
            ("failed", members(&self.failed)),
            (
                "all",
                PyValue::List(
                    self.all
                        .iter()
                        .map(|estimate| PyValue::Dict(estimate.to_record()))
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
        let keys = passing
            .iter()
            .map(|(headroom, index)| {
                PyValue::Tuple(vec![
                    PyValue::Float(*headroom),
                    PyValue::Int(all[*index].candidate.max_model_len.clone()),
                ])
            })
            .collect::<Vec<_>>();
        passing = sorted_by_key(passing, &keys)?;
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
pub fn fmt_num(value: &PyValue, ndigits: &PyValue) -> Res<PyStr> {
    if is_none(value) {
        return Ok(PyStr::new("-"));
    }
    let number = match float_of(value) {
        Ok(number) => number,
        Err(failure) if failure.class == "TypeError" || failure.class == "ValueError" => {
            return Ok(value.display_text());
        }
        Err(failure) => return Err(failure),
    };
    let places = match ndigits.peel() {
        PyValue::Int(count) => count.clone(),
        PyValue::Bool(flag) => BigInt::from(u8::from(*flag)),
        _ => return Ok(value.display_text()),
    };
    // The precision is a C int: outside its signed range is an `OverflowError` for either sign; a negative one in range
    // formats with no decimals.
    let places = match places.to_i32() {
        Some(places) => u32::try_from(places).unwrap_or(0),
        None => {
            return Err(Failure::new(
                "OverflowError",
                "Python int too large to convert to C int",
            ));
        }
    };
    Ok(PyStr::new(&format_fixed_decimal(number, places)))
}

fn fmt2(value: &PyValue) -> Res<PyStr> {
    fmt_num(value, &PyValue::int(2))
}

fn fixed2(number: f64) -> PyStr {
    PyStr::new(&format_fixed_decimal(number, 2))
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
pub(crate) fn percent_d(value: &PyValue) -> Res<String> {
    match value.peel() {
        PyValue::Int(number) => Ok(number.to_string()),
        PyValue::Bool(flag) => Ok(u8::from(*flag).to_string()),
        PyValue::Float(number) => int_of(&PyValue::Float(*number)).map(|n| n.to_string()),
        other => Err(Failure::new(
            "TypeError",
            &format!(
                "%d format: a real number is required, not {}",
                other.type_name()
            ),
        )),
    }
}

/// `len(value)`.
fn length_of(value: &PyValue) -> Res<usize> {
    match value.peel() {
        PyValue::List(items) | PyValue::Tuple(items) => Ok(items.len()),
        PyValue::Dict(map) => Ok(map.len()),
        PyValue::Str(text) => Ok(text.len()),
        PyValue::Bytes(bytes) => Ok(bytes.len()),
        other => Err(Failure::new(
            "TypeError",
            &format!("object of type '{}' has no len()", other.type_name()),
        )),
    }
}

/// `value[0]` of a truthy sequence (a list, a string or an object).
fn first_item(value: &PyValue) -> Res<PyValue> {
    match value.peel() {
        PyValue::List(items) | PyValue::Tuple(items) => Ok(items[0].clone()),
        PyValue::Str(text) => Ok(PyValue::Str(PyStr::from_code_points(vec![
            text.code_points()[0],
        ]))),
        PyValue::Dict(_) => Err(Failure::new("KeyError", "0")),
        other => Err(Failure::new(
            "TypeError",
            &format!("'{}' object is not subscriptable", other.type_name()),
        )),
    }
}

/// `"{:<width}".format(text)`.
fn padded(text: PyStr, width: usize) -> PyStr {
    let mut out = text;
    while out.len() < width {
        out.push_str(" ");
    }
    out
}

const WIDTHS: [usize; 7] = [5, 18, 8, 6, 13, 13, 7];

/// `row_fmt.format(*cells)`: the cells left-aligned in the seven column widths, two spaces apart.
fn row(cells: [PyStr; 7]) -> PyStr {
    let mut line = PyStr::default();
    for (index, cell) in cells.into_iter().enumerate() {
        if index > 0 {
            line.push_str("  ");
        }
        line.push_py(&padded(cell, WIDTHS[index]));
    }
    line
}

fn text_of(value: PyValue) -> PyStr {
    value.display_text()
}

/// One table row of a result (`_row` of the original).
fn result_row(result: &PyValue) -> Res<PyStr> {
    let mut verdict = PyStr::new(if get(result, "gate_pass")?.is_truthy() {
        "PASS"
    } else {
        "FAIL"
    });
    let error = get(result, "error")?;
    if get(result, "warning")?.is_truthy() {
        verdict.push_str("(!)");
    }
    let mut estimated = fmt2(&get(result, "estimated_total_gib")?)?;
    let headroom = fmt2(&get(result, "headroom_gib")?)?;
    if error.is_truthy() && estimated.equals("-") {
        estimated = PyStr::new("ERR");
    }
    let id = text_of(get_or(result, "id", PyValue::str("-"))?);
    let quantization = text_of(get_or(result, "quantization", PyValue::str("-"))?);
    let max_len = text_of(get_or(result, "max_model_len", PyValue::str("-"))?);
    let gmu = fmt2(&get(result, "gpu_memory_utilization")?)?;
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

fn rule(character: &str, count: usize) -> PyStr {
    PyStr::new(&character.repeat(count))
}

fn line(parts: &[&PyStr], literal: &[&str]) -> PyStr {
    let mut out = PyStr::default();
    for (index, text) in literal.iter().enumerate() {
        out.push_str(text);
        if let Some(part) = parts.get(index) {
            out.push_py(part);
        }
    }
    out
}

/// `render_report(result, parsed, budget_gib, margin, tp)`: the header and the ranking table as text.
pub fn render_report(
    result: &PyValue,
    parsed: &PyValue,
    budget_gib: &PyValue,
    margin: &PyValue,
    tp: &PyValue,
) -> Res<PyStr> {
    let model = EstimateModel::Report(ModelValue::Legacy(parsed));
    let mut lines = report_header(model, || {
        Ok(ReportNumbers {
            budget: fmt2(budget_gib)?,
            margin: fmt2(margin)?,
            ceiling: fmt2(&mul(budget_gib, margin)?)?,
            tp: percent_d(tp)?,
        })
    })?;
    render_legacy_rows(result, &mut lines)?;
    Ok(finish_report(lines))
}

struct ReportNumbers {
    budget: PyStr,
    margin: PyStr,
    ceiling: PyStr,
    tp: String,
}

fn report_header(
    model: EstimateModel<'_>,
    numbers: impl FnOnce() -> Res<ReportNumbers>,
) -> Res<Vec<PyStr>> {
    let mut lines: Vec<PyStr> = Vec::new();
    lines.push(rule("=", 72));
    let model_id = match model {
        EstimateModel::Parsed(model) => model.model_id.clone(),
        EstimateModel::Report(report) => report
            .mapping("get")?
            .get("model_id")
            .map_or_else(|| PyStr::new("?"), ModelValue::display_text),
    };
    lines.push(line(&[&model_id], &["vLLM Recipe Ranking — "]));
    lines.push(rule("=", 72));

    let params = model
        .parameters()?
        .as_ref()
        .map_or_else(|| "unknown".to_string(), with_thousands);
    lines.push(line(&[&model_id], &["model_id     : "]));
    lines.push(PyStr::new(&format!("num_params   : {params}")));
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
    lines.push(PyStr::new(&format!("tensor_parallel_size: {}", numbers.tp)));

    let warnings = match model {
        EstimateModel::Parsed(model) => {
            if !model.warnings.is_empty() {
                lines.push(PyStr::new("warnings:"));
                for warning in &model.warnings {
                    lines.push(line(&[warning], &["  - "]));
                }
            }
            None
        }
        EstimateModel::Report(report) => Some(report.get("warnings")?.to_legacy()),
    };
    if let Some(warnings) = warnings.filter(PyValue::is_truthy) {
        lines.push(PyStr::new("warnings:"));
        for warning in items_of(&warnings)? {
            lines.push(line(&[&warning.display_text()], &["  - "]));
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
    .map(PyStr::new);
    lines.push(row(header));
    lines.push(row(WIDTHS.map(|width| rule("-", width))));
    Ok(lines)
}

fn render_legacy_rows(result: &PyValue, lines: &mut Vec<PyStr>) -> Res<()> {
    let ranked = get_or(result, "ranked", PyValue::List(Vec::new()))?;
    let failed = get_or(result, "failed", PyValue::List(Vec::new()))?;
    for item in items_of(&ranked)? {
        lines.push(result_row(&item)?);
    }
    if failed.is_truthy() {
        if ranked.is_truthy() {
            lines.push(result_separator());
        }
        for item in items_of(&failed)? {
            lines.push(result_row(&item)?);
        }
    }

    let mut warned = Vec::new();
    for item in items_of(&get_or(result, "all", PyValue::List(Vec::new()))?)? {
        if get(&item, "warning")?.is_truthy() {
            warned.push(item);
        }
    }
    if !warned.is_empty() {
        lines.push(rule("-", 72));
        lines.push(PyStr::new("recipe warnings (결정론 계층):"));
        for item in &warned {
            let id = get_or(item, "id", PyValue::str("-"))?.display_text();
            let quantization = get_or(item, "quantization", PyValue::str("-"))?.display_text();
            let warning = get(item, "warning")?.display_text();
            lines.push(line(
                &[&id, &quantization, &warning],
                &["  ! ", " quant=", ": "],
            ));
        }
        let mut offline = false;
        for item in &warned {
            if matches!(get(item, "warning")?.peel(), PyValue::Str(own) if own.equals(OFFLINE_QUANT_WARNING))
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
    let total_count = length_of(&get_or(result, "all", PyValue::List(Vec::new()))?)?;
    lines.push(PyStr::new(&format!(
        "PASS: {passed_count} / {total_count} candidates"
    )));
    if ranked.is_truthy() {
        let top = first_item(&ranked)?;
        let id = get(&top, "id")?.display_text();
        let quantization = get(&top, "quantization")?.display_text();
        let max_len = get(&top, "max_model_len")?.display_text();
        let gmu = fmt2(&get(&top, "gpu_memory_utilization")?)?;
        let headroom = fmt2(&get(&top, "headroom_gib")?)?;
        lines.push(top_recipe(&id, &quantization, &max_len, &gmu, &headroom));
    } else {
        lines.push(no_top_recipe());
    }
    Ok(())
}

fn result_separator() -> PyStr {
    PyStr::new(&format!("  {}", "-".repeat(68)))
}

fn offline_quant_explanation() -> PyStr {
    PyStr::new(
        "    (awq/gptq 류는 사전양자화 체크포인트 필수 — 이 비prequantized 모델에 지정 시 `vllm serve` 실패 가능. fp8·bitsandbytes 는 온라인 가능.)",
    )
}

fn top_recipe(id: &PyStr, quant: &PyStr, max_len: &PyStr, gmu: &PyStr, headroom: &PyStr) -> PyStr {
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

fn no_top_recipe() -> PyStr {
    PyStr::new("top recipe: (none passed the hard-gate — relax budget/margin or quantize)")
}

fn finish_report(mut lines: Vec<PyStr>) -> PyStr {
    lines.push(rule("=", 72));
    let mut report = PyStr::default();
    for (index, text) in lines.iter().enumerate() {
        if index > 0 {
            report.push_str("\n");
        }
        report.push_py(text);
    }
    report
}

pub(crate) fn render_ranking(
    ranking: &Ranking,
    model: EstimateModel<'_>,
    limits: &EstimateLimits,
) -> Res<PyStr> {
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
                Err(_) => (false, PyStr::new("ERR"), PyStr::new("-")),
            };
            let mut verdict = PyStr::new(if passed { "PASS" } else { "FAIL" });
            if estimate.offline_quant_warning {
                verdict.push_str("(!)");
            }
            lines.push(row([
                candidate.id.display_text(),
                candidate.quantization.display_text(),
                PyStr::new(&candidate.max_model_len.to_string()),
                fixed2(candidate.gmu),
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
        lines.push(PyStr::new("recipe warnings (결정론 계층):"));
        for estimate in warned {
            lines.push(line(
                &[
                    &estimate.candidate.id.display_text(),
                    &estimate.candidate.quantization.display_text(),
                    &PyStr::new(OFFLINE_QUANT_WARNING),
                ],
                &["  ! ", " quant=", ": "],
            ));
        }
        lines.push(offline_quant_explanation());
    }
    lines.push(rule("-", 72));
    lines.push(PyStr::new(&format!(
        "PASS: {} / {} candidates",
        ranking.passing.len(),
        ranking.all.len()
    )));
    if let Some(&index) = ranking.passing.first() {
        let estimate = &ranking.all[index];
        let usage = estimate
            .outcome
            .as_ref()
            .ok()
            .expect("passing estimate has usage");
        let candidate = &estimate.candidate;
        lines.push(top_recipe(
            &candidate.id.display_text(),
            &candidate.quantization.display_text(),
            &PyStr::new(&candidate.max_model_len.to_string()),
            &fixed2(candidate.gmu),
            &fixed2(usage.headroom_gib),
        ));
    } else {
        lines.push(no_top_recipe());
    }
    Ok(finish_report(lines))
}
