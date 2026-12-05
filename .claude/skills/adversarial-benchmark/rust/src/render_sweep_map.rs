//! The Broad Search exploration map renderer: a port of `render_sweep_map.py`.
//!
//! The map **never ranks**. Cells are listed in execution order only, every axis (the whole concurrency vector,
//! capacity next to speed, repetition bands) is carried side by side, and folding axes into one number would be a
//! use decision that belongs to a person. The ban is enforced, not described: [`assert_no_ranking`] refuses any
//! output holding a ranking key at any depth, and the markdown is checked for ranking columns by the self-test.
//! An incomplete map is published too (`sweep_status: incomplete`), because hiding it would make "stopped
//! half-way" and "never ran" indistinguishable.
//!
//! The documents are dynamically typed JSON: missing fields stay `null`, and unexpected types fail the way the
//! original's Python operations would.
use crate::error::ErrorKind;

use crate::guidellm::Failure;
use crate::wire_text::WireText;

use crate::report_support::{join_report_items, join_text, py, ReportValue, Res};

/// Keys no output may carry (a closed tripwire list; keys are compared lower-cased, values are not looked at).
pub const FORBIDDEN_KEYS: [&str; 12] = [
    "winner",
    "rank",
    "ranking",
    "best",
    "top",
    "score",
    "recommended",
    "recommendation",
    "champion",
    "leader",
    "dominates",
    "pareto_front",
];
/// Table headers that would be a ranking column.
pub const FORBIDDEN_HEADERS: [&str; 6] = ["순위", "1위", "추천", "winner", "rank", "best"];

fn render_error(message: &str) -> Failure {
    Failure::Render(crate::wire_text::wire_text(message))
}

/// Fails with `RenderError` when `payload` holds a ranking key anywhere (any depth, dict keys only).
///
/// The original recurses once per nested value (scalars included), one interpreter frame each, so a document nested
/// deeper than the interpreter's frame limit fails with `RecursionError` before anything is written.
/// `frames` is the frame number of this call: 3 when the program's `main()` calls it (module, `main`, this), 2 when
/// a script calls it directly.
pub(crate) fn assert_no_ranking_at<V: ReportValue>(
    payload: &V,
    path: &str,
    frames: usize,
) -> Res<()> {
    if frames > crate::json_stream::PYTHON_RECURSION_LIMIT {
        return Err(crate::json_stream::recursion_error());
    }
    if payload.is_object() {
        return payload.visit_fields(|key, value| {
            let key = key.unwrap_or_default();
            if FORBIDDEN_KEYS.contains(&key.to_lowercase().as_str()) {
                return Err(render_error(&format!(
                    "순위 필드 금지 위반: {path}.{key} — 이 지도는 순위를 만들지 않는다(§4.5). 축을 접는 것은 용처 결정이며 사람 몫이다."
                )));
            }
            assert_no_ranking_at(value, &format!("{path}.{key}"), frames + 1)
        });
    }
    if let Some(items) = payload.as_array() {
        for (position, value) in items.iter().enumerate() {
            assert_no_ranking_at(value, &format!("{path}[{position}]"), frames + 1)?;
        }
    }
    Ok(())
}

/// [`assert_no_ranking_at`] called directly by a script (frame 2).
pub(crate) fn assert_no_ranking<V: ReportValue>(payload: &V, path: &str) -> Res<()> {
    assert_no_ranking_at(payload, path, 2)
}

/// Output key and source key of each cell row entry after `order`; `axis_citation_present` is derived.
const ROW_SOURCES: [&str; 17] = [
    "cell_key",
    "coordinates",
    "cell_outcome",
    "concurrency_vector",
    "capacity",
    "verdict_narrative",
    "measurement",
    "repetition",
    "bench_mode",
    "bench_mode_source",
    "downgrade_reason",
    "downgrade_reason_source",
    "downgrade_correlation",
    "void_reason",
    "void_reason_source",
    "note",
    "axis_citation",
];
const ROW_KEY_NAMES: [&str; 19] = [
    "order",
    "cell_key",
    "coordinates",
    "cell_outcome",
    "concurrency_vector",
    "capacity",
    "verdict_narrative",
    "measurement",
    "repetition",
    "bench_mode",
    "bench_mode_source",
    "downgrade_reason",
    "downgrade_reason_source",
    "downgrade_correlation",
    "void_reason",
    "void_reason_source",
    "failure_note",
    "axis_citation",
    "axis_citation_present",
];
fn get<V: ReportValue>(source: &V, key: &str) -> V {
    source.field(key).unwrap_or_else(|| V::null()).clone()
}

