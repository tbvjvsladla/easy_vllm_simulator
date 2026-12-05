//! The performance report renderer: a port of `render_report.py`.
//!
//! Two documents come out of here, both deterministic text with no judgement of their own:
//!
//! * the **full report** ([`build_md`]) of a sweep (`sweep_index.json` plus the verdict point), always published,
//!   whatever the verdict was;
//! * the **lite report** ([`build_lite_md`]) of a cell that only ran the quick lite measurement, with its naming
//!   identity derived from the files of the run ([`lite_identity`]).
//!
//! Both carry a *measurement configuration* table ([`measurement_config_section`]) whose title, key names and row
//! shape are a parsing contract of the hint publisher; the values come from the classification owner
//! (`classify_cell`) and are only copied here.
//!
//! Every renderer reads dynamically typed JSON: a missing or `null` field is `N/A`, and a field of an unexpected
//! type fails with the exception Python would raise (usually `AttributeError` from a `.get` on a non-dict), so
//! the renderers take ordered JSON and use the same layout for historical wire values.
use crate::error::ErrorKind;

use crate::bench_naming::gpu_key_text;
use crate::classify_cell::{bench_mode_kind, declared_lite_record, summarize_events_scan};
use crate::guidellm::Failure;
use agent_runtime_support::decimal::int_from_code_points;

use crate::report_support::{grep_env, grep_yaml, join_text, read_text_or_empty, ReportValue, Res};
use agent_runtime_support::json::wire::Record;

pub const MEASUREMENT_CONFIG_TITLE: &str =
    "## 측정 구성 — bench_mode · 도구 · 반복 (기재 · 게이트 아님)";
/// Row order of the measurement configuration table (a contract with the hint publisher's parser).
pub const MEASUREMENT_CONFIG_KEYS: [&str; 21] = [
    "bench_mode",
    "bench_mode_kind",
    "bench_mode_source",
    "downgrade_reason",
    "downgrade_reason_source",
    "bench_tool",
    "bench_tool_version",
    "bench_tool_version_source",
    "repeats",
    "repeats_source",
    "repeats_completed",
    "dataset_kind",
    "dataset_source",
    "dataset_id",
    "dataset_revision",
    "dataset_source_sha256",
    "dataset_column_map",
    "dataset_preprocess_strategy",
    "dataset_seed",
    "dataset_duplicate_sampling",
    "dataset_tokenizer",
];
const DATASET_KEYS: [&str; 10] = [
    "dataset_kind",
    "dataset_source",
    "dataset_id",
    "dataset_revision",
    "dataset_source_sha256",
    "dataset_column_map",
    "dataset_preprocess_strategy",
    "dataset_seed",
    "dataset_duplicate_sampling",
    "dataset_tokenizer",
];
/// The lite leg always measures with `vllm bench serve` (spelled as the sweep assembler spells it).
pub const LITE_BENCH_TOOL: &str = "vllm-bench-serve";
pub const LITE_BENCH_TOOL_VERSION_SOURCE: &str = "declared(도구가 버전을 자기보고하지 않는다)";
pub const LITE_DECLARED_DETAIL: &str =
    "lite_bench --publish-report · lite-only 셀(full 을 시도하지 않았다)";
pub const LITE_REPEATS_SOURCE: &str =
    "lite(cold 1회 + warm burst 1회 · 반복 축 없음 — full 정의 밖)";
const ABSENT_RECORD_STATUS: &str = "absent(판정 기록을 넘기지 않았다)";

/// Delay a non-string table error until the final join, after the other fields
/// have been read in report order.
#[derive(Default)]
struct Lines(Vec<Result<String, &'static str>>);

impl Lines {
    fn add(&mut self, line: String) {
        self.0.push(Ok(line));
    }

    fn raw(&mut self, value: &impl ReportValue) {
        self.0
            .push(value.as_text().ok_or_else(|| value.type_name()));
    }

    fn extend(&mut self, other: Vec<String>) {
        self.0.extend(other.into_iter().map(Ok));
    }

    fn into_document(self) -> Res<String> {
        let mut text = String::default();
        for (index, line) in self.0.into_iter().enumerate() {
            let line = line.map_err(|kind| {
                Failure::builtin(
                    ErrorKind::TypeError,
                    &format!("sequence item {index}: expected str instance, {kind} found"),
                )
            })?;
            if index > 0 {
                text.push('\n');
            }
            text.push_str(&line);
        }
        text.push('\n');
        Ok(text)
    }
}

/// `"%s"`-style assembly of a line from literal pieces and values.
struct Row(String);

impl Row {
    fn of(head: String) -> Row {
        Row(head)
    }

    fn lit(mut self, text: &str) -> Row {
        self.0.push_str(text);
        self
    }

    fn fixed(mut self, text: String) -> Row {
        self.0.push_str(&text);
        self
    }

    fn val(mut self, value: &impl ReportValue) -> Row {
        self.0.push_str(&value.display());
        self
    }

    fn text(mut self, text: &str) -> Row {
        self.0.push_str(text);
        self
    }

    fn done(self) -> String {
        self.0
    }
}

fn get<'a, V: ReportValue>(source: &'a V, key: &str) -> Res<&'a V> {
    source.get_or_null(key)
}

fn get_or<'a, V: ReportValue>(source: &'a V, key: &str, default: &'a V) -> Res<&'a V> {
    Ok(source.checked_field(key)?.unwrap_or(default))
}

fn get_or_else<'a, V: ReportValue>(source: &'a V, key: &str, fallback: &'a V) -> Res<&'a V> {
    let value = get(source, key)?;
    Ok(if value.truthy() { value } else { fallback })
}

fn list_of<'a, V: ReportValue>(value: &'a V, key: &str) -> Res<std::borrow::Cow<'a, [V]>> {
    get_or(value, key, V::empty_array())?.items()
}

fn na(value: &impl ReportValue) -> String {
    value.na()
}

fn na_with_suffix(value: &impl ReportValue, suffix: &str) -> String {
    value.na_with_suffix(suffix)
}

// ── bench_mode view and the repetition section ────────────────────────────────

