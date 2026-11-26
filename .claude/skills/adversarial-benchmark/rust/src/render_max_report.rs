//! The Max-mode report renderer: a port of `render_max_report.py`.
//!
//! Max mode steps the context length up until a level no longer serves and passes the smoke test; the last good
//! level is the *safe ceiling*. The report states that ceiling, one row per level, what was truncated above it and
//! the environment it holds for. It is deterministic, shows the ceiling without judging it (inform-only) and
//! carries the same carry-forward warning as the other reports: a different driver or hardware invalidates it.

use crate::guidellm::Failure;
use crate::pydyn::{as_get_target, iterate_borrowed};
use crate::pystr::{lit, PyStr};
use crate::pyvalue::PyValue;
use crate::report_support::{display_json, na, na_json, py, Res};
use agent_runtime_support::serde_json::Value;

const SNAPSHOT_KEYS: [&str; 9] = [
    "model",
    "gpu_model",
    "vllm_version",
    "topology",
    "tensor_parallel_size",
    "driver_version",
    "quantization",
    "moe_backend",
    "image_tag",
];

// Both input paths use one report layout and the same order of field accesses.
trait ReportValue: Sized {
    fn field(&self, key: &str) -> Res<Option<&Self>>;
    fn visit_items(&self, visit: impl FnMut(&Self) -> Res<()>) -> Res<()>;
    fn truthy(&self) -> bool;
    fn display(&self) -> PyStr;
    fn na(&self) -> PyStr;
}

impl ReportValue for Value {
    fn field(&self, key: &str) -> Res<Option<&Self>> {
        match self.as_object() {
            Some(fields) => Ok(fields.get(key)),
            None => Err(Failure::new(
                "AttributeError",
                &format!(
                    "'{}' object has no attribute 'get'",
                    policy_publisher::json::type_name(self)
                ),
            )),
        }
    }

    fn visit_items(&self, mut visit: impl FnMut(&Self) -> Res<()>) -> Res<()> {
        match self {
            Value::Array(items) => items.iter().try_for_each(visit),
            Value::Object(fields) => fields
                .keys()
                .try_for_each(|key| visit(&Value::String(key.clone()))),
            Value::String(text) => text
                .chars()
                .try_for_each(|ch| visit(&Value::String(ch.to_string()))),
            other => Err(Failure::new(
                "TypeError",
                &format!(
                    "'{}' object is not iterable",
                    policy_publisher::json::type_name(other)
                ),
            )),
        }
    }

    fn truthy(&self) -> bool {
        policy_gate::completion_gate::truthy(Some(self))
    }

    fn display(&self) -> PyStr {
        display_json(self)
    }

    fn na(&self) -> PyStr {
        na_json(self)
    }
}

impl ReportValue for PyValue {
    fn field(&self, key: &str) -> Res<Option<&Self>> {
        Ok(as_get_target(self)?.get(key))
    }

    fn visit_items(&self, visit: impl FnMut(&Self) -> Res<()>) -> Res<()> {
        iterate_borrowed(self)?
            .as_slice()
            .iter()
            .try_for_each(visit)
    }

    fn truthy(&self) -> bool {
        self.is_truthy()
    }

    fn display(&self) -> PyStr {
        self.display_text()
    }

    fn na(&self) -> PyStr {
        na(self)
    }
}

fn line(head: &str, parts: &[&PyStr], tail: &str) -> PyStr {
    let mut text = py(head);
    for part in parts {
        text.push_py(part);
    }
    text.push_str(tail);
    text
}

/// Renders the Max envelope as Markdown with a trailing newline. A missing `meta` uses defaults;
/// an explicit null or another non-object fails at the first metadata lookup.
pub fn build_md(index: &Value) -> Res<String> {
    render(index).map(|text| {
        text.to_utf8()
            .expect("native JSON contains only Unicode scalar values")
    })
}

/// JSON-values-v1 and the original file decoder also admit nonfinite numbers, wide integers and
/// lone surrogates. Render such input with the same layout using its original values and text encoding.
pub(crate) fn build_md_compat(index: &PyValue) -> Res<PyStr> {
    match Value::try_from(index) {
        Ok(index) => build_md(&index).map(|text| py(&text)),
        Err(_) => render(index),
    }
}

pub(crate) fn na_compat(value: &PyValue) -> PyStr {
    match Value::try_from(value) {
        Ok(value) => na_json(&value),
        Err(_) => na(value),
    }
}