fn get_checked<'a, V: ReportValue>(source: &'a V, key: &str) -> Res<&'a V> {
    source.get_or_null(key)
}

/// The map document for a sweep state and its stop judgement, with cells in execution order.
pub(crate) fn build<V: ReportValue>(state: &V, stop: &V) -> Res<V> {
    if !state.is_object() || !stop.is_object() {
        return Err(render_error(
            "state 와 stop-json 은 모두 JSON 객체여야 한다",
        ));
    }
    let cells = state
        .field("cells")
        .and_then(V::as_array)
        .ok_or_else(|| render_error("state.cells 는 리스트여야 한다"))?;
    let mut rows = Vec::with_capacity(cells.len());
    let mut uncited = Vec::new();
    for (position, cell) in cells.iter().enumerate() {
        if !cell.is_object() {
            return Err(render_error(&format!("cells[{position}] 는 객체여야 한다")));
        }
        let mut row = Vec::with_capacity(ROW_KEY_NAMES.len());
        row.push(("order", V::int(position as i64 + 1)));
        for (&key, source) in ROW_KEY_NAMES[1..].iter().zip(ROW_SOURCES) {
            row.push((key, get(cell, source)));
        }
        let cited = cell.field("axis_citation").is_some_and(V::truthy);
        if !cited {
            uncited.push(get(cell, "cell_key"));
        }
        row.push(("axis_citation_present", V::flag(cited)));
        rows.push(V::object(row));
    }
    let mut doc = vec![
        ("schema_version", V::int(1)),
        ("kind", V::string("broad_search_sweep_map")),
        ("sweep_id", get(state, "sweep_id")),
    ];
    for key in [
        "sweep_status",
        "stopped_by",
        "cells_planned",
        "cells_attempted",
        "cells_remaining",
        "consecutive_failures",
        "elapsed_s",
        "declared_budget",
        "budget_declared_by",
        "budget_basis",
        "budget_repeats_source",
        "runs_attempted",
        "repeats_mismatch",
        "repeats_unrecorded",
    ] {
        doc.push((key, get(stop, key)));
    }
    doc.extend([
        ("rubric_authority", get(state, "rubric_authority")),
        ("control_variable", get(state, "control_variable")),
        ("cells", V::array(rows)),
        ("axis_citation_missing", V::array(uncited)),
        ("ordering", V::string("execution_order")),
        (
            "ordering_note",
            V::string("실행 순서다. 성능 순서가 아니며 이 문서는 순위를 만들지 않는다(§4.5)."),
        ),
    ]);
    Ok(V::object(doc))
}

fn fallback(value: &impl ReportValue, replacement: &str) -> WireText {
    if value.truthy() {
        value.display()
    } else {
        py(replacement)
    }
}

fn na(value: &impl ReportValue) -> WireText {
    if value.is_null() {
        WireText::from("N/A")
    } else {
        value.display()
    }
}

fn length(value: &impl ReportValue) -> Res<usize> {
    value.length().ok_or_else(|| {
        Failure::builtin(
            ErrorKind::TypeError,
            &format!("object of type '{}' has no len()", value.type_name()),
        )
    })
}

fn display(value: &impl ReportValue) -> WireText {
    value.display()
}

fn dumps(value: &impl ReportValue) -> Res<WireText> {
    value.dumps()
}

struct Doc(Vec<WireText>);

impl Doc {
    fn add(&mut self, line: WireText) {
        self.0.push(line);
    }