/// `_bench_mode_view`: one line about the bench-mode decision record, saying so (and why) when it is missing,
/// unreadable or belongs to another measurement.
pub(crate) fn bench_mode_view<V: ReportValue>(record: &V, record_status: &V) -> Res<String> {
    if !record.is_object() {
        return Ok(Row::of(String::from("미확정 — ")).val(record_status).done());
    }
    let mode = get(record, "bench_mode")?;
    let reason = get(record, "downgrade_reason")?;
    if mode.is_null() {
        let source = get_or_else(record, "bench_mode_source", &V::string("사유 N/A"))?.clone();
        return Ok(Row::of(String::from("미확정 — ")).val(&source).done());
    }
    let correlation = get(record, "downgrade_correlation")?;
    let scope = summarize_events_scan(get(record, "events_scan")?.as_record_field())?;
    let unseen = if correlation.text_is("not_scanned") || correlation.text_is("unavailable") {
        " · ⚠ **대조 불가**(보지 못했음 — 사살 없음이 아니다 · 강등 트리거 아님 · 기재)"
    } else {
        ""
    };
    let source = if reason.truthy() {
        get(record, "downgrade_reason_source")?
    } else {
        get(record, "bench_mode_source")?
    };
    let source_text = if source.truthy() {
        source.display()
    } else {
        String::default()
    };
    let tail = if let Some(scope_text) = scope.map(|scope| scope.to_string()) {
        if source_text.contains(&scope_text) {
            String::default()
        } else {
            Row::of(String::from(" · ")).text(&scope_text).done()
        }
    } else {
        String::default()
    };
    Ok(if reason.truthy() {
        Row::of(String::from("**"))
            .val(mode)
            .fixed(String::from(
                "** — 반복 불성립(기계 이벤트)으로 **강등** · 사유 `",
            ))
            .val(reason)
            .fixed(String::from("` · 사살 대조 `"))
            .val(correlation)
            .fixed(String::from("`"))
            .lit(unseen)
            .text(&tail)
            .fixed(String::from(" ("))
            .val(source)
            .fixed(String::from(")"))
            .done()
    } else {
        Row::of(String::from("**"))
            .val(mode)
            .fixed(String::from("** · 사살 대조 `"))
            .val(correlation)
            .fixed(String::from("`"))
            .lit(unseen)
            .text(&tail)
            .fixed(String::from(" ("))
            .val(source)
            .fixed(String::from(")"))
            .done()
    })
}

/// `_repetition_section`: the repetition-axis and reproducibility-band section, a table of its own (the sweep table
/// is parsed by the hint publisher and must keep its shape).
pub(crate) fn repetition_section<V: ReportValue>(
    index: &V,
    bench_mode_record: &V,
    bench_mode_status: &V,
) -> Res<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |line: String| out.push(line);
    let repetition = get(index, "repetition")?;
    let rep = if repetition.is_object() {
        Some(repetition)
    } else {
        None
    };
    add(str::to_owned(
        "## 반복 축 · 재현 밴드 (full 정의 = lite ∪ GuideLLM × 반복 ≥3)",
    ));
    add(String::default());
    add(String::from("> full 정의는 레벨마다 같은 running serve 에 **반복 ≥3** 이다. 위 스윕 표와 판정점·인증서는 **대표 run(첫 완주 run) 하나**의 값이다(평균·합성 ✗). 재현 밴드는 **기재**다 — 판정 게이트는 불변이고 분산은 강등 사유가 아니다. 반복 불성립(판정점 run 실패 · 스윕이 멈춘 자리의 블랙박스 kill)만 셀을 lite 로 강등하며 확정은 `classify_cell.sh` 가 한다. 포화 경계에서 스윕이 멈춘 것(적응 상한 클램프)은 강등이 아니다."));
    add(String::default());
    add(Row::of(String::from("- bench_mode: "))
        .text(&bench_mode_view(bench_mode_record, bench_mode_status)?)
        .done());
    let Some(rep) = rep else {
        add(String::default());
        add(String::from("> ⚠ **반복 축 기록 없음** — 반복 축 신설(2026-09-14) 전 산출물이거나 재조립 원천에 runs[] 가 없다. 이 리포트의 수치는 단일 run 이며 **산포 추정치가 없다**(다른 도구·조건의 밴드를 빌려 쓰지 말 것)."));
        add(String::default());
        return Ok(out);
    };
    add(Row::of(String::from("- 요청 반복: "))
        .text(&na(get(rep, "requested")?))
        .fixed(String::from(" ("))
        .text(&na(get(rep, "requested_source")?))
        .fixed(String::from(") · 종류 `"))
        .text(&na(get(rep, "kind")?))
        .fixed(String::from("` · 레벨별 완주 min "))
        .text(&na(get(rep, "completed_min")?))
        .done());
    let stop = get(rep, "stop")?;
    if stop.is_object() {
        let kind = get(stop, "kind")?;
        let what = if kind.text_is("repeat-break") {
            "반복 중단"
        } else {
            "적응 상한 클램프(레벨 첫 run 실패)"
        };
        add(Row::of(String::from("- ⚠ **스윕이 멈춘 자리 — "))
            .lit(what)
            .fixed(String::from("**: level "))
            .val(get(stop, "level")?)
            .fixed(String::from(" run "))
            .val(get(stop, "run")?)
            .fixed(String::from(" — "))
            .text(&na(get(stop, "detail")?))
            .fixed(String::from(
                " (남은 반복·상위 레벨은 측정하지 않았다 · 조용히 자르지 않는다)",
            ))
            .done());
    }
    let unrecorded = get(rep, "unrecorded_levels")?;
    if unrecorded.truthy() {
        add(Row::of(String::from("- ⚠ runs[] 가 없는 레벨: "))
            .val(unrecorded)
            .fixed(String::from(
                " (집계 실패 또는 이전 산출물 — 완주 0 회로 읽지 말 것)",
            ))
            .done());
    }
    add(String::default());
    add(str::to_owned(
        "| 동시성 | 완주/요청 | decode t/s (run 순) | 재현 밴드 % | 밴드 출처 |",
    ));
    add(String::from("|---|---|---|---|---|"));
    for level in list_of(index, "levels")?.iter() {
        let measured = get_or_else(level, "measured", V::empty_object())?;
        let runs_value = get(measured, "runs")?;
        let level_name = get(level, "level")?;
        let Some(runs) = runs_value.as_array() else {
            add(Row::of(String::from("| "))
                .val(level_name)
                .fixed(String::from(" | N/A | N/A | N/A | runs[] 없음 |"))
                .done());
            continue;
        };
        let mut sequence: Vec<String> = Vec::with_capacity(runs.len());
        for run in runs {
            let shown = if get(run, "measurement_ok")?.truthy() {
                get(run, "decode_tps")?.format_number()?
            } else {
                Row::of(String::from("✗(run "))
                    .val(get(run, "run")?)
                    .fixed(String::from(")"))
                    .done()
            };
            sequence.push(shown);
        }
        add(Row::of(String::from("| "))
            .val(level_name)
            .fixed(String::from(" | "))
            .text(&na(get(measured, "repeats_completed")?))
            .fixed(String::from("/"))
            .text(&na(get(measured, "repeats_requested")?))
            .fixed(String::from(" | "))
            .text(&join_text(" / ", sequence))
            .fixed(String::from(" | "))
            .text(&get(measured, "repro_band_pct")?.format_number()?)
            .fixed(String::from(" | "))
            .text(&na(get(measured, "repro_band_source")?))
            .fixed(String::from(" |"))
            .done());
    }
    add(String::default());
    add(Row::of(String::from("_밴드 = "))
        .val(get_or_else(rep, "band_formula", &V::string("N/A"))?)
        .fixed(String::from(" · 지표 "))
        .val(get_or_else(rep, "band_metric", &V::string("N/A"))?)
        .fixed(String::from(
            " · 완주 run 만 · 2회 미만이면 정의되지 않는다(N/A) · 레벨 run 시도 합 ",
        ))
        .text(&na(get(rep, "runs_attempted")?))
        .fixed(String::from("._"))
        .done());
    add(String::default());
    Ok(out)
}

