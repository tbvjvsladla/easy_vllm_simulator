//! `estimate_vram.py`: the deterministic VRAM estimate and hard gate (`estimate`), the absolute-KV-clamp model
//! (`estimate_absolute` and its helpers) and the derived limits (`max_feasible_*`). Arithmetic keeps the original's
//! types and order (integers stay arbitrary-precision, floats are IEEE doubles, `int()` truncates), and every function
//! accepts the dynamic values the original accepted and fails with the exception it raised.

use crate::error::{Error, ErrorKind};
use crate::model_files::ModelValue;
use crate::operation_record::{
    div_by_4096, float_div, float_le, float_of, get, integer, int_of, is_null, item, multiply,
    object, optional_field, string, subtract_float, truthy, Members, ObjectFields,
};
use crate::pyexpr::{big, exception, float_of_int, int_div_power_of_two, Res};
use crate::quant_table::{
    is_offline_only_quant, quant_bpw_or_warn, vllm_quant_bpw, FRAMEWORK_OVERHEAD_BYTES,
};
use agent_runtime_support::decimal::int_from_float;
use agent_runtime_support::json::wire::Record;
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive, Zero};

/// `GIB = 1024 ** 3`.
pub const GIB: i64 = 1024 * 1024 * 1024;

/// `KV_BLOCK_ALIGN_BUFFER`: the 2% rounding buffer of the KV block alignment (single owner of the value).
pub const KV_BLOCK_ALIGN_BUFFER: f64 = 1.02;

fn f(number: f64) -> Record {
    Record::Float(number)
}

fn fields<const N: usize>(entries: [(&str, Record); N]) -> Members {
    let Record::Object(fields) = object(entries) else {
        unreachable!("object constructor creates an object");
    };
    fields
}

fn framework_overhead() -> BigInt {
    big(FRAMEWORK_OVERHEAD_BYTES)
}

/// The model parser owns typed weights and layer counts. A standalone
/// report or numeric API caller can still supply heterogeneous fields.
#[derive(Clone, Copy)]
pub(crate) enum EstimateModel<'a> {
    Parsed(&'a crate::model_config::ParsedModel),
    Report(ModelValue<'a>),
}

enum ParameterCount<'a> {
    Parsed(&'a BigInt),
    Report(ModelValue<'a>),
}

impl ParameterCount<'_> {
    fn float(&self) -> Res<f64> {
        match self {
            Self::Parsed(count) => float_of_int(count),
            Self::Report(value) => value.float(),
        }
    }

    fn into_int(self) -> Res<BigInt> {
        match self {
            Self::Parsed(count) => Ok(count.clone()),
            Self::Report(value) => value.int(),
        }
    }
}

impl<'a> EstimateModel<'a> {
    pub(crate) fn prequantized(self) -> Res<bool> {
        match self {
            Self::Parsed(model) => Ok(model.prequantized),
            Self::Report(report) => Ok(report.get("prequantized")?.is_truthy()),
        }
    }

    pub(crate) fn native_quant(self) -> Res<Record> {
        match self {
            Self::Parsed(model) => Ok(model.quant_method.value().to_record()),
            Self::Report(report) => Ok(report.get("quant_method_native")?.to_record()),
        }
    }

    /// The model context vLLM derives and its provenance (`context_length`), `None` when the checkpoint gives none.
    pub(crate) fn context_cap(self) -> Res<Option<(BigInt, String)>> {
        match self {
            Self::Parsed(model) => {
                let value = model.max_position_embeddings.value();
                if !value.is_truthy() {
                    return Ok(None);
                }
                let native = value.int()?;
                Ok(Some(match &model.context_scaling {
                    Some(scaling) => scaling.apply(&native),
                    None => {
                        let source = crate::context_length::native_source(&native);
                        (native, source)
                    }
                }))
            }
            Self::Report(report) => {
                // A parse report carries `derived_max_model_len` only when RoPE changes the context.
                let derived = report.get("derived_max_model_len")?;
                if derived.is_truthy() {
                    let source = report.get("derived_max_model_len_source")?.display_text();
                    return Ok(Some((derived.int()?, source)));
                }
                let value = report.get("max_position_embeddings")?;
                if !value.is_truthy() {
                    return Ok(None);
                }
                let native = value.int()?;
                let source = crate::context_length::native_source(&native);
                Ok(Some((native, source)))
            }
        }
    }

    pub(crate) fn parameters(self) -> Res<Option<BigInt>> {
        self.parameter_count()?
            .map(ParameterCount::into_int)
            .transpose()
    }

    fn parameter_count(self) -> Res<Option<ParameterCount<'a>>> {
        match self {
            Self::Parsed(model) => Ok(model.num_params.as_ref().map(ParameterCount::Parsed)),
            Self::Report(report) => {
                let count = report.get("num_params")?;
                Ok((!count.is_null()).then_some(ParameterCount::Report(count)))
            }
        }
    }

    fn total_layers(self) -> Res<ModelValue<'a>> {
        match self {
            Self::Parsed(model) => Ok(model.num_hidden_layers.value()),
            Self::Report(report) => report.get("num_hidden_layers"),
        }
    }

    fn kv_layers(self) -> Res<Option<BigInt>> {
        let total = self.total_layers()?;
        let full = match self {
            Self::Parsed(model) => model.full_attention_layers().cloned(),
            Self::Report(report) => match optional_int(report.get("num_full_attention_layers")?) {
                Ok(full) => full,
                Err(failure) if matches!(failure.kind(), ErrorKind::Type | ErrorKind::Value) => {
                    None
                }
                Err(failure) => return Err(failure),
            },
        };
        let total = optional_int(total)?;
        Ok(match full {
            Some(full) if full.is_positive() && total.as_ref().is_none_or(|n| &full <= n) => {
                Some(full)
            }
            _ => total,
        })
    }

    fn kv_layer_source(self, kv_layers: &BigInt) -> Res<&'static str> {
        Ok(
            if optional_int(self.total_layers()?)?.as_ref() == Some(kv_layers) {
                "num_hidden_layers"
            } else {
                "num_full_attention_layers"
            },
        )
    }

    fn kv_dimensions(self) -> Res<(ModelValue<'a>, ModelValue<'a>)> {
        match self {
            Self::Parsed(model) => Ok((
                model.num_key_value_heads.value(),
                model.head_dim.value(),
            )),
            Self::Report(report) => {
                Ok((report.get("num_key_value_heads")?, report.get("head_dim")?))
            }
        }
    }
}

