//! The benchmark certificate writer: a port of `publish_benchmark_record.py`.
//!
//! A certificate is the *flat*, machine-readable record "this model was tested on this hardware and configuration
//! and passed". Flat means no nesting, so any later tool can read it with a line scanner; the file is emitted
//! directly rather than through a YAML library to keep that guarantee. It carries the carry-forward header: six
//! strong identity keys (a mismatch voids the certificate) and soft fingerprints (a mismatch only warns).
//!
//! Two grades exist. The **full** certificate (`benchmark_mode: full`, verdict `PASS`) is written only when the
//! sweep passed *and* the bench-mode decision record confirms the full definition (repetitions) was met. The
//! **lite** certificate (`benchmark_mode: lite`, `verdict: not_applicable`) records that serving held up in the
//! minimal scenario; it carries no performance verdict and is the ground for publishing a hint, never for claiming
//! performance. Nothing here judges: every verdict and mode is read from the owners that decide them.

use crate::report_support::{join_report_items, join_text, py, ReportValue, Res};
use crate::wire_text::WireText;

pub const ENTRY_LITE_ONLY: &str = "beta_lite_only_cell";
pub const ENTRY_DEMOTED: &str = "gamma_demoted_lite";
/// Soft fingerprints of a lite certificate (the lite leg measures with `vllm bench serve` only).
pub const LITE_CERT_SOFT_KEYS: [&str; 10] = [
    "image_tag",
    "image_digest",
    "max_model_len",
    "max_num_seqs",
    "kv_cache_memory_bytes",
    "kv_cache_dtype",
    "gpu_memory_utilization",
    "moe_backend",
    "attention_backend",
    "ple_mode",
];
const STRONG_KEYS: [&str; 6] = [
    "model",
    "gpu_model",
    "vllm_version",
    "quantization",
    "topology",
    "tensor_parallel_size",
];
const FULL_SOFT_KEYS: [&str; 32] = [
    "driver_version",
    "cuda_version",
    "image_tag",
    "image_digest",
    "max_model_len",
    "max_num_seqs",
    "kv_cache_memory_bytes",
    "kv_cache_dtype",
    "gpu_memory_utilization",
    "moe_backend",
    "enforce_eager",
    "bench_tool",
    "bench_tool_version",
    "bench_tool_version_source",
    "attention_backend",
    "attention_backend_source",
    "attention_backend_mismatch",
    "moe_backend_source",
    "moe_backend_mismatch",
    "ple_mode",
    "ple_mode_source",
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
    "dataset_provenance",
];

fn get<'a, V: ReportValue>(source: &'a V, key: &str) -> Res<&'a V> {
    source.get_or_null(key)
}

struct Record(Vec<WireText>);

impl Record {
    fn add(&mut self, line: WireText) {
        self.0.push(line);
    }

    fn field(&mut self, key: &str, value: &impl ReportValue) {
        let mut text = py(key);
        text.push_str(": ");
        text.push_text(&crate::wire_text::wire_text(&value.yaml_scalar()));
        self.0.push(text);
    }

    fn field_text(&mut self, key: &str, value: &str) {
        let mut text = py(key);
        text.push_str(": ");
        text.push_str(value);
        self.0.push(text);
    }

    fn into_text(self) -> WireText {
        let mut text = join_text("\n", self.0.into_iter().map(|line| line.to_string()));
        text.push('\n');
        text.into()
    }
}

/// `(lite.get("capacity") or {}).get("main") or {}`.
fn main_capacity<V: ReportValue>(lite: &V) -> Res<&V> {
    let capacity = get(lite, "capacity")?;
    let capacity = if capacity.truthy() {
        capacity
    } else {
        V::empty_object()
    };
    let main = get(capacity, "main")?;
    Ok(if main.truthy() {
        main
    } else {
        V::empty_object()
    })
}