fn render<V: ReportValue>(index: &V) -> Res<PyStr> {
    let meta = index.field("meta")?;
    let meta_field = |key| {
        meta.map(|meta| meta.field(key))
            .transpose()
            .map(Option::flatten)
    };
    let display_or = |value: Option<&V>, missing| value.map_or_else(|| py(missing), V::display);
    let na_or = |value: Option<&V>| value.map_or_else(|| lit!("N/A"), V::na);
    let model = display_or(meta_field("model")?, "NA");
    let gpu = display_or(meta_field("gpu_model")?, "NA");
    let vllm = display_or(meta_field("vllm_version")?, "NA");
    let ceiling = index.field("safe_ceiling_max_model_len")?;
    let mut document = PyStr::default();
    let mut add = |value: PyStr| {
        document.push_py(&value);
        document.push_str("\n");
    };
    let text = py;
    add(line(
        "# Max 모드 — HW 안전-최대 컨텍스트 envelope: `",
        &[&model, &lit!("` @ "), &gpu, &lit!(" · vLLM "), &vllm],
        "",
    ));
    add(text(""));
    add(line(
        "> ⚠ **CARRY-FORWARD 재검증**: 이 envelope 은 아래 환경 한정 특성화다(그때-그 HW·드라이버·이미지). 다른 세션·하드웨어·**드라이버 버전**에서 이 안전상한을 그대로 신뢰하지 말 것 — 재측정. **inform-only**(안전상한 특성화 표시 · 판정 게이트 아님). 별도 오퍼레이션(벤치마커 인프라 공유). 생성일 ",
        &[&display_or(index.field("generated_utc")?, "N/A")],
        ".",
    ));
    add(text(""));
    add(text("## 안전-최대 컨텍스트 (핵심 결과)"));
    add(text(""));
    add(text("| 항목 | 값 |"));
    add(text("|---|---|"));
    add(line(
        "| **안전상한 max-model-len** | **",
        &[
            &na_or(ceiling),
            &py(if ceiling.is_some_and(V::truthy) {
                " tokens"
            } else {
                ""
            }),
        ],
        "** |",
    ));
    add(line(
        "| 스텝업 축 | ",
        &[&na_or(index.field("axis")?)],
        " (안전측 오름차순) |",
    ));
    add(line(
        "| 원 config max-model-len | ",
        &[&na_or(index.field("original_max_model_len")?)],
        " |",
    ));
    add(text(""));
    add(text("> 안전상한 = **serve+smoke 를 통과한 최대 컨텍스트**(그 위 레벨은 실패/트립/미시도). 각 레벨은 재서빙(reload)+기능 스모크 + 협역 워치독/로드-전 RAM 게이트 관측으로 판정. **선-기록 후-위험**(레벨 결과는 다음 시도 전 기록)."));
    add(text(""));
    add(text("## 레벨별 결과 (컨텍스트 스텝업)"));
    add(text(""));
    add(text("| max-model-len | serve+smoke | 판정 |"));
    add(text("|---|---|---|"));
    if let Some(levels) = index.field("safe_levels")? {
        levels.visit_items(|level| {
            let exit = level.field("serve_smoke_exit")?;
            add(line(
                "| ",
                &[
                    &na_or(level.field("max_model_len")?),
                    &lit!(" | exit "),
                    &na_or(exit),
                ],
                " | ✅ 안전 |",
            ));
            Ok(())
        })?;
    }
    add(text(""));
    if let Some(truncated) = index.field("truncated")?.filter(|value| value.truthy()) {
        add(text("**⚠ 안전상한 위 / 미시도 (silent truncation 금지):**"));
        truncated.visit_items(|item| {
            add(line("- ", &[&item.display()], ""));
            Ok(())
        })?;
        add(text(""));
    } else {
        add(text("_요청 전 레벨이 안전(안전상한을 넘는 실패 없음 — 상한 위를 더 probe하려면 --levels 확장)._"));
        add(text(""));
    }
    add(text("## 측정 환경 스냅샷"));
    add(text(""));
    add(text("| 키 | 값 |"));
    add(text("|---|---|"));
    for key in SNAPSHOT_KEYS {
        add(line(
            "| ",
            &[&py(key), &lit!(" | "), &na_or(meta_field(key)?)],
            " |",
        ));
    }
    add(text(""));
    add(text("---"));
    add(text("_Max = 별도 오퍼레이션(벤치마커 측정 인프라만 공유 · native 모드 아님) · 결정론 렌더 `render_max_report.sh`(LLM 표저작 ✗) · 안전 = 헌법 §호스트 안전체계 따름정리 · plan_26071510._"));
    Ok(document)
}