fn optional_int(value: ModelValue<'_>) -> Res<Option<BigInt>> {
    (!value.is_null()).then(|| value.int()).transpose()
}

/// The number of layers holding KV cache, with the hybrid count preferred when plausible.
pub fn kv_bearing_layers(parsed: &Record) -> Res<Option<BigInt>> {
    EstimateModel::Report(ModelValue::Wire(parsed)).kv_layers()
}

/// Which axis the model used for the KV layer count.
pub fn kv_layers_source(parsed: &Record) -> Res<&'static str> {
    let model = EstimateModel::Report(ModelValue::Wire(parsed));
    let total = optional_int(model.total_layers()?)?;
    Ok(if model.kv_layers()? == total {
        "num_hidden_layers"
    } else {
        "num_full_attention_layers"
    })
}

const ACTIVATION_BYTES_PER_PARAM: f64 = 0.08;

fn activation_total(param_term: BigInt, context_blocks: f64) -> Res<BigInt> {
    let ctx_term = int_from_float(context_blocks * 150_000_000.0).map_err(exception)?;
    Ok(big(400_000_000) + param_term + ctx_term)
}

/// Activation/scratch bytes (400 MB floor, 0.08 byte per parameter, 150 MB per 4K context).
pub fn activation_bytes(eff_params: &Record, max_model_len: &Record) -> Res<BigInt> {
    let param_term = int_of(&multiply(eff_params, &f(ACTIVATION_BYTES_PER_PARAM))?)?;
    activation_total(param_term, div_by_4096(max_model_len)?)
}

/// Convert parameters before evaluating the supplied context length.
fn estimated_overhead(
    num_params: &Record,
    max_model_len: impl FnOnce() -> Res<Record>,
) -> Res<BigInt> {
    let eff_params = optional_int(ModelValue::Wire(num_params))?.unwrap_or_default();
    Ok(activation_bytes(&integer(eff_params), &max_model_len()?)? + framework_overhead())
}

pub(crate) struct Candidate {
    // IDs and quantization are echoed as supplied, including null and nontext
    // values. A prequantized checkpoint does not inspect the candidate quant.
    pub(crate) id: Record,
    pub(crate) quantization: Record,
    pub(crate) max_model_len: BigInt,
    /// `None` = not emitted: the target vLLM keeps its own default (discrete node, plan_26120817 D6).
    pub(crate) gmu: Option<f64>,
    /// Provenance of an explorer-chosen gmu / context (auto grid only; a supplied candidate carries none).
    pub(crate) gmu_source: Option<String>,
    pub(crate) max_model_len_source: Option<String>,
}

impl Candidate {
    pub(crate) fn from_input(value: ModelValue<'_>) -> Res<Self> {
        Self::from_rank_input(value, None)
    }

    pub(crate) fn from_rank_input(value: ModelValue<'_>, index: Option<usize>) -> Res<Self> {
        let map = value.mapping("get")?;
        let echoed = |key| map.get(key).unwrap_or(ModelValue::NULL).to_record();
        let required = |key| map.get(key).ok_or_else(|| crate::pyexpr::missing_key(key));
        let gmu = required("gpu_memory_utilization")?;
        Ok(Self {
            id: map.get("id").map_or_else(
                || index.map_or(Record::Null, |index| string(&format!("r{}", index + 1))),
                ModelValue::to_record,
            ),
            quantization: echoed("quantization"),
            max_model_len: required("max_model_len")?.int()?,
            // An explicit null is a human "leave it to vLLM"; the key itself stays required.
            gmu: if gmu.is_null() { None } else { Some(gmu.float()?) },
            gmu_source: None,
            max_model_len_source: None,
        })
    }