    fn join_each<V: ReportValue>(items: &V, wrap: impl Fn(&V) -> WireText) -> Res<WireText> {
        Ok(join_text(", ", items.items()?.iter().map(wrap)))
    }
}

fn cat(parts: &[&WireText]) -> WireText {
    let mut out = WireText::default();
    for part in parts {
        out.push_text(part);
    }
    out
}

fn tick(value: &impl ReportValue) -> WireText {
    let mut out = WireText::from("`");
    out.push_text(&display(value));
    out.push_str("`");
    out
}

fn line(head: &str, value: &WireText, tail: &str) -> WireText {
    cat(&[&py(head), value, &py(tail)])
}

/// One line about the repetition axis of a cell: stops, missing records and undetermined modes each in their own
/// words (an empty cell would hide them).
fn repetition_line<V: ReportValue>(row: &V) -> Res<WireText> {
    let repetition = get_checked(row, "repetition")?;
    let mode = get_checked(row, "bench_mode")?;
    let reason = get_checked(row, "downgrade_reason")?;
    let mode_text = if mode.is_null() {
        line(
            "bench_mode 미확정(`",
            &fallback(get_checked(row, "bench_mode_source")?, "기록 없음"),
            "`)",
        )
    } else if reason.truthy() {
        cat(&[
            &WireText::from("bench_mode=`"),
            &display(mode),
            &WireText::from("` · **강등** 사유 `"),
            &display(reason),
            &WireText::from("` · 사살 대조 `"),
            &display(get_checked(row, "downgrade_correlation")?),
            &WireText::from("` (출처 `"),
            &display(get_checked(row, "downgrade_reason_source")?),
            &WireText::from("`)"),
        ])
    } else {
        cat(&[
            &WireText::from("bench_mode=`"),
            &display(mode),
            &WireText::from("` · 사살 대조 `"),
            &display(get_checked(row, "downgrade_correlation")?),
            &WireText::from("` (출처 `"),
            &display(get_checked(row, "bench_mode_source")?),
            &WireText::from("`)"),
        ])
    };
    if !repetition.is_object() {
        return Ok(line("반복 축: 기록 없음 · ", &mode_text, ""));
    }
    let stop = get_checked(repetition, "stop")?;
    let mut stop_text = WireText::default();
    if stop.is_object() {
        let kind = get_checked(stop, "kind")?;
        let what = if kind.text_is("repeat-break") {
            "반복 중단"
        } else {
            "적응 상한 클램프"
        };
        stop_text = cat(&[
            &WireText::from(" · **스윕이 멈춘 자리 — "),
            &py(what),
            &WireText::from("**(level "),
            &display(get_checked(stop, "level")?),
            &WireText::from(" run "),
            &display(get_checked(stop, "run")?),
            &WireText::from(" — 남은 반복·상위 레벨 미측정)"),
        ]);
    }
    Ok(cat(&[
        &WireText::from("반복 축(요청 "),
        &na(get_checked(repetition, "requested")?),
        &WireText::from(" · "),
        &fallback(get_checked(repetition, "requested_source")?, "출처 N/A"),
        &WireText::from(" · "),
        &fallback(get_checked(repetition, "kind")?, "종류 N/A"),
        &WireText::from("): 레벨별 완주 `"),
        &dumps(get_checked(repetition, "completed_by_level")?)?,
        &WireText::from("` · 재현 밴드 %("),
        &fallback(get_checked(repetition, "band_formula")?, "N/A"),
        &WireText::from(") `"),
        &dumps(get_checked(repetition, "band_pct_by_level")?)?,
        &WireText::from("`"),
        &stop_text,
        &WireText::from(" · "),
        &mode_text,
    ]))
}