// ── measurement configuration table ───────────────────────────────────────────

/// `measurement_config_section(values)`: the table lines for a dict of configuration values (key order fixed).
pub(crate) fn measurement_config_section<V: ReportValue>(values: &V) -> Res<Vec<String>> {
    let mut out = vec![
        str::to_owned(MEASUREMENT_CONFIG_TITLE),
        String::default(),
        String::from("> 같은 모델·하드웨어라도 도구·반복·모드가 다르면 수치를 나란히 놓지 않는다. `bench_mode=lite` 는 full 정의(lite ∪ GuideLLM × 반복 ≥3)를 충족하지 않은 측정이다 — 선언된 lite-only 이거나 반복 불성립으로 강등된 셀이다(강등이면 `downgrade_reason`). 이 표는 기재이지 판정이 아니다."),
        String::default(),
        String::from("| 키 | 값 |"),
        String::from("|---|---|"),
    ];
    for key in MEASUREMENT_CONFIG_KEYS {
        out.push(
            Row::of(String::from("| "))
                .lit(key)
                .fixed(String::from(" | "))
                .text(&get(values, key)?.table_cell())
                .fixed(String::from(" |"))
                .done(),
        );
    }
    out.push(String::default());
    Ok(out)
}

/// `full_measurement_config`: the configuration values of a full sweep. The bench mode itself is the
/// classification owner's decision record; nothing is decided here.
pub(crate) fn full_measurement_config<V: ReportValue>(
    index: &V,
    bench_mode_record: &V,
    bench_mode_status: &V,
) -> Res<V> {
    let meta = get_or_else(index, "meta", V::empty_object())?;
    let repetition_value = get(index, "repetition")?;
    let rep = if repetition_value.is_object() {
        repetition_value
    } else {
        V::empty_object()
    };
    let record = if bench_mode_record.is_object() {
        Some(bench_mode_record)
    } else {
        None
    };
    let has_record = record.is_some_and(V::truthy);
    let has_rep = rep.truthy();
    let record_get = |key: &str| -> Res<V> {
        match record {
            Some(record) if has_record => get(record, key).cloned(),
            _ => Ok(V::null().clone()),
        }
    };
    let verdict_point = get(index, "verdict_point_level")?;
    let completed = if has_rep {
        let by_level = get_or_else(rep, "completed_by_level", V::empty_object())?;
        let level_key = verdict_point.display();
        get(by_level, &level_key)?.clone()
    } else {
        V::null().clone()
    };
    let mut values = vec![
        ("bench_mode", record_get("bench_mode")?),
        (
            "bench_mode_kind",
            V::string(record.unwrap_or_else(|| V::null()).bench_mode_kind()),
        ),
        (
            "bench_mode_source",
            if has_record {
                record_get("bench_mode_source")?
            } else {
                V::from_text(
                    Row::of(String::from("미확정 — "))
                        .val(bench_mode_status)
                        .done()
                        .into(),
                )
            },
        ),
        ("downgrade_reason", record_get("downgrade_reason")?),
        (
            "downgrade_reason_source",
            record_get("downgrade_reason_source")?,
        ),
        ("bench_tool", get(meta, "bench_tool")?.clone()),
        (
            "bench_tool_version",
            get(meta, "bench_tool_version")?.clone(),
        ),
        (
            "bench_tool_version_source",
            get(meta, "bench_tool_version_source")?.clone(),
        ),
        (
            "repeats",
            if has_rep {
                get(rep, "requested")?.clone()
            } else {
                V::null().clone()
            },
        ),
        (
            "repeats_source",
            if has_rep {
                get(rep, "requested_source")?.clone()
            } else {
                V::string("absent(반복 축 기록 없음 — 신설 전 산출물)")
            },
        ),
        ("repeats_completed", completed),
    ];
    for key in DATASET_KEYS {
        values.push((key, get(meta, key)?.clone()));
    }
    Ok(V::object(values))
}

// ── manifest path labels ──────────────────────────────────────────────────────

/// `_label_path(value, labels)`: a host path starting with a manifest path prefix is shown as the manifest field
/// that holds it (the report shows no operator path). Only the display changes.
fn label_path<V: ReportValue>(value: &V, labels: &V) -> Res<V> {
    let Some(text) = value.as_text() else {
        return Ok(value.clone());
    };
    if !labels.truthy() {
        return Ok(value.clone());
    }
    for pair in labels.items()?.iter() {
        let parts = match pair.items() {
            Ok(parts) => parts,
            Err(_) => {
                return Err(Failure::builtin(
                    ErrorKind::TypeError,
                    &format!("cannot unpack non-iterable {} object", pair.type_name()),
                ))
            }
        };
        let [prefix, label] = parts.as_ref() else {
            let got = parts.len();
            return Err(Failure::builtin(
                ErrorKind::ValueError,
                &if got > 2 {
                    "too many values to unpack (expected 2)".to_string()
                } else {
                    format!("not enough values to unpack (expected 2, got {got})")
                },
            ));
        };
        if value.same_value(prefix) {
            return concatenate(label, text.chars().count(), &text);
        }
        let Some(prefix_text) = prefix.as_text() else {
            return Err(crate::bench_naming::concat_failure(prefix.type_name()));
        };
        let mut with_slash = prefix_text.clone();
        with_slash.push('/');
        if text
            .chars()
            .map(u32::from)
            .collect::<Vec<_>>()
            .starts_with(&with_slash.chars().map(u32::from).collect::<Vec<_>>())
        {
            return concatenate(label, prefix_text.chars().count(), &text);
        }
    }
    Ok(value.clone())
}

/// `label + value[len(prefix):]`.
fn concatenate<V: ReportValue>(label: &V, skip: usize, value: &str) -> Res<V> {
    let Some(mut text) = label.as_text() else {
        return Err(crate::bench_naming::concat_failure(label.type_name()));
    };
    text.extend(value.chars().skip(skip));
    Ok(V::from_text(text.into()))
}

// ── the full report ───────────────────────────────────────────────────────────

const SNAPSHOT_KEYS: [&str; 21] = [
    "model",
    "model_source",
    "serving_config",
    "gpu_model",
    "vllm_version",
    "quantization",
    "quantization_source",
    "topology",
    "tensor_parallel_size",
    "driver_version",
    "cuda_version",
    "image_tag",
    "max_model_len",
    "max_num_seqs",
    "kv_cache_memory_bytes",
    "kv_cache_dtype",
    "kv_cache_dtype_source",
    "gpu_memory_utilization",
    "moe_backend",
    "enforce_eager",
    "model_path",
];

/// `a.get(key) or b.get(key)`: the second lookup happens only when the first value is falsy.
fn first_truthy<'a, V: ReportValue>(rubric: &'a V, roofline: &'a V, key: &str) -> Res<&'a V> {
    let first = get(rubric, key)?;
    if first.truthy() {
        Ok(first)
    } else {
        get(roofline, key)
    }
}