    pub(crate) fn into_record(self) -> Members {
        let mut record = fields([
            ("id", self.id),
            ("quantization", self.quantization),
            ("max_model_len", integer(self.max_model_len)),
            ("gpu_memory_utilization", self.gmu.map_or(Record::Null, f)),
        ]);
        set_sources(&mut record, self.gmu_source.as_deref(), self.max_model_len_source.as_deref());
        record
    }
}

fn set_sources(record: &mut Members, gmu: Option<&str>, context: Option<&str>) {
    if let Some(source) = gmu {
        record.set("gmu_source", string(source));
    }
    if let Some(source) = context {
        record.set("max_model_len_source", string(source));
    }
}

pub(crate) struct EstimateLimits {
    pub(crate) tp: BigInt,
    pub(crate) budget_gib: f64,
    pub(crate) margin: f64,
    pub(crate) kv_dtype_bytes: BigInt,
}

#[derive(Clone, Copy)]
pub(crate) enum EstimateBudget<'a> {
    Configured(&'a EstimateLimits),
    NumericApi {
        tp: &'a Record,
        budget_gib: &'a Record,
        margin: &'a Record,
        kv_dtype_bytes: &'a Record,
    },
}

impl EstimateBudget<'_> {
    fn kv_dtype_bytes(self) -> Res<BigInt> {
        match self {
            Self::Configured(limits) => Ok(limits.kv_dtype_bytes.clone()),
            Self::NumericApi { kv_dtype_bytes, .. } => int_of(kv_dtype_bytes),
        }
    }

    fn weight_per_device(self, bytes: f64) -> Res<f64> {
        match self {
            Self::Configured(limits) => divide_by(bytes, float_of_int(&limits.tp)?),
            Self::NumericApi { tp, .. } => float_div(bytes, tp),
        }
    }

    fn gate(self, total_gib: f64) -> Res<(f64, bool)> {
        match self {
            Self::Configured(limits) => Ok((
                limits.budget_gib - total_gib,
                total_gib <= limits.budget_gib * limits.margin,
            )),
            Self::NumericApi {
                budget_gib, margin, ..
            } => {
                let headroom = subtract_float(budget_gib, total_gib)?;
                let ceiling = multiply(budget_gib, margin)?;
                Ok((headroom, float_le(total_gib, &ceiling)?))
            }
        }
    }
}

fn divide_by(numerator: f64, denominator: f64) -> Res<f64> {
    if denominator == 0.0 {
        Err(Error::new(
            ErrorKind::DivisionByZero,
            "float division by zero",
        ))
    } else {
        Ok(numerator / denominator)
    }
}

pub(crate) const OFFLINE_QUANT_WARNING: &str = "offline_quant_on_non_prequantized_checkpoint";

/// The `provenance` of every Phase-1 estimate record (the workflow.md provenance vocabulary: an estimate is not `measured`).
pub const ESTIMATE_PROVENANCE: &str = "estimate";

pub(crate) struct Estimate {
    pub(crate) candidate: Candidate,
    pub(crate) offline_quant_warning: bool,
    pub(crate) outcome: Result<EstimateUsage, EstimateError>,
}

pub(crate) struct EstimateUsage {
    weight_gib: f64,
    kv_gib: f64,
    kv_layers: BigInt,
    kv_layers_source: &'static str,
    overhead_gib: f64,
    pub(crate) total_gib: f64,
    pub(crate) headroom_gib: f64,
    pub(crate) gate_pass: bool,
}

pub(crate) enum EstimateError {
    NativeWeightUnknown,
    ParametersUnknown,
    MixedPrecisionNeedsCheckpoint,
    UnknownQuant,
    KvDimensionsUnknown,
}

impl EstimateError {
    fn details(&self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::NativeWeightUnknown => ("native_weight_bytes_unknown", None),
            Self::ParametersUnknown => ("num_params_unknown", None),
            Self::MixedPrecisionNeedsCheckpoint => (
                "mixed_precision_requires_prequantized_checkpoint",
                Some("modelopt_mixed = 층별 혼합 정밀도(vLLM ModelOptMixedPrecisionConfig) — quantization_config.quantized_layers 를 가진 사전양자화 ModelOpt 체크포인트에서만 성립한다(온라인 양자화 불가 · 단일 bpw 없음)"),
            ),
            Self::UnknownQuant => (
                "unknown_quant_method",
                Some("quant 테이블 미등록 ≠ vLLM 미지원 — vLLM 소스/HF 카드로 외부 확인 필요(HITL surface)"),
            ),
            Self::KvDimensionsUnknown => ("kv_dims_unknown", None),
        }
    }
}