/// The full certificate of a passing sweep, from the sweep index and the verdict.
pub(crate) fn build_yaml<V: ReportValue>(index: &V, verdict: &V) -> Res<WireText> {
    let meta = index
        .checked_field("meta")?
        .unwrap_or_else(|| V::empty_object());
    let rubric = get(verdict, "rubric")?;
    let rubric = if rubric.truthy() {
        rubric
    } else {
        V::empty_object()
    };
    let levels = index
        .checked_field("levels")?
        .unwrap_or_else(|| V::empty_array());
    let mut completed = Vec::new();
    for level in levels.items()?.iter() {
        if get(level, "status")?.text_is("ok") {
            completed.push(get(level, "level")?.display());
        }
    }
    let truncated = index
        .checked_field("truncated")?
        .unwrap_or_else(|| V::empty_array());
    let mut out = Record(Vec::new());
    out.add(WireText::from("# ⚠ CARRY-FORWARD 재검증 필수 — 이건 '그때-그 환경' 한정 측정이다(지도≠정답). 소비 전 재확인하라."));
    out.add(WireText::from(
        "#   강한 일치 키(model/gpu/vllm/quant/topology/tp): 정확일치 실패 시 이 인증서 무효.",
    ));
    out.add(WireText::from("#   model = 체크포인트에서 파생한 **모델 축**(소문자). 운영 조합명은 serving_config 축에 따로 산다."));
    out.add(WireText::from("#   소프트 지문(driver/cuda/image/max-len/kv-bytes/gmu/moe): 불일치 시 stale — 재측정 권고."));
    out.add(WireText::from("#   발행 = full 모드 verdict==PASS 시만(결정론 publish_benchmark_record.sh · inform-record)."));
    out.add(WireText::from("schema_version: 1"));
    out.add(WireText::from("record_type: benchmark_certificate"));
    out.add(WireText::from("verdict: PASS"));
    out.add(WireText::from(""));
    out.add(WireText::from("# --- 강한 일치 키 (정확일치 필요) ---"));
    for key in STRONG_KEYS {
        out.field(key, get(meta, key)?);
    }
    out.add(WireText::from(""));
    out.add(WireText::from(
        "# --- 운영 조합명(모델 축 아님 · 정본 필드) ---",
    ));
    out.field("serving_config", get(meta, "serving_config")?);
    out.field("model_source", get(meta, "model_source")?);
    out.add(WireText::from(""));
    out.add(WireText::from(
        "# --- 소프트 지문 (불일치 시 stale 경고) ---",
    ));
    for key in FULL_SOFT_KEYS {
        out.field(key, get(meta, key)?);
    }
    out.field("ngc_base_tag", get(meta, "ngc_base_tag")?);
    out.add(WireText::from(""));
    out.add(WireText::from("# --- 검증 결과(인증서 본문) ---"));
    out.add(WireText::from("benchmark_mode: full"));
    out.field("decode_tps_conc1", get(verdict, "measured_decode_tps")?);
    out.field("rubric_authority", get(rubric, "authority")?);
    out.field("primary_source", get(rubric, "source")?);
    out.field("primary_tps", get(rubric, "primary")?);
    out.field("floor_tps", get(rubric, "floor")?);
    out.field("tolerance", get(rubric, "tolerance")?);
    out.field("ratio_M_over_primary", get(rubric, "ratio_M_over_primary")?);
    out.field("e_search", get(verdict, "e_search")?);
    out.field("spec_on", get(verdict, "measured_spec_on")?);
    out.field("accept_len", get(verdict, "measured_accept_len")?);
    let levels_text = if completed.is_empty() {
        V::null().clone()
    } else {
        V::from_text(join_text(",", completed).into())
    };
    out.field("sweep_levels", &levels_text);
    let truncated_text = if truncated.truthy() {
        V::from_text(join_report_items("; ", truncated)?.into())
    } else {
        V::null().clone()
    };
    out.field("sweep_truncated", &truncated_text);
    let lite = get(index, "lite")?;
    let lite = if lite.is_object() {
        lite
    } else {
        V::empty_object()
    };
    let capacity = main_capacity(lite)?;
    out.field_text(
        "lite_included",
        if get(lite, "table")?.truthy() {
            "true"
        } else {
            "false"
        },
    );
    out.field("lite_gen_tps_warm", get(lite, "gen_tps")?);
    out.field("lite_gen_src", get(lite, "gen_src")?);
    out.field("lite_cold_ttft_ms", get(lite, "cold_ttft_ms")?);
    out.field("lite_kv_gib", get(lite, "kv_gib")?);
    out.field("lite_gpu_occupancy", get(capacity, "gpu")?);
    out.field("lite_ram_occupancy", get(capacity, "ram")?);
    out.field("lite_accept_len", get(lite, "accept_len")?);
    out.field("lite_accept_len_src", get(lite, "accept_len_src")?);
    let balance = get(verdict, "balance")?;
    if balance.truthy() {
        out.field("node_vram_balance_dev", get(balance, "balance_dev")?);
        out.field("node_vram_balance_pass", get(balance, "pass")?);
    }
    out.field("measured_utc", get(index, "generated_utc")?);
    out.field("measured_node", get(meta, "measured_node")?);
    out.field("measured_node_source", get(meta, "measured_node_source")?);
    out.field(
        "server_alive_at_bench_end",
        get(meta, "server_alive_at_bench_end")?,
    );
    out.field("boundary_exemption", get(meta, "boundary_exemption")?);
    Ok(out.into_text())
}