/// The full report of one sweep, as text.
///
/// `index` is the sweep index, `verdict` the verdict-point judgement (displayed, never decided here), `roofline`
/// an optional supplement, `bench_mode_record`/`bench_mode_status` the bench-mode decision record and how it was
/// read, and `path_labels` the manifest path labels (`None` for none). The result always ends with a newline.
pub(crate) fn build_md<V: ReportValue>(
    index: &V,
    verdict: &V,
    roofline: &V,
    bench_mode_record: &V,
    bench_mode_status: &V,
    path_labels: &V,
) -> Res<String> {
    let meta = get_or(index, "meta", V::empty_object())?;
    let missing = V::string("NA");
    let model = get_or(meta, "model", &missing)?;
    let gpu = get_or(meta, "gpu_model", &missing)?;
    let vllm = get_or(meta, "vllm_version", &missing)?;
    let mut lines = Lines::default();
    lines.add(
        Row::of(String::from("# 성능 보고서 — `"))
            .val(model)
            .fixed(String::from("` @ "))
            .val(gpu)
            .fixed(String::from(" · vLLM "))
            .val(vllm)
            .done(),
    );
    lines.add(String::from(""));
    lines.add(
        Row::of(String::from("> ⚠ **CARRY-FORWARD 재검증**: 이 보고서는 아래 '측정 환경' 한정 계측이다(그때-그 HW/config). 다른 세션·하드웨어·드라이버·이미지에서 이 수치를 그대로 신뢰하지 말 것 — 소비 전 재측정. 이 문서는 **inform-only**(판정 권한 없음 · verdict_rule 독점). 생성일 "))
            .val(get_or(index, "generated_utc", &V::string("N/A"))?)
            .fixed(String::from("."))
            .done(),
    );
    lines.add(String::from(""));
    lines.extend(measurement_config_section(&full_measurement_config(
        index,
        bench_mode_record,
        bench_mode_status,
    )?)?);

    let missing_verdict = V::string("N/A");
    let verdict_name = get_or(verdict, "verdict", &missing_verdict)?;
    let rubric = get_or_else(verdict, "rubric", V::empty_object())?;
    lines.add(String::from("## 판정 (표시만 — verdict_rule.sh 결과)"));
    lines.add(String::from(""));
    lines.add(String::from("| 항목 | 값 |"));
    lines.add(String::from("|---|---|"));
    lines.add(
        Row::of(String::from("| verdict | **"))
            .val(verdict_name)
            .fixed(String::from("** |"))
            .done(),
    );
    lines.add(
        Row::of(String::from("| 측정 decode t/s (동시성1) | "))
            .text(&na_with_suffix(
                get(verdict, "measured_decode_tps")?,
                " t/s",
            ))
            .fixed(String::from(" |"))
            .done(),
    );
    lines.add(
        Row::of(String::from("| 루브릭 권한 | "))
            .text(&na(get(rubric, "authority")?))
            .fixed(String::from(" |"))
            .done(),
    );
    lines.add(
        Row::of(String::from("| 루브릭 primary | "))
            .text(&na_with_suffix(get(rubric, "primary")?, " t/s"))
            .fixed(String::from(" ("))
            .text(&na(get(rubric, "source")?))
            .fixed(String::from(") |"))
            .done(),
    );
    lines.add(
        Row::of(String::from("| floor (primary×(1−tol)) | "))
            .text(&na_with_suffix(get(rubric, "floor")?, " t/s"))
            .fixed(String::from(" |"))
            .done(),
    );
    lines.add(
        Row::of(String::from("| ratio (M/primary) | "))
            .text(&na(get(rubric, "ratio_M_over_primary")?))
            .fixed(String::from(" |"))
            .done(),
    );
    lines.add(
        Row::of(String::from("| tolerance | "))
            .text(&na(get(rubric, "tolerance")?))
            .fixed(String::from(" |"))
            .done(),
    );
    lines.add(
        Row::of(String::from("| E-search 상태 | "))
            .text(&na(get(verdict, "e_search")?))
            .fixed(String::from(" |"))
            .done(),
    );
    let warning = get(verdict, "warning")?;
    if warning.truthy() {
        lines.add(
            Row::of(String::from("| ⚠ warning | "))
                .val(warning)
                .fixed(String::from(" |"))
                .done(),
        );
    }
    let balance = get(verdict, "balance")?;
    if balance.truthy() {
        let gates = get(balance, "gates_verdict")?.truthy();
        let state = match (get(balance, "pass")?.truthy(), gates) {
            (true, true) => "PASS",
            (true, false) => "정상(서술)",
            (false, true) => "REFUTE",
            (false, false) => "편차 초과(서술 — explore 에서 게이트 아님)",
        };
        lines.add(
            Row::of(String::from("| 노드간 VRAM 밸런스 | dev="))
                .text(&na(get(balance, "balance_dev")?))
                .fixed(String::from(" (tol="))
                .text(&na(get(balance, "tolerance")?))
                .fixed(String::from(") → "))
                .lit(state)
                .fixed(String::from(" |"))
                .done(),
        );
    }
    lines.add(String::from(""));
    let is_refute = verdict_name.text_is("REFUTE");
    if is_refute && get(verdict, "refuted_claims")?.truthy() {
        lines.add(String::from("**기각 사유(사람 참고):**"));
        for claim in verdict.required("refuted_claims")?.items()?.iter() {
            lines.add(
                Row::of(String::from("- "))
                    .val(get_or(claim, "claim", &V::string(""))?)
                    .fixed(String::from(" — "))
                    .val(get_or(claim, "reason", &V::string(""))?)
                    .done(),
            );
        }
        for hint in get_or(verdict, "diagnosis_hint", V::empty_array())?
            .items()?
            .iter()
        {
            lines.add(Row::of(String::from("  - 진단 힌트: ")).val(hint).done());
        }
        lines.add(String::from(""));
    }

    let lite = get(index, "lite")?;
    lines.add(String::from(
        "## lite 지표 (full ⊇ lite — 열 집합 중첩 보장)",
    ));
    lines.add(String::from(""));
    if lite.is_object() && get(lite, "table")?.truthy() {
        lines.add(String::from("> full 런이 lite 를 **포함해서 실행**한 결과다(별도 재측정 아님). cold-start TTFT 는 warmup 0 단일요청 측정이라 스윕(warmup 有)이 잴 수 없는 축이다."));
        lines.add(String::from(""));
        lines.raw(lite.required("table")?);
    } else if lite.is_object() && get(lite, "error")?.truthy() {
        lines.add(
            Row::of(String::from("> ⚠ lite 산정 실패: "))
                .val(lite.required("error")?)
                .fixed(String::from(" — 이 report 는 lite 열이 **결손**이다."))
                .done(),
        );
    } else {
        lines.add(String::from("> ⚠ **lite 미포함** — 이 full 런은 lite 를 수집하지 못했다(열 집합 결손). lite 만 돈 다른 모델과 직접 비교하지 마라."));
    }
    lines.add(String::from(""));

    lines.add(String::from(
        "## 부하 스윕 곡선 (client-load · reload 없음)",
    ));
    lines.add(String::from(""));
    lines.add(String::from("> 단일 running serve 에 동시 요청 수만 변화(동시성 축). **동시성=1 행이 판정점**(verdict 재사용). request-rate=inf(각 레벨 포화 측정). config-space(batch×maxlen)는 이 스윕 밖(Max 모드/explorer 소관)."));
    lines.add(String::from(""));
    lines.add(String::from(
        "| 동시성 | decode t/s | 출력 tok/s | 총 tok/s | TTFT p50(ms) | ITL p50(ms) | 완료/실패 |",
    ));
    lines.add(String::from("|---|---|---|---|---|---|---|"));
    let verdict_point = get(index, "verdict_point_level")?;
    for level in list_of(index, "levels")?.iter() {
        let measured = get_or_else(level, "measured", V::empty_object())?;
        let level_name = get(level, "level")?;
        let marker = if level_name.same_value(verdict_point) {
            " ★판정점"
        } else {
            ""
        };
        lines.add(
            Row::of(String::from("| "))
                .val(level_name)
                .lit(marker)
                .fixed(String::from(" | "))
                .text(&na(get(measured, "decode_tps")?))
                .fixed(String::from(" | "))
                .text(&na(get(measured, "output_throughput")?))
                .fixed(String::from(" | "))
                .text(&na(get(measured, "total_token_throughput")?))
                .fixed(String::from(" | "))
                .text(&na(get(measured, "ttft_ms_median")?))
                .fixed(String::from(" | "))
                .text(&na(get(measured, "itl_ms_median")?))
                .fixed(String::from(" | "))
                .text(&na(get(measured, "completed")?))
                .fixed(String::from("/"))
                .text(&na(get(measured, "failed")?))
                .fixed(String::from(" |"))
                .done(),
        );
    }
    lines.add(String::from(""));
    let truncated = get_or(index, "truncated", V::empty_array())?;
    if truncated.truthy() {
        lines.add(String::from(
            "**⚠ 절삭된 부하 레벨(적응 상한 클램프 — 조용히 자르지 않음):**",
        ));
        for item in truncated.items()?.iter() {
            lines.add(Row::of(String::from("- ")).val(item).done());
        }
        lines.add(String::from(""));
    } else {
        lines.add(String::from("_절삭된 레벨 없음(요청 전 레벨 완주)._"));
        lines.add(String::from(""));
    }

    lines.extend(repetition_section(
        index,
        bench_mode_record,
        bench_mode_status,
    )?);

    lines.add(String::from(
        "## 루프라인 컨텍스트 (결정론 상한 — 의심 임계, SLA 아님)",
    ));
    lines.add(String::from(""));
    let roofline_map = if roofline.truthy() {
        roofline
    } else {
        V::empty_object()
    };
    lines.add(String::from("| 지표 | 값 |"));
    lines.add(String::from("|---|---|"));
    let tps = " t/s";
    lines.add(
        Row::of(String::from("| R_fp (forward-pass/s 상한, 100% MBU) | "))
            .text(&na_with_suffix(
                first_truthy(rubric, roofline_map, "R_fp")?,
                tps,
            ))
            .fixed(String::from(" |"))
            .done(),
    );
    lines.add(
        Row::of(String::from("| R_token (spec, accept_len×R_fp) | "))
            .text(&na_with_suffix(
                first_truthy(rubric, roofline_map, "R_token")?,
                tps,
            ))
            .fixed(String::from(" |"))
            .done(),
    );
    lines.add(
        Row::of(String::from("| expected_achievable (루프라인×MBU) | "))
            .text(&na_with_suffix(
                first_truthy(rubric, roofline_map, "expected_achievable")?,
                tps,
            ))
            .fixed(String::from(" |"))
            .done(),
    );
    lines.add(
        Row::of(String::from("| spec(MTP) on (측정) | "))
            .text(&na(get(verdict, "measured_spec_on")?))
            .fixed(String::from(" (accept_len="))
            .text(&na(get(verdict, "measured_accept_len")?))
            .fixed(String::from(") |"))
            .done(),
    );
    lines.add(String::from(""));

    lines.add(String::from("## 측정 환경 스냅샷"));
    lines.add(String::from(""));
    lines.add(String::from("| 키 | 값 |"));
    lines.add(String::from("|---|---|"));
    for key in SNAPSHOT_KEYS {
        let value = get(meta, key)?;
        let labelled;
        let shown = if key == "model_path" {
            labelled = label_path(value, path_labels)?;
            &labelled
        } else {
            value
        };
        lines.add(
            Row::of(String::from("| "))
                .lit(key)
                .fixed(String::from(" | "))
                .text(&na(shown))
                .fixed(String::from(" |"))
                .done(),
        );
    }
    lines.add(
        Row::of(String::from("| 입력 길이(sweep) | "))
            .text(&na(get(index, "input_len")?))
            .fixed(String::from(" |"))
            .done(),
    );
    lines.add(String::from(""));
    lines.add(String::from("---"));
    lines.add(String::from("_결정론 렌더 = `render_report.sh`(LLM 표저작 ✗) · 참조 체인: bench JSON → 이 report → testlog(판정) → devlog(서사)._"));
    lines.into_document()
}