impl Estimate {
    pub(crate) fn to_record(&self) -> Members {
        let candidate = &self.candidate;
        let usage = self.outcome.as_ref().ok();
        let field =
            |read: fn(&EstimateUsage) -> f64| usage.map_or(Record::Null, |usage| f(read(usage)));
        let mut record = fields([
            ("id", candidate.id.clone()),
            ("quantization", candidate.quantization.clone()),
            (
                "max_model_len",
                integer(candidate.max_model_len.clone()),
            ),
            ("gpu_memory_utilization", candidate.gmu.map_or(Record::Null, f)),
            ("weight_gib", field(|usage| usage.weight_gib)),
            ("kv_gib", field(|usage| usage.kv_gib)),
            ("overhead_gib", field(|usage| usage.overhead_gib)),
            ("estimated_total_gib", field(|usage| usage.total_gib)),
            ("headroom_gib", field(|usage| usage.headroom_gib)),
            (
                "gate_pass",
                Record::Bool(usage.is_some_and(|usage| usage.gate_pass)),
            ),
        ]);
        set_sources(
            &mut record,
            candidate.gmu_source.as_deref(),
            candidate.max_model_len_source.as_deref(),
        );
        // A Phase-1 number is a formula, never a measurement (plan_26120817 stage 2 · 출처 표시).
        record.set("provenance", string(ESTIMATE_PROVENANCE));
        if self.offline_quant_warning {
            record.set("warning", string(OFFLINE_QUANT_WARNING));
        }
        match &self.outcome {
            Ok(usage) => {
                record.set("kv_layers", integer(usage.kv_layers.clone()));
                record.set("kv_layers_source", string(usage.kv_layers_source));
            }
            Err(error) => {
                let (reason, note) = error.details();
                record.set("error", string(reason));
                if let Some(note) = note {
                    record.set("note", string(note));
                }
            }
        }
        record
    }
}

/// The VRAM estimate and hard gate of one candidate.
pub fn estimate(
    parsed: &Record,
    candidate: &Record,
    tp: &Record,
    budget_gib: &Record,
    margin: &Record,
    kv_dtype_bytes: &Record,
) -> Res<Record> {
    let model = EstimateModel::Report(ModelValue::Wire(parsed));
    let candidate = Candidate::from_input(ModelValue::Wire(candidate))?;
    let budget = EstimateBudget::NumericApi {
        tp,
        budget_gib,
        margin,
        kv_dtype_bytes,
    };
    Ok(Record::Object(
        estimate_candidate(model, candidate, budget)?.to_record(),
    ))
}

pub(crate) fn estimate_candidate(
    model: EstimateModel<'_>,
    candidate: Candidate,
    budget: EstimateBudget<'_>,
) -> Res<Estimate> {
    let mut offline_quant_warning = false;
    let outcome = estimate_usage(model, &candidate, budget, &mut offline_quant_warning)?;
    Ok(Estimate {
        candidate,
        offline_quant_warning,
        outcome,
    })
}

fn estimate_usage(
    model: EstimateModel<'_>,
    candidate: &Candidate,
    budget: EstimateBudget<'_>,
    offline_quant_warning: &mut bool,
) -> Res<Result<EstimateUsage, EstimateError>> {
    let params = model.parameter_count()?;
    let weight_bytes = if model.prequantized()? {
        let weight = match model {
            EstimateModel::Parsed(model) => model
                .native_weight_bytes
                .as_ref()
                .map(float_of_int)
                .transpose()?,
            EstimateModel::Report(report) => {
                let weight = report.get("native_weight_bytes")?;
                (!weight.is_null()).then(|| weight.float()).transpose()?
            }
        };
        let Some(weight) = weight else {
            return Ok(Err(EstimateError::NativeWeightUnknown));
        };
        weight
    } else {
        let quant = &candidate.quantization;
        let Some(params) = &params else {
            return Ok(Err(EstimateError::ParametersUnknown));
        };
        *offline_quant_warning = is_offline_only_quant(quant)?;
        if crate::quant_table::is_mixed_precision_quant(quant)? {
            return Ok(Err(EstimateError::MixedPrecisionNeedsCheckpoint));
        }
        match model {
            EstimateModel::Parsed(model) => {
                let Some(bpw) = crate::quant_table::estimate_bpw(quant, model.serve_bpw, model.checkpoint_weight_bits)? else {
                    return Ok(Err(EstimateError::UnknownQuant));
                };
                params.float()? * bpw
            }
            EstimateModel::Report(report) => {
                let (bpw, _) = quant_bpw_or_warn(quant, &report.get("serve_bpw")?.to_record())?;
                if is_null(&bpw) {
                    return Ok(Err(EstimateError::UnknownQuant));
                }
                float_of(&multiply(&f(params.float()?), &bpw)?)?
            }
        }
    };

    let layers = model.kv_layers()?;
    let (heads, head_dim) = model.kv_dimensions()?;
    let Some(kv_layers) = layers.filter(|_| !heads.is_null() && !head_dim.is_null()) else {
        return Ok(Err(EstimateError::KvDimensionsUnknown));
    };
    let kv_cache = big(2)
        * &kv_layers
        * heads.int()?
        * head_dim.int()?
        * budget.kv_dtype_bytes()?
        * &candidate.max_model_len;

    let params = params
        .map(ParameterCount::into_int)
        .transpose()?
        .unwrap_or_default();
    // Truncate the parameter term before evaluating the context term, including overflow.
    let param_term =
        int_from_float(float_of_int(&params)? * ACTIVATION_BYTES_PER_PARAM).map_err(exception)?;
    let overhead = activation_total(param_term, int_div_power_of_two(&candidate.max_model_len, 12)?)?
        + framework_overhead();
    let per_device = budget.weight_per_device(weight_bytes)? + float_of_int(&kv_cache)?;
    let used = per_device + float_of_int(&overhead)?;
    // The gate sizes the device memory the engine would claim: `used / gmu`. With no gmu (discrete, left to vLLM) it is the
    // bytes the serve needs, `used` itself — the explorer does not assume the upstream default.
    let claimed = match candidate.gmu {
        Some(gmu) => divide_by(used, gmu)?,
        None => used,
    };
    let total_gib = claimed / GIB as f64;
    let (headroom_gib, gate_pass) = budget.gate(total_gib)?;

    Ok(Ok(EstimateUsage {
        weight_gib: weight_bytes / GIB as f64,
        kv_gib: int_div_power_of_two(&kv_cache, 30)?,
        kv_layers_source: model.kv_layer_source(&kv_layers)?,
        kv_layers,
        overhead_gib: int_div_power_of_two(&overhead, 30)?,
        total_gib,
        headroom_gib,
        gate_pass,
    }))
}