/// The map as markdown (deterministic text; it ends with a newline).
pub(crate) fn render_markdown<V: ReportValue>(doc: &V) -> Res<WireText> {
    let mut out = Doc(Vec::new());
    out.add(line(
        "# 광의의 탐색 지도 — ",
        &fallback(get_checked(doc, "sweep_id")?, "N/A"),
        "",
    ));
    out.add(WireText::from(""));
    out.add(WireText::from(
        "> **이 문서는 순위를 만들지 않는다.** 셀은 **실행 순서**로 나열되며 성능 순서가 아니다.",
    ));
    out.add(WireText::from(
        "> 평가축이 여러 개이므로 상황에 맞는 레시피 선택과 의사결정은 사람이 한다 —",
    ));
    out.add(WireText::from(
        "> 여기 실린 것은 레시피별 **진실된 측정 결과**뿐이다.",
    ));
    out.add(WireText::from(""));
    out.add(WireText::from("| 항목 | 값 |"));
    out.add(WireText::from("|---|---|"));
    out.add(line(
        "| 상태 | `",
        &display(get_checked(doc, "sweep_status")?),
        "` |",
    ));
    let stopped_by = or_else_list(get_checked(doc, "stopped_by")?);
    let reasons = join_report_items(", ", stopped_by)?;
    out.add(line(
        "| 정지 사유 | ",
        &if reasons.is_empty() {
            WireText::from("—")
        } else {
            reasons
        },
        " |",
    ));
    let remaining = or_else_list(get_checked(doc, "cells_remaining")?);
    out.add(cat(&[
        &WireText::from("| 셀 계획/시도/남음 | "),
        &display(get_checked(doc, "cells_planned")?),
        &WireText::from(" / "),
        &display(get_checked(doc, "cells_attempted")?),
        &WireText::from(" / "),
        &py(&length(remaining)?.to_string()),
        &WireText::from(" |"),
    ]));
    out.add(line(
        "| 연속 실패 | ",
        &display(get_checked(doc, "consecutive_failures")?),
        " |",
    ));
    out.add(line(
        "| 경과 | ",
        &display(get_checked(doc, "elapsed_s")?),
        "s |",
    ));
    out.add(line(
        "| 통제변인 | ",
        &fallback(get_checked(doc, "control_variable")?, "N/A"),
        " |",
    ));
    out.add(line(
        "| 루브릭 권한 | `",
        &fallback(get_checked(doc, "rubric_authority")?, "N/A"),
        "` |",
    ));
    out.add(line(
        "| 선언 예산 | `",
        &dumps(get_checked(doc, "declared_budget")?)?,
        "` |",
    ));
    out.add(line(
        "| 예산 승인 | ",
        &fallback(get_checked(doc, "budget_declared_by")?, "N/A"),
        " |",
    ));
    out.add(line(
        "| 예산 근거 | ",
        &fallback(get_checked(doc, "budget_basis")?, "N/A"),
        " |",
    ));
    out.add(line(
        "| 반복 수 출처 | ",
        &fallback(get_checked(doc, "budget_repeats_source")?, "N/A"),
        " |",
    ));
    out.add(line(
        "| 레벨 run 시도 합 | ",
        &na(get_checked(doc, "runs_attempted")?),
        " |",
    ));
    out.add(WireText::from(""));
    let mismatch = get_checked(doc, "repeats_mismatch")?;
    if mismatch.truthy() {
        let joined = Doc::join_each(doc.required("repeats_mismatch")?, |entry| {
            cat(&[
                &WireText::from("`"),
                &display(&get(entry, "cell_key")),
                &WireText::from("`(요청 "),
                &display(&get(entry, "requested")),
                &WireText::from(" · 선언 "),
                &display(&get(entry, "declared_budget_repeats")),
                &WireText::from(")"),
            ])
        });
        // The original reads `m.get` on every entry: a non-dict entry is an AttributeError.
        for entry in mismatch.items()?.iter() {
            entry.checked_field("cell_key")?;
        }
        out.add(line(
            "⚠ **선언 예산과 다른 반복으로 잰 셀**: ",
            &joined?,
            "",
        ));
        out.add(WireText::from("> 예산 근거(벽시계 = 셀 × 레벨 × 반복)가 그 셀에서 달라졌다 — 정지 조건은 아니고 기재다."));
        out.add(WireText::from(""));
    }
    let declared = get_checked(doc, "declared_budget")?;
    let declared = if declared.truthy() {
        declared
    } else {
        V::empty_object()
    };
    if declared.checked_field("repeats")?.is_some_and(V::is_null) {
        out.add(WireText::from("⚠ **예산 선언에 반복 수가 없다**(반복 축 신설 전 상태) — 벽시계 예산 근거에 반복 배수가 없고, 새 셀 진입은 거부된다."));
        out.add(WireText::from(""));
    }
    let unrecorded = get_checked(doc, "repeats_unrecorded")?;
    if unrecorded.truthy() {
        let joined = Doc::join_each(unrecorded, tick)?;
        out.add(cat(&[
            &WireText::from("⚠ **반복 기록이 없는 측정 셀**: "),
            &joined,
            &WireText::from(" — 반복 축 신설 전 산출물이거나 집계가 실패했다(0 회로 읽지 말 것)."),
        ]));
        out.add(WireText::from(""));
    }
    if get_checked(doc, "cells_remaining")?.truthy() {
        let joined = Doc::join_each(doc.required("cells_remaining")?, tick)?;
        out.add(line("**미완이다.** 남은 셀: ", &joined, ""));
        out.add(WireText::from(""));
    }
    if get_checked(doc, "axis_citation_missing")?.truthy() {
        let joined = Doc::join_each(doc.required("axis_citation_missing")?, tick)?;
        out.add(line("⚠ **도서관 인용 누락 셀**: ", &joined, ""));
        out.add(WireText::from("> 인용 없는 축 판단은 거짓이 아니라 **누락**이다(헌법 불변식 B). 지도에 남겨 보이게 한다."));
        out.add(WireText::from(""));
    }
    out.add(WireText::from("## 셀 (실행 순서)"));
    out.add(WireText::from(""));
    for row in or_else_list(get_checked(doc, "cells")?).items()?.iter() {
        out.add(cat(&[
            &WireText::from("### "),
            &row.required("order")?.decimal()?,
            &WireText::from(". `"),
            &display(row.required("cell_key")?),
            &WireText::from("` — `"),
            &display(row.required("cell_outcome")?),
            &WireText::from("`"),
        ]));
        out.add(WireText::from(""));
        out.add(line(
            "- 좌표: `",
            &dumps(get_checked(row, "coordinates")?)?,
            "`",
        ));
        out.add(line(
            "- 동시성 축(전 벡터): `",
            &dumps(get_checked(row, "concurrency_vector")?)?,
            "`",
        ));
        out.add(line(
            "- 용량 축(속도와 합치지 않는다): `",
            &dumps(get_checked(row, "capacity")?)?,
            "`",
        ));
        out.add(line(
            "- 측정 조건·도구: `",
            &dumps(get_checked(row, "measurement")?)?,
            "`",
        ));
        out.add(line("- ", &repetition_line(row)?, ""));
        if get_checked(row, "verdict_narrative")?.truthy() {
            out.add(line(
                "- 판정 서술: ",
                &display(row.required("verdict_narrative")?),
                "",
            ));
        }
        if get_checked(row, "void_reason")?.truthy() {
            out.add(cat(&[
                &WireText::from("- 측정 무효 사인: `"),
                &display(row.required("void_reason")?),
                &WireText::from("` (출처 `"),
                &display(get_checked(row, "void_reason_source")?),
                &WireText::from("`)"),
            ]));
        }
        if get_checked(row, "failure_note")?.truthy() {
            out.add(line(
                "- 비고: ",
                &display(row.required("failure_note")?),
                "",
            ));
        }
        out.add(line(
            "- 축 근거(도서관 인용): ",
            &fallback(get_checked(row, "axis_citation")?, "**누락**"),
            "",
        ));
        out.add(WireText::from(""));
    }
    let mut text = join_text("\n", out.0);
    text.push_str("\n");
    Ok(text)
}

fn or_else_list<V: ReportValue>(value: &V) -> &V {
    if value.truthy() {
        value
    } else {
        V::empty_array()
    }
}