// ── the lite report ───────────────────────────────────────────────────────────

/// `lite_measurement_config()`: the configuration values of a cell declared lite-only (the record's shape is the
/// classification owner's).
pub(crate) fn lite_measurement_config<V: ReportValue>() -> Res<V> {
    let record = declared_lite_record(&agent_runtime_support::json::wire::Record::string(
        LITE_DECLARED_DETAIL,
    ))?;
    Ok(V::object([
        (
            "bench_mode",
            V::from_text(record.required("bench_mode")?.display().into()),
        ),
        ("bench_mode_kind", V::string(bench_mode_kind(&record))),
        (
            "bench_mode_source",
            V::from_text(record.required("bench_mode_source")?.display().into()),
        ),
        ("downgrade_reason", V::null().clone()),
        ("downgrade_reason_source", V::null().clone()),
        ("bench_tool", V::string(LITE_BENCH_TOOL)),
        ("bench_tool_version", V::null().clone()),
        (
            "bench_tool_version_source",
            V::string(LITE_BENCH_TOOL_VERSION_SOURCE),
        ),
        ("repeats", V::int(1)),
        ("repeats_source", V::string(LITE_REPEATS_SOURCE)),
        ("repeats_completed", V::int(1)),
        ("dataset_kind", V::string("synthetic")),
    ]))
}