/// `per_token_kv_bytes(parsed, kv_dtype_bytes)`: KV bytes of one token (K and V, GQA heads).
pub fn per_token_kv_bytes(parsed: &Record, kv_dtype_bytes: &Record) -> Res<BigInt> {
    let Some(layers) = kv_bearing_layers(parsed)? else {
        return Err(crate::pyexpr::missing_key("num_hidden_layers"));
    };
    Ok(BigInt::from(2)
        * layers
        * int_of(item(parsed, "num_key_value_heads")?)?
        * int_of(item(parsed, "head_dim")?)?
        * int_of(kv_dtype_bytes)?)
}

/// `required_kv_bytes(parsed, max_model_len, batch, kv_dtype_bytes)`: KV bytes for `batch` requests of `max_model_len`
/// tokens plus the 2% block-alignment buffer, truncated.
pub fn required_kv_bytes(
    parsed: &Record,
    max_model_len: &Record,
    batch: &Record,
    kv_dtype_bytes: &Record,
) -> Res<BigInt> {
    let per_token = per_token_kv_bytes(parsed, kv_dtype_bytes)?;
    let base = per_token * int_of(max_model_len)? * int_of(batch)?;
    align_required_kv(&base)
}

pub(crate) fn required_kv_bytes_for_model(
    model: &crate::model_config::ParsedModel,
    tokens: i64,
    kv_dtype_bytes: i64,
) -> Res<BigInt> {
    let input = EstimateModel::Parsed(model);
    let layers = input.kv_layers()?.ok_or_else(|| crate::pyexpr::missing_key("num_hidden_layers"))?;
    let (heads, head_dim) = input.kv_dimensions()?;
    let per_token = big(2) * layers * heads.int()? * head_dim.int()? * kv_dtype_bytes;
    align_required_kv(&(per_token * tokens))
}

fn align_required_kv(base: &BigInt) -> Res<BigInt> {
    int_from_float(float_of_int(base)? * KV_BLOCK_ALIGN_BUFFER).map_err(exception)
}

/// `max_safe_kv_bytes(budget_gib, safety_margin, weights_bytes, overhead_bytes)`: the KV bytes that fit under the
/// ceiling; negative when weights and overhead alone exceed it.
pub fn max_safe_kv_bytes(
    budget_gib: &Record,
    safety_margin: &Record,
    weights_bytes: &Record,
    overhead_bytes: &Record,
) -> Res<BigInt> {
    let ceiling = multiply(&multiply(budget_gib, safety_margin)?, &integer(GIB))?;
    Ok(int_of(&ceiling)? - int_of(weights_bytes)? - int_of(overhead_bytes)?)
}

/// `weights_bytes_for(parsed, quantization)`: the model's weight bytes (the checkpoint's own bytes when pre-quantized,
/// otherwise parameters times the candidate quantization's bytes per weight).
pub fn weights_bytes_for(parsed: &Record, quantization: &Record) -> Res<f64> {
    if truthy(get(parsed, "prequantized")?) {
        let native = get(parsed, "native_weight_bytes")?;
        if is_null(&native) {
            return Err(Error::new(ErrorKind::Value, "native_weight_bytes_unknown"));
        }
        return float_of(native);
    }
    let num_params = get(parsed, "num_params")?;
    if is_null(&num_params) {
        return Err(Error::new(ErrorKind::Value, "num_params_unknown"));
    }
    if crate::quant_table::is_mixed_precision_quant(quantization)? {
        // plan_26111708 B L9: the same named reason as `estimate` (no single bytes-per-weight · pre-quantized only).
        return Err(Error::new(
            ErrorKind::Value,
            "mixed_precision_requires_prequantized_checkpoint",
        ));
    }
    let serve_bpw = get(parsed, "serve_bpw")?;
    let bpw = vllm_quant_bpw(quantization, serve_bpw)?;
    float_of(&multiply(&f(float_of(num_params)?), &bpw)?)
}