/// The lite-grade certificate: strong identity, soft fingerprints, the lite metrics and how the cell got here
/// (`entry_path`). `lite` is the lite metrics (or the lite block of a sweep index).
pub(crate) fn build_lite_yaml<V: ReportValue>(
    meta: &V,
    lite: &V,
    measured_utc: &V,
    entry_path: &V,
    verdict_source: &V,
) -> Res<WireText> {
    let mut out = Record(Vec::new());
    out.add(WireText::from("# ⚠ CARRY-FORWARD 재검증 필수 — 이건 '그때-그 환경' 한정 측정이다(지도≠정답). 소비 전 재확인하라."));
    out.add(WireText::from(
        "#   강한 일치 키(model/gpu/vllm/quant/topology/tp): 정확일치 실패 시 이 인증서 무효.",
    ));
    out.add(WireText::from("#   ★ lite 등급 인증서 — 서빙이 실사용 최소 시나리오(cold 1 + warm burst · 동시성 1)에서 **성립**했다는 기록이다."));
    out.add(WireText::from("#     성능 판정(verdict)이 아니다 · 성능 완료 선언의 근거가 될 수 없다(benchmark_mode=full 만). hint 발행 자격의 근거다."));
    out.add(WireText::from(
        "#   발행 = lite_verdict==PASS 시만(결정론 publish_benchmark_record.sh · inform-record).",
    ));
    out.add(WireText::from("schema_version: 1"));
    out.add(WireText::from("record_type: benchmark_certificate"));
    out.add(WireText::from("verdict: not_applicable"));
    out.add(WireText::from(""));
    out.add(WireText::from("# --- 강한 일치 키 (정확일치 필요) ---"));
    for key in STRONG_KEYS {
        out.field(key, get(meta, key)?);
    }
    out.add(WireText::from(""));
    out.add(WireText::from(
        "# --- 운영 조합명(모델 축 아님 · 정본 필드) ---",
    ));
    out.field("serving_config", get(meta, "serving_config")?);
    out.field("model_source", get(meta, "model_source")?);
    out.field("quantization_source", get(meta, "quantization_source")?);
    out.add(WireText::from(""));
    out.add(WireText::from(
        "# --- 소프트 지문 (불일치 시 stale 경고 · 결측 N/A) ---",
    ));
    for key in LITE_CERT_SOFT_KEYS {
        out.field(key, get(meta, key)?);
    }
    out.add(WireText::from("bench_tool: vllm-bench-serve"));
    out.add(WireText::from(""));
    out.add(WireText::from("# --- 등급(인증서 본문) ---"));
    out.add(WireText::from("benchmark_mode: lite"));
    out.add(WireText::from("lite_verdict: PASS"));
    out.field("lite_verdict_source", verdict_source);
    let mut entry = WireText::from("entry_path: ");
    entry.push_text(&crate::wire_text::wire_text(&entry_path.display()));
    out.0.push(entry);
    let capacity = main_capacity(lite)?;
    out.add(WireText::from("lite_included: true"));
    out.field("lite_gen_tps_warm", get(lite, "gen_tps")?);
    out.field("lite_gen_src", get(lite, "gen_src")?);
    out.field("lite_cold_ttft_ms", get(lite, "cold_ttft_ms")?);
    out.field("lite_kv_gib", get(lite, "kv_gib")?);
    out.field("lite_gpu_occupancy", get(capacity, "gpu")?);
    out.field("lite_ram_occupancy", get(capacity, "ram")?);
    out.field("lite_accept_len", get(lite, "accept_len")?);
    out.field("lite_accept_len_src", get(lite, "accept_len_src")?);
    out.field("measured_utc", measured_utc);
    out.field("measured_node", get(meta, "measured_node")?);
    out.field("measured_node_source", get(meta, "measured_node_source")?);
    Ok(out.into_text())
}