/// The lite report: the judgement the raw reading carries (moved, not re-decided), the configuration table, the
/// metrics table exactly as the lite owner rendered it, and the environment snapshot of the naming identity.
pub(crate) fn build_lite_md<V: ReportValue>(raw: &V, lite: &V, identity: &V) -> Res<String> {
    let mut lines = Lines::default();
    lines.add(
        Row::of(String::from("# 경량 성능 보고서(lite) — `"))
            .val(identity.required("model")?)
            .fixed(String::from("` @ "))
            .val(identity.required("gpu_model")?)
            .fixed(String::from(" · vLLM "))
            .val(identity.required("vllm_version")?)
            .done(),
    );
    lines.add(String::from(""));
    lines.add(String::from("mode: lite"));
    lines.add(String::from(""));
    lines.add(
        Row::of(String::from("> ⚠ **CARRY-FORWARD 재검증**: 이 보고서는 아래 '측정 환경' 한정의 **lite 스냅샷**이다(그때-그 HW/config). 성능 판정·루프라인·동시성 곡선·반복이 **없다** — lite 는 verdict_rule 에 투입하지 않는다. 성능 baseline 으로 승격하지 말고 소비 전 재측정할 것. 생성일 "))
            .val(get(raw, "measured_utc")?)
            .fixed(String::from("."))
            .done(),
    );
    lines.add(String::from(""));
    lines.add(String::from("## lite 판정 (성립 · 성능 판정 아님)"));
    lines.add(String::from(""));
    lines.add(String::from("| 키 | 값 |"));
    lines.add(String::from("|---|---|"));
    lines.add(
        Row::of(String::from("| lite_verdict | "))
            .text(&na(get(raw, "lite_verdict")?))
            .fixed(String::from(" |"))
            .done(),
    );
    for reason in get_or_else(raw, "lite_verdict_reasons", V::empty_array())?
        .items()?
        .iter()
    {
        lines.add(
            Row::of(String::from("| 사유 | "))
                .text(&replace_text(&reason.display(), '|', "/"))
                .fixed(String::from(" |"))
                .done(),
        );
    }
    lines.add(String::from(""));
    lines.extend(measurement_config_section(&lite_measurement_config::<V>()?)?);
    lines.add(String::from(
        "## lite 지표 (서빙 성공 직후 스냅샷 · inform-only)",
    ));
    lines.add(String::from(""));
    lines.add(
        Row::of(String::from("> cold(warmup 0 단일요청 → cold TTFT) 1회 + warm burst(N="))
            .text(&na(get(raw, "burst_n")?))
            .fixed(String::from(" · conc=1 · warmup 1) 1회. 산정·표 렌더는 `lite_metrics.sh`(결정론)이며 이 문서는 그 표를 옮기지 않고 그대로 싣는다. 결측은 `N/A`(대체값 ✗)."))
            .done(),
    );
    lines.add(String::from(""));
    let table = get(lite, "table")?;
    if table.truthy() {
        lines.raw(table);
    } else {
        lines.add(String::from(
            "> ⚠ lite 표 산정 실패 — 이 리포트는 lite 지표가 **결손**이다.",
        ));
    }
    lines.add(String::from(""));
    lines.add(String::from("## 측정 환경 스냅샷"));
    lines.add(String::from(""));
    lines.add(String::from("| 키 | 값 |"));
    lines.add(String::from("|---|---|"));
    for key in [
        "model",
        "model_source",
        "serving_config",
        "gpu_model",
        "vllm_version",
        "vllm_version_source",
        "vllm_build",
        "topology",
        "quantization",
        "quantization_source",
        "tensor_parallel_size",
    ] {
        lines.add(
            Row::of(String::from("| "))
                .lit(key)
                .fixed(String::from(" | "))
                .text(&get(identity, key)?.table_cell())
                .fixed(String::from(" |"))
                .done(),
        );
    }
    for key in ["burst_n", "backend", "endpoint", "gen_src"] {
        let source = if key == "gen_src" { lite } else { raw };
        lines.add(
            Row::of(String::from("| "))
                .lit(key)
                .fixed(String::from(" | "))
                .text(&get(source, key)?.table_cell())
                .fixed(String::from(" |"))
                .done(),
        );
    }
    lines.add(
        Row::of(String::from("| lite_accept_len | "))
            .text(&get(lite, "accept_len")?.table_cell())
            .fixed(String::from(" |"))
            .done(),
    );
    lines.add(
        Row::of(String::from("| lite_accept_len_src | "))
            .text(&get(lite, "accept_len_src")?.table_cell())
            .fixed(String::from(" |"))
            .done(),
    );
    lines.add(String::from(""));
    lines.add(String::from("---"));
    lines.add(String::from("_결정론 렌더 = `render_report.sh --lite-only`(LLM 표저작 ✗) · 참조 체인: lite raw → 이 report → testlog(판정) → devlog(서사)._"));
    lines.into_document()
}

fn replace_text(text: &str, from: char, to: &str) -> String {
    text.replace(from, to)
}

// ── lite identity ─────────────────────────────────────────────────────────────

fn identity_failure(message: &str) -> Failure {
    Failure::LiteIdentity(message.to_owned())
}

fn word_character(code_point: u32) -> bool {
    char::from_u32(code_point).is_some_and(|c| c == '_' || c.is_alphanumeric())
}

fn ascii_digits(text: &[u32], from: usize) -> usize {
    text[from..]
        .iter()
        .take_while(|&&p| (u32::from('0')..=u32::from('9')).contains(&p))
        .count()
}

/// `[0-9]+\.[0-9]+\.[0-9]+` at `at`: the end of the match.
fn dotted_triple(text: &[u32], at: usize) -> Option<usize> {
    let mut position = at;
    for part in 0..3 {
        let digits = ascii_digits(text, position);
        if digits == 0 {
            return None;
        }
        position += digits;
        if part < 2 {
            if text.get(position) != Some(&u32::from('.')) {
                return None;
            }
            position += 1;
        }
    }
    Some(position)
}

fn starts_at(text: &[u32], at: usize, literal: &str) -> bool {
    let literal: Vec<u32> = literal.chars().map(u32::from).collect();
    text.len() >= at && text[at..].starts_with(&literal)
}

/// The engine-reported build: `\bv(X.Y.Z...)` up to a blank or `)` — the first such word in the log.
fn engine_build(log: &[u32]) -> Option<String> {
    for start in 0..log.len() {
        if log[start] != u32::from('v') || (start > 0 && word_character(log[start - 1])) {
            continue;
        }
        if let Some(triple_end) = dotted_triple(log, start + 1) {
            let end = triple_end
                + log[triple_end..]
                    .iter()
                    .take_while(|&&p| {
                        p != u32::from(')') && !char::from_u32(p).is_some_and(char::is_whitespace)
                    })
                    .count();
            return Some(scalar_text(log[start + 1..end].to_vec()));
        }
    }
    None
}

/// `easy-vllm:X.Y.Z` anywhere in the text.
fn image_tag_version(text: &[u32]) -> Option<String> {
    (0..text.len())
        .filter(|&at| starts_at(text, at, "easy-vllm:"))
        .find_map(|at| {
            let from = at + "easy-vllm:".len();
            dotted_triple(text, from).map(|end| scalar_text(text[from..end].to_vec()))
        })
}