/// `estimate_absolute(parsed, candidate, weights_bytes=None, overhead_bytes=None, kv_dtype_bytes=2)`: total VRAM of the
/// absolute KV clamp model, `weights + non-KV overhead + KV` (not divided by the utilization).
pub fn estimate_absolute(
    parsed: &Record,
    candidate: &Record,
    weights_bytes: &Record,
    overhead_bytes: &Record,
    kv_dtype_bytes: &Record,
) -> Res<Record> {
    let quantization = get(candidate, "quantization")?;
    let max_model_len = int_of(item(candidate, "max_model_len")?)?;
    let batch = int_of(optional_field(candidate, "batch", integer(1))?.as_ref())?;

    let weights = if is_null(weights_bytes) {
        weights_bytes_for(parsed, quantization)?
    } else {
        float_of(weights_bytes)?
    };
    let overhead = if is_null(overhead_bytes) {
        let num_params = get(parsed, "num_params")?;
        float_of_int(&estimated_overhead(num_params, || {
            Ok(integer(max_model_len.clone()))
        })?)?
    } else {
        float_of(overhead_bytes)?
    };
    let kv_given = get(candidate, "kv_cache_memory_bytes")?;
    let kv = if is_null(&kv_given) {
        float_of_int(&required_kv_bytes(
            parsed,
            &integer(max_model_len.clone()),
            &integer(batch),
            kv_dtype_bytes,
        )?)?
    } else {
        float_of(&kv_given)?
    };
    let total = weights + overhead + kv;
    let mut result = fields([
        ("weight_gib", f(weights / GIB as f64)),
        ("overhead_gib", f(overhead / GIB as f64)),
        ("kv_gib", f(kv / GIB as f64)),
        ("total_gib", f(total / GIB as f64)),
        ("headroom_gib", Record::Null),
    ]);
    let budget = get(candidate, "budget_gib")?;
    if !is_null(&budget) {
        result.set("headroom_gib", f(float_of(&budget)? - total / GIB as f64));
    }
    Ok(Record::Object(result))
}

/// The weights and overhead the `max_feasible_*` functions use when the caller gives none.
fn limit_inputs(
    parsed: &Record,
    quantization: &Record,
    weights_bytes: &Record,
    overhead_bytes: &Record,
    overhead_length: impl FnOnce() -> Res<Record>,
) -> Res<(Record, Record)> {
    let weights = if is_null(weights_bytes) {
        f(weights_bytes_for(parsed, quantization)?)
    } else {
        weights_bytes.clone()
    };
    let overhead = if is_null(overhead_bytes) {
        let num_params = get(parsed, "num_params")?;
        integer(estimated_overhead(num_params, overhead_length)?)
    } else {
        overhead_bytes.clone()
    };
    Ok((weights, overhead))
}

/// The inputs of the two derived limits that are not the parsed model itself: the budget and the multiplier of its
/// ceiling, the candidate quantization and KV dtype width, and the caller's own weights and overhead when it has them.
pub struct Ceiling<'a> {
    pub budget_gib: &'a Record,
    pub safety_margin: &'a Record,
    pub quantization: &'a Record,
    pub kv_dtype_bytes: &'a Record,
    pub weights_bytes: &'a Record,
    pub overhead_bytes: &'a Record,
}

/// `max_feasible_max_len(parsed, budget_gib, safety_margin, batch, quantization, kv_dtype_bytes, weights_bytes=None,
/// overhead_bytes=None)`: the largest power-of-two context under the ceiling, capped by `max_position_embeddings`; 0
/// when none fits.
pub fn max_feasible_max_len(
    parsed: &Record,
    batch: &Record,
    ceiling: &Ceiling<'_>,
) -> Res<BigInt> {
    let weights = if is_null(ceiling.weights_bytes) {
        f(weights_bytes_for(parsed, ceiling.quantization)?)
    } else {
        ceiling.weights_bytes.clone()
    };
    let cap = get(parsed, "max_position_embeddings")?;
    let overhead = if is_null(ceiling.overhead_bytes) {
        let num_params = get(parsed, "num_params")?;
        integer(estimated_overhead(num_params, || {
            Ok(integer(if is_null(&cap) {
                BigInt::zero()
            } else {
                int_of(&cap)?
            }))
        })?)
    } else {
        ceiling.overhead_bytes.clone()
    };
    let safe_kv = max_safe_kv_bytes(
        ceiling.budget_gib,
        ceiling.safety_margin,
        &weights,
        &overhead,
    )?;
    if !safe_kv.is_positive() {
        return Ok(BigInt::zero());
    }
    let per_token = per_token_kv_bytes(parsed, ceiling.kv_dtype_bytes)?;
    if !per_token.is_positive() {
        return Ok(BigInt::zero());
    }
    let batch = int_of(batch)?;
    if !batch.is_positive() {
        return Ok(BigInt::zero());
    }
    let raw_len = &safe_kv / (per_token * batch);
    if !raw_len.is_positive() {
        return Ok(BigInt::zero());
    }
    let mut power = BigInt::from(1) << (raw_len.bits() as usize - 1);
    if !is_null(&cap) {
        let capped = int_of(&cap)?;
        power = power.min(capped);
    }
    Ok(power)
}

