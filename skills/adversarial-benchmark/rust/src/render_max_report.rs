//! The Max-mode report renderer: a port of `render_max_report.py`.
//!
//! Max mode steps the context length up until a level no longer serves and passes the smoke test; the last good
//! level is the *safe ceiling*. The report states that ceiling, one row per level, what was truncated above it and
//! the environment it holds for. It is deterministic, shows the ceiling without judging it (inform-only) and
//! carries the same carry-forward warning as the other reports: a different driver or hardware invalidates it.

use crate::campaign_record::CampaignField;

use crate::report_support::Res;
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

fn line(head: &str, parts: &[&str], tail: &str) -> String {
    let mut text = str::to_owned(head);
    for part in parts {
        text.push_str(part);
    }
    text.push_str(tail);
    text
}

/// Renders the Max envelope as Markdown with a trailing newline. A missing `meta` uses defaults;
/// an explicit null or another non-object fails at the first metadata lookup.
pub fn build_md(index: &Value) -> Res<String> {
    render(CampaignField::Native(index))
}

pub(crate) fn render(index: CampaignField<'_>) -> Res<String> {
    let meta = index.checked_get("meta")?;
    let meta_field = |key| {
        meta.map(|meta| meta.checked_get(key))
            .transpose()
            .map(Option::flatten)
    };
    let display_or = |value: Option<CampaignField<'_>>, missing| {
        value.map_or_else(|| str::to_owned(missing), CampaignField::display_text)
    };
    let na_or = |value: Option<CampaignField<'_>>| {
        value.map_or_else(|| String::from("N/A"), crate::report_support::na_field)
    };
    let model = display_or(meta_field("model")?, "NA");
    let gpu = display_or(meta_field("gpu_model")?, "NA");
    let vllm = display_or(meta_field("vllm_version")?, "NA");
    let ceiling = index.checked_get("safe_ceiling_max_model_len")?;
    let mut document = String::default();
    let mut add = |value: String| {
        document.push_str(&value);
        document.push('\n');
    };
    let text = str::to_owned;
    add(line(
        "# Max 모드 — HW 안전-최대 컨텍스트 envelope: `",
        &[
            &model,
            &String::from("` @ "),
            &gpu,
            &String::from(" · vLLM "),
            &vllm,
        ],
        "",
    ));
    add(text("").to_string());
    add(line(
        "> ⚠ **CARRY-FORWARD 재검증**: 이 envelope 은 아래 환경 한정 특성화다(그때-그 HW·드라이버·이미지). 다른 세션·하드웨어·**드라이버 버전**에서 이 안전상한을 그대로 신뢰하지 말 것 — 재측정. **inform-only**(안전상한 특성화 표시 · 판정 게이트 아님). 별도 오퍼레이션(벤치마커 인프라 공유). 생성일 ",
        &[&display_or(index.checked_get("generated_utc")?, "N/A")],
        ".",
    ));
    add(text("").to_string());
    add(text("## 안전-최대 컨텍스트 (핵심 결과)").to_string());
    add(text("").to_string());
    add(text("| 항목 | 값 |").to_string());
    add(text("|---|---|").to_string());
    add(line(
        "| **안전상한 max-model-len** | **",
        &[
            &na_or(ceiling),
            &str::to_owned(if ceiling.is_some_and(CampaignField::truthy) {
                " tokens"
            } else {
                ""
            }),
        ],
        "** |",
    ));
    add(line(
        "| 스텝업 축 | ",
        &[&na_or(index.checked_get("axis")?)],
        " (안전측 오름차순) |",
    ));
    add(line(
        "| 원 config max-model-len | ",
        &[&na_or(index.checked_get("original_max_model_len")?)],
        " |",
    ));
    add(text("").to_string());
    add(text("> 안전상한 = **serve+smoke 를 통과한 최대 컨텍스트**(그 위 레벨은 실패/트립/미시도). 각 레벨은 재서빙(reload)+기능 스모크 + 협역 워치독/로드-전 RAM 게이트 관측으로 판정. **선-기록 후-위험**(레벨 결과는 다음 시도 전 기록).").to_string());
    add(text("").to_string());
    add(text("## 레벨별 결과 (컨텍스트 스텝업)").to_string());
    add(text("").to_string());
    add(text("| max-model-len | serve+smoke | 판정 |").to_string());
    add(text("|---|---|---|").to_string());
    if let Some(levels) = index.checked_get("safe_levels")? {
        levels.visit_items(|level| {
            let exit = level.checked_get("serve_smoke_exit")?;
            add(line(
                "| ",
                &[
                    &na_or(level.checked_get("max_model_len")?),
                    &String::from(" | exit "),
                    &na_or(exit),
                ],
                " | ✅ 안전 |",
            ));
            Ok(())
        })?;
    }
    add(text("").to_string());
    if let Some(truncated) = index
        .checked_get("truncated")?
        .filter(|value| value.truthy())
    {
        add(text("**⚠ 안전상한 위 / 미시도 (silent truncation 금지):**").to_string());
        truncated.visit_items(|item| {
            add(line("- ", &[&item.display_text()], ""));
            Ok(())
        })?;
        add(text("").to_string());
    } else {
        add(text("_요청 전 레벨이 안전(안전상한을 넘는 실패 없음 — 상한 위를 더 probe하려면 --levels 확장)._").to_string());
        add(text("").to_string());
    }
    add(text("## 측정 환경 스냅샷").to_string());
    add(text("").to_string());
    add(text("| 키 | 값 |").to_string());
    add(text("|---|---|").to_string());
    for key in SNAPSHOT_KEYS {
        add(line(
            "| ",
            &[
                &str::to_owned(key),
                &String::from(" | "),
                &na_or(meta_field(key)?),
            ],
            " |",
        ));
    }
    add(text("").to_string());
    add(text("---").to_string());
    add(text("_Max = 별도 오퍼레이션(벤치마커 측정 인프라만 공유 · native 모드 아님) · 결정론 렌더 `render_max_report.sh`(LLM 표저작 ✗) · 안전 = 헌법 §호스트 안전체계 따름정리 · plan_26071510._").to_string());
    Ok(document)
}