/// `vLLM\s*X.Y.Z` anywhere in the text.
fn config_comment_version(text: &[u32]) -> Option<String> {
    (0..text.len())
        .filter(|&at| starts_at(text, at, "vLLM"))
        .find_map(|at| {
            let mut from = at + 4;
            while from < text.len() && char::from_u32(text[from]).is_some_and(char::is_whitespace) {
                from += 1;
            }
            dotted_triple(text, from).map(|end| scalar_text(text[from..end].to_vec()))
        })
}

/// The `quantization=` value of the engine's config line: `Initializing a V1 LLM engine ... with config: ...`.
fn engine_quantization(log: &[u32]) -> Option<String> {
    let config = (0..log.len())
        .filter(|&at| starts_at(log, at, "Initializing a V1 LLM engine"))
        .find_map(|at| {
            let line_end = log[at..]
                .iter()
                .position(|&p| p == 10)
                .map_or(log.len(), |o| at + o);
            let from = at + "Initializing a V1 LLM engine".len();
            (from..line_end)
                .find(|&candidate| starts_at(&log[..line_end], candidate, "with config:"))
                .map(|candidate| &log[candidate + "with config:".len()..line_end])
        })?;
    let key: Vec<u32> = "quantization=".chars().map(u32::from).collect();
    let is_boundary = |p: u32| {
        char::from_u32(p).is_some_and(char::is_whitespace)
            || [',', '(', '{', '['].contains(&char::from_u32(p).unwrap_or('\0'))
    };
    for at in 0..config.len() {
        let value_at = if at == 0 && config.starts_with(&key) {
            Some(key.len())
        } else if is_boundary(config[at]) && config[at + 1..].starts_with(&key) {
            Some(at + 1 + key.len())
        } else {
            None
        };
        if let Some(from) = value_at {
            let stop = |p: u32| {
                char::from_u32(p).is_some_and(char::is_whitespace)
                    || [',', ')', ']', '}'].contains(&char::from_u32(p).unwrap_or('\0'))
            };
            let run = config[from..].iter().take_while(|&&p| !stop(p)).count();
            if run > 0 {
                return Some(scalar_text(config[from..from + run].to_vec()));
            }
        }
    }
    None
}

/// `str.strip(chars)` for the two quote characters.
fn strip_both_quotes(text: &str) -> String {
    let points = text.chars().map(u32::from).collect::<Vec<_>>();
    let is_quote = |p: &u32| *p == u32::from('"') || *p == u32::from('\'');
    let start = points
        .iter()
        .position(|p| !is_quote(p))
        .unwrap_or(points.len());
    let end = points
        .iter()
        .rposition(|p| !is_quote(p))
        .map_or(start, |i| i + 1);
    scalar_text(points[start..end.max(start)].to_vec())
}

/// The number of `^\s*-\s*role:\s*` matches (a list item with a `role:` key) in a manifest.
fn role_item_count(text: &[u32]) -> usize {
    let mut count = 0;
    let mut position = 0;
    while position <= text.len() {
        if position > 0 && text[position - 1] != 10 {
            position += 1;
            continue;
        }
        let mut at = position;
        let space = |at: &mut usize| {
            while *at < text.len() && char::from_u32(text[*at]).is_some_and(char::is_whitespace) {
                *at += 1;
            }
        };
        space(&mut at);
        if text.get(at) == Some(&u32::from('-')) {
            at += 1;
            space(&mut at);
            if starts_at(text, at, "role:") {
                at += 5;
                space(&mut at);
                count += 1;
                position = at;
                continue;
            }
        }
        position += 1;
    }
    count
}

fn scalar_text(points: Vec<u32>) -> String {
    points.into_iter().filter_map(char::from_u32).collect()
}

fn lower(text: &str) -> String {
    text.to_lowercase()
}

fn or_text<V: ReportValue>(value: Option<String>, fallback: &str) -> V {
    V::from_text(
        value
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| str::to_owned(fallback))
            .into(),
    )
}

/// Where `lite_identity` finds environment variables: the process, or an injected mapping.
pub(crate) enum Environment<'a, V> {
    ProcessVersion(Option<String>),
    Mapping(&'a V),
}

impl<V: ReportValue> Environment<'_, V> {
    fn version(&self) -> Res<V> {
        match self {
            Self::ProcessVersion(version) => Ok(version
                .clone()
                .map_or_else(|| V::null().clone(), |version| V::string(&version))),
            Self::Mapping(map) => get(*map, "EASY_VLLM_VERSION").cloned(),
        }
    }
}