/// `max_feasible_batch(parsed, budget_gib, safety_margin, max_model_len, quantization, kv_dtype_bytes,
/// weights_bytes=None, overhead_bytes=None)`: the largest batch for the given context under the ceiling; 0 when none.
pub fn max_feasible_batch(
    parsed: &Record,
    max_model_len: &Record,
    ceiling: &Ceiling<'_>,
) -> Res<BigInt> {
    let (weights, overhead) = limit_inputs(
        parsed,
        ceiling.quantization,
        ceiling.weights_bytes,
        ceiling.overhead_bytes,
        || Ok(integer(int_of(max_model_len)?)),
    )?;
    let safe_kv = max_safe_kv_bytes(
        ceiling.budget_gib,
        ceiling.safety_margin,
        &weights,
        &overhead,
    )?;
    if !safe_kv.is_positive() {
        return Ok(BigInt::zero());
    }
    let per_token = per_token_kv_bytes(parsed, ceiling.kv_dtype_bytes)?;
    let denominator = per_token * int_of(max_model_len)?;
    if !denominator.is_positive() {
        return Ok(BigInt::zero());
    }
    Ok(safe_kv / denominator)
}

// ── self test ────────────────────────────────────────────────────────────────

/// Per-token KV bytes measured on 2026-08-22 for the Qwen3.8-27B shape (`52.28 GiB / 846,926 tokens`), as the original
/// records it.
const MEASURED_PER_TOKEN_QWEN38_27B: f64 = 66290.0;