/// The naming and snapshot identity of a lite run, derived from the files its raw reading points at: the model axis
/// (checkpoint basename, lower-cased), the GPU (manifest), the vLLM version (injected environment, image tag,
/// engine log, config comment — first that has one), quantization, tensor parallelism and measuring node. Each
/// value carries a `*_source` saying where it came from. A run whose manifest has no GPU, or that has no model
/// input at all, is refused with `LiteIdentityError` instead of being named `NA`.
pub(crate) fn lite_identity<V: ReportValue>(raw: &V, environment: &Environment<'_, V>) -> Res<V> {
    let config_name = {
        let value = get(raw, "config_name")?;
        if value.truthy() {
            value.display().trim().to_owned()
        } else {
            String::default()
        }
    };
    let config_text = read_text_or_empty(get(raw, "config_yaml")?)?;
    let env_text = read_text_or_empty(get(raw, "env_file")?)?;
    let manifest_text = read_text_or_empty(get(raw, "manifest")?)?;
    let engine_text = read_text_or_empty(get(raw, "engine_log")?)?;
    let Some(gpu_model) = grep_yaml(&manifest_text, "gpu_model").filter(|g| !g.is_empty()) else {
        return Err(identity_failure(&format!(
            "manifest({}) 에 gpu_model 이 없다 — 리포트 이름의 gpu 축을 NA 로 짓지 않는다",
            get(raw, "manifest")?.display()
        )));
    };
    let model_path = grep_yaml(&config_text, "model").unwrap_or_default();
    let base = model_path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .trim();
    let serving_name = grep_env(&env_text, "SERVING_MODEL_NAME");
    let (model, model_source) = if !base.is_empty() {
        (
            lower(base),
            String::from("derived(model_path basename · lowercased)"),
        )
    } else if let Some(name) = serving_name.clone() {
        (name, String::from("fallback(serving_model_name)"))
    } else if !config_name.is_empty() {
        (config_name.clone(), String::from("fallback(config_name)"))
    } else {
        return Err(identity_failure(
            "모델 축을 세울 입력이 없다(config yaml model · SERVING_MODEL_NAME · config_name 전부 부재)",
        ));
    };
    let vllm_build = engine_build(&engine_text.chars().map(u32::from).collect::<Vec<_>>());
    let declared_version = environment.version()?;
    let image_tag = grep_env(&env_text, "IMAGE_TAG");
    let mut version: Option<(V, String)> = None;
    if declared_version.truthy() {
        version = Some((
            declared_version,
            String::from("declared(env EASY_VLLM_VERSION)"),
        ));
    }
    if version.is_none() {
        if let Some(found) = image_tag
            .as_ref()
            .and_then(|tag| image_tag_version(&tag.chars().map(u32::from).collect::<Vec<_>>()))
        {
            version = Some((
                V::from_text(found.into()),
                String::from("derived(envfile IMAGE_TAG)"),
            ));
        }
    }
    if version.is_none() {
        if let Some(build) = &vllm_build {
            if let Some(end) = dotted_triple(&build.chars().map(u32::from).collect::<Vec<_>>(), 0) {
                version = Some((
                    V::string(&build.chars().take(end).collect::<String>()),
                    String::from("measured(engine log 자기보고)"),
                ));
            }
        }
    }
    let (vllm, vllm_source) = match version {
        Some(found) => found,
        None => {
            match config_comment_version(&config_text.chars().map(u32::from).collect::<Vec<_>>()) {
                Some(found) => (
                    V::from_text(found.into()),
                    String::from("declared(config yaml comment)"),
                ),
                None => (
                    V::string("NA"),
                    String::from("absent(env·envfile·엔진 로그·config 모두)"),
                ),
            }
        }
    };
    let measured_quant =
        engine_quantization(&engine_text.chars().map(u32::from).collect::<Vec<_>>())
            .map(|q| strip_both_quotes(q.trim()));
    let declared_quant = grep_yaml(&config_text, "quantization").filter(|q| !q.is_empty());
    let (quant, quant_source) = if let Some(measured) = measured_quant {
        let value = if measured == "None" {
            String::from("none")
        } else {
            lower(&measured)
        };
        (value, String::from("measured(engine log)"))
    } else if let Some(declared) = declared_quant {
        (declared, String::from("declared(config yaml)"))
    } else {
        (String::from("NA"), String::from("absent(both)"))
    };
    let topology = get(raw, "topology")?;
    let tensor_parallel = match grep_yaml(&config_text, "tensor-parallel-size") {
        Some(value) => value,
        None => infer_tensor_parallel(&manifest_text, topology)?,
    };
    let self_role = grep_yaml(&manifest_text, "self_role");
    let (node, node_source) = if topology.text_is("multi") {
        (
            String::from("cluster"),
            String::from("derived(topology=multi — 쌍이 하나의 측정 정체성)"),
        )
    } else if self_role.as_deref() == Some("sub") {
        (
            String::from("sub"),
            String::from("derived(manifest.self_role=sub)"),
        )
    } else if let Some(role) = self_role.filter(|r| !r.is_empty()) {
        (
            String::from("main"),
            Row::of(String::from("derived(manifest.self_role="))
                .text(&role)
                .fixed(String::from(")"))
                .done(),
        )
    } else {
        (
            String::from("main"),
            String::from("defaulted(self_role absent)"),
        )
    };
    let mut identity = vec![
        ("model", V::string(&model)),
        ("model_source", V::string(&model_source)),
        (
            "serving_config",
            V::string(
                &serving_name
                    .filter(|s| !s.is_empty())
                    .or_else(|| (!config_name.is_empty()).then(|| config_name.clone()))
                    .unwrap_or_else(|| String::from("NA")),
            ),
        ),
        ("gpu_model", V::string(&gpu_model.clone())),
        (
            "gpu_key",
            V::from_text(gpu_key_text(&gpu_model.clone().into())),
        ),
        ("vllm_version", vllm),
        ("vllm_version_source", V::from_text(vllm_source.into())),
        ("vllm_build", or_text(vllm_build, "NA")),
        ("topology", topology.clone()),
        ("quantization", V::string(&quant)),
        ("quantization_source", V::string(&quant_source)),
        ("tensor_parallel_size", V::string(&tensor_parallel)),
        ("measured_node", V::from_text(node.into())),
        ("measured_node_source", V::from_text(node_source.into())),
        ("image_tag", or_text(image_tag, "NA")),
    ];
    for (key, source) in [
        ("max_model_len", "max-model-len"),
        ("max_num_seqs", "max-num-seqs"),
        ("kv_cache_memory_bytes", "kv-cache-memory-bytes"),
        ("gpu_memory_utilization", "gpu-memory-utilization"),
    ] {
        identity.push((key, or_text(grep_yaml(&config_text, source), "NA")));
    }
    Ok(V::object(identity))
}

/// Tensor parallelism when the config does not state it: one node's GPUs on a single-node topology, the node
/// list times the GPUs per node otherwise; `1` whenever the manifest cannot say.
fn infer_tensor_parallel(manifest_text: &str, raw_topology: &impl ReportValue) -> Res<String> {
    let gpus_per_node = grep_yaml(manifest_text, "gpus_per_node").filter(|g| !g.is_empty());
    let shown = grep_yaml(manifest_text, "topology")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| raw_topology.display())
        .trim()
        .to_owned();
    let shown = shown.trim_matches('"');
    let integer = |text: &str| match int_from_code_points(text.chars().map(u32::from)) {
        Ok(number) => Ok(Some(number)),
        Err(error) if error.is_type_or_value_error() => Ok(None),
        Err(error) => Err(Failure::from(error)),
    };
    let fallback = String::from("1");
    if shown.starts_with("single") {
        return Ok(match gpus_per_node {
            Some(gpus) => match integer(&gpus)? {
                Some(count) => str::to_owned(&count.max(1.into()).to_string()),
                None => fallback,
            },
            None => fallback,
        });
    }
    let nodes = role_item_count(&manifest_text.chars().map(u32::from).collect::<Vec<_>>());
    Ok(match (nodes, gpus_per_node) {
        (0, _) | (_, None) => fallback,
        (nodes, Some(gpus)) => match integer(&gpus)? {
            Some(count) => {
                str::to_owned(&(num_bigint::BigInt::from(nodes.max(1)) * count).to_string())
            }
            None => fallback,
        },
    })
}

pub const DEFAULT_RECORD_STATUS: &str = ABSENT_RECORD_STATUS;

/// `manifest_path_labels(manifest_path)` as the value the original returns: a list of `(prefix, label)` tuples.
pub(crate) fn manifest_path_labels_value(manifest_path: &Record) -> Res<Record> {
    Ok(Record::Array(
        crate::report_support::manifest_path_labels(manifest_path)?
            .into_iter()
            .map(|(prefix, label)| {
                Record::Array(vec![Record::from_text(prefix), Record::from_text(label)])
            })
            .collect(),
    ))
}

/// `_label_path(value, labels)`.
pub(crate) fn label_path_value<V: ReportValue>(value: &V, labels: &V) -> Res<V> {
    label_path(value, labels)
}

pub(crate) fn lite_identity_with_environment<V: ReportValue>(
    raw: &V,
    environ: Option<&V>,
) -> Res<V> {
    if let Some(environ) = environ {
        return lite_identity(raw, &Environment::Mapping(environ));
    }
    let version = match std::env::var("EASY_VLLM_VERSION") {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(identity_failure("EASY_VLLM_VERSION is not valid UTF-8"));
        }
    };
    lite_identity(raw, &Environment::ProcessVersion(version))
}