/// What `--self-test` printed: the status and both streams.
pub struct SelfTest {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

fn shape(extra: &[(&str, Record)]) -> Record {
    let mut dict = fields([
        ("num_hidden_layers", integer(64)),
        ("is_hybrid", Record::Bool(true)),
        ("num_key_value_heads", integer(4)),
        ("head_dim", integer(256)),
        ("max_position_embeddings", integer(262144)),
        ("num_params", integer(27_000_000_000_i64)),
        ("prequantized", Record::Bool(false)),
        ("serve_bpw", f(2.0)),
    ]);
    for (key, value) in extra {
        dict.set(key, value.clone());
    }
    Record::Object(dict)
}

/// `_self_test()`: the E1-E8 regression of the hybrid-aware KV layer count (no model or hardware needed). The expected
/// values are computed by the formulas, as in the original.
pub fn self_test() -> SelfTest {
    let failures: std::cell::RefCell<Vec<String>> = std::cell::RefCell::new(Vec::new());
    let check = |name: &str, got: Record, want: Record| {
        if got != want {
            failures
                .borrow_mut()
                .push(format!("{name}: got={} want={}", got.repr(), want.repr()));
        }
    };
    let two = || integer(2);
    let dense = {
        let mut value = shape(&[("is_hybrid", Record::Bool(false))]);
        if let Record::Object(dict) = &mut value {
            dict.set("is_hybrid", Record::Bool(false));
        }
        value
    };
    let hybrid = {
        let mut dict = match shape(&[]) {
            Record::Object(dict) => dict,
            _ => unreachable!("an object"),
        };
        // The hybrid shape carries the full-attention count right after the layer count, as in the original literal.
        let mut ordered = Members::new();
        for (key, value) in dict.iter() {
            ordered.set(&key.as_str().expect("ASCII key"), value.clone());
            if key.as_str() == Some("num_hidden_layers") {
                ordered.set("num_full_attention_layers", integer(16));
            }
        }
        dict = ordered;
        Record::Object(dict)
    };
    let cand = Record::Object(fields([
        ("id", string("selftest")),
        ("quantization", Record::Null),
        ("max_model_len", integer(262144)),
        ("gpu_memory_utilization", f(0.90)),
    ]));
    let (one, budget, margin) = (integer(1), f(115.0), f(0.90));
    let run = |parsed: &Record| -> Members {
        match estimate(parsed, &cand, &one, &budget, &margin, &two())
            .expect("the self-test estimate computes")
        {
            Record::Object(dict) => dict,
            _ => unreachable!("an object"),
        }
    };
    let field = |dict: &Members, key: &str| dict.field(key).cloned().unwrap_or(Record::Null);

    let r_h = run(&hybrid);
    check("E1.kv_gib", field(&r_h, "kv_gib"), f(16.0));
    check("E1.kv_layers", field(&r_h, "kv_layers"), integer(16));
    check(
        "E1.kv_layers_source",
        field(&r_h, "kv_layers_source"),
        string("num_full_attention_layers"),
    );

    let r_d = run(&dense);
    check("E2.kv_gib", field(&r_d, "kv_gib"), f(64.0));
    check("E2.kv_layers", field(&r_d, "kv_layers"), integer(64));
    check(
        "E2.kv_layers_source",
        field(&r_d, "kv_layers_source"),
        string("num_hidden_layers"),
    );
    let quarter = |dict: &Members| match field(dict, "kv_gib") {
        Record::Float(value) => value * 4.0,
        _ => f64::NAN,
    };
    check(
        "E2.ratio_is_exactly_quarter",
        f(quarter(&r_h)),
        field(&r_d, "kv_gib"),
    );
    for key in ["weight_gib", "overhead_gib"] {
        check(
            &format!("E2.{key}_unchanged"),
            field(&r_h, key),
            field(&r_d, key),
        );
    }

    let with_full = |base: &Record, value: Record| {
        let mut dict = match base {
            Record::Object(dict) => dict.clone(),
            _ => unreachable!("an object"),
        };
        dict.set("num_full_attention_layers", value);
        Record::Object(dict)
    };
    let layers = |parsed: &Record| match kv_bearing_layers(parsed).expect("computes") {
        Some(number) => integer(number),
        None => Record::Null,
    };
    let all_full = with_full(&dense, integer(64));
    check("E3.layers", layers(&all_full), integer(64));
    check(
        "E3.source",
        string(kv_layers_source(&all_full).expect("computes")),
        string("num_hidden_layers"),
    );

    check(
        "E4.zero",
        layers(&with_full(&dense, integer(0))),
        integer(64),
    );
    check(
        "E4.over",
        layers(&with_full(&dense, integer(99))),
        integer(64),
    );
    check(
        "E4.garbage",
        layers(&with_full(&dense, string("x"))),
        integer(64),
    );

    let kv2 = integer(2);
    let big_value = |number: Res<BigInt>| integer(number.expect("computes"));
    check(
        "E5.per_token_hybrid",
        big_value(per_token_kv_bytes(&hybrid, &kv2)),
        integer(65536),
    );
    check(
        "E5.per_token_dense",
        big_value(per_token_kv_bytes(&dense, &kv2)),
        integer(262144),
    );
    let expected_required = (65536.0 * 262144.0 * KV_BLOCK_ALIGN_BUFFER).trunc();
    check(
        "E5.required_hybrid",
        big_value(required_kv_bytes(
            &hybrid,
            &integer(262144),
            &integer(1),
            &kv2,
        )),
        integer(BigInt::from(expected_required as i64)),
    );

    let per_token = |parsed: &Record| {
        per_token_kv_bytes(parsed, &kv2)
            .expect("computes")
            .to_f64()
            .expect("fits")
    };
    let error_of = |parsed: &Record| {
        (per_token(parsed) - MEASURED_PER_TOKEN_QWEN38_27B).abs() / MEASURED_PER_TOKEN_QWEN38_27B
    };
    let (err_h, err_d) = (error_of(&hybrid), error_of(&dense));
    if !matches!(
        err_h.partial_cmp(&0.05),
        Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
    ) {
        failures.borrow_mut().push(format!(
            "E6.hybrid_vs_measured: 오차 {} > 0.05 (공식이 실측과 어긋난다)",
            agent_runtime_support::repr_text::format_fixed_decimal(err_h, 3)
        ));
    }
    if !matches!(err_d.partial_cmp(&1.0), Some(std::cmp::Ordering::Greater)) {
        failures.borrow_mut().push(format!(
            "E6.dense_vs_measured: 전층 공식 오차 {} — 결함 A 전제가 무너졌다",
            agent_runtime_support::repr_text::format_fixed_decimal(err_d, 3)
        ));
    }

    check(
        "E7.hybrid_gate",
        field(&r_h, "gate_pass"),
        Record::Bool(true),
    );
    check(
        "E7.dense_gate",
        field(&r_d, "gate_pass"),
        Record::Bool(false),
    );

    let weights = f(51.1 * GIB as f64);
    let overhead = f(2.0 * GIB as f64);
    let none = Record::Null;
    let ceiling = Ceiling {
        budget_gib: &budget,
        safety_margin: &margin,
        quantization: &none,
        kv_dtype_bytes: &kv2,
        weights_bytes: &weights,
        overhead_bytes: &overhead,
    };
    let max_len =
        |parsed: &Record| max_feasible_max_len(parsed, &one, &ceiling).expect("computes");
    let (len_h, len_d) = (max_len(&hybrid), max_len(&dense));
    let position_cap = BigInt::from(262144);
    if !(len_h >= &len_d * 4 || len_h == position_cap) {
        failures.borrow_mut().push(format!(
            "E8.max_len: hybrid={len_h} dense={len_d} — 파생 함수가 층수 인지를 안 탄다"
        ));
    }
    let batch = |parsed: &Record| {
        max_feasible_batch(parsed, &integer(32768), &ceiling).expect("computes")
    };
    let (b_h, b_d) = (batch(&hybrid), batch(&dense));
    if !(&b_d * 4 <= b_h && b_h < (&b_d + 1) * 4) {
        failures.borrow_mut().push(format!(
            "E8.batch: hybrid={b_h} dense={b_d} — 4배 대역 밖(층수 인지 미적용 의심)"
        ));
    }

    let failures = failures.into_inner();
    if failures.is_empty() {
        return SelfTest {
            status: 0,
            stdout: "[estimate_vram --self-test] OK — E1~E8 통과 (하이브리드 KV 층수 인지 · plan_26082223 결함 A)\n"
                .to_string(),
            stderr: String::new(),
        };
    }
    let mut stderr = format!("[estimate_vram --self-test] FAIL {} 건:\n", failures.len());
    for failure in &failures {
        stderr.push_str(&format!("  - {failure}\n"));
    }
    SelfTest {
        status: 1,
        stdout: String::new(),
        stderr,
    }
}
