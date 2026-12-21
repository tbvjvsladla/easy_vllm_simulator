//! The model context the explorer plans against (plan_26120817 D5): derived from the checkpoint the way the target vLLM derives
//! its default `max_model_len`, never capped or replaced by a hand grid.
//!
//! Rule (vLLM v0.34.0 `vllm/config/model.py` `_get_and_verify_max_len`): start from `max_position_embeddings`; for every RoPE
//! parameter set whose `rope_type` is not one that already folds the extension into `max_position_embeddings`
//! (`su`, `longrope`, `llama3`, `yarn`, `deepseek_yarn`, `deepseek_llama_scaling`), multiply by its `factor`; a Gemma3 model
//! is never rescaled; a LongRoPE model defaults to `original_max_position_embeddings`.
//!
//! When the checkpoint gives no `max_position_embeddings` the explorer cannot search the web from inside the binary, so the
//! caller takes the tracked conservative substitute (`serving_substitute` · `max_model_len`) and records its provenance.

use crate::model_files::{ModelObject, ModelValue};

/// RoPE types whose `factor` is already reflected in `max_position_embeddings` (vLLM v0.34.0 `_get_and_verify_max_len`).
const PRE_SCALED_ROPE_TYPES: [&str; 6] = [
    "su",
    "longrope",
    "llama3",
    "yarn",
    "deepseek_yarn",
    "deepseek_llama_scaling",
];

/// How the checkpoint's RoPE settings change the context vLLM derives.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ContextScaling {
    /// `max_position_embeddings × factor` (a non-pre-scaled `rope_type`).
    Factor { factor: f64, rope_type: String },
    /// LongRoPE: vLLM defaults to `original_max_position_embeddings`.
    LongRope { original: num_bigint::BigInt },
}

impl ContextScaling {
    /// Apply to the native `max_position_embeddings`: `(tokens, provenance)`.
    pub(crate) fn apply(&self, native: &num_bigint::BigInt) -> (num_bigint::BigInt, String) {
        match self {
            Self::Factor { factor, rope_type } => {
                let native_f = num_traits::ToPrimitive::to_f64(native).unwrap_or(f64::INFINITY);
                // vLLM: `int(derived_max_model_len * scaling_factor)`.
                let scaled = agent_runtime_support::decimal::int_from_float(native_f * factor)
                    .unwrap_or_else(|_| native.clone());
                (
                    scaled,
                    format!(
                        "derived(max_position_embeddings={native} × rope factor {factor:?} · rope_type={rope_type} · vLLM v0.34.0 _get_and_verify_max_len)"
                    ),
                )
            }
            Self::LongRope { original } => (
                original.clone(),
                format!(
                    "derived(longrope → original_max_position_embeddings={original} · vLLM v0.34.0 _get_and_verify_max_len)"
                ),
            ),
        }
    }
}

/// The provenance of an unscaled `max_position_embeddings`.
pub(crate) fn native_source(native: &num_bigint::BigInt) -> String {
    format!("derived(config max_position_embeddings={native})")
}

fn rope_type_of(params: ModelObject<'_>) -> Option<String> {
    params
        .get("rope_type")
        .or_else(|| params.get("type"))
        .and_then(ModelValue::text)
        .map(|text| text.to_string())
}

/// The RoPE parameter sets of a `rope_parameters` / `rope_scaling` value: the value itself when it names a type, else its
/// object members (transformers 5 keys `rope_parameters` by layer type).
fn parameter_sets(rope: ModelObject<'_>) -> Vec<ModelObject<'_>> {
    if rope.get("rope_type").is_some() || rope.get("type").is_some() || rope.get("factor").is_some() {
        vec![rope]
    } else {
        rope.iter().filter_map(|(_, value)| value.object()).collect()
    }
}

/// The RoPE effect on the derived context, `None` when there is none (no RoPE settings, factor 1, Gemma3).
pub(crate) fn rope_scaling(
    model_type: ModelValue<'_>,
    rope: ModelValue<'_>,
    original_max_position_embeddings: ModelValue<'_>,
) -> Option<ContextScaling> {
    if model_type.text().is_some_and(|text| text.to_string().contains("gemma3")) {
        return None;
    }
    let sets = parameter_sets(rope.object()?);
    if sets.iter().any(|set| rope_type_of(*set).as_deref() == Some("longrope")) {
        return original_max_position_embeddings
            .strict_integer()
            .map(|original| ContextScaling::LongRope { original });
    }
    let mut scaling: Option<(f64, String)> = None;
    for set in sets {
        let rope_type = rope_type_of(set).unwrap_or_else(|| "default".to_owned());
        if PRE_SCALED_ROPE_TYPES.contains(&rope_type.as_str()) {
            continue;
        }
        if let Some(factor) = set.get("factor").and_then(|value| value.float().ok()) {
            scaling = Some((factor, rope_type));
        }
    }
    scaling
        .filter(|(factor, _)| factor.is_finite() && *factor > 0.0 && *factor != 1.0)
        .map(|(factor, rope_type)| ContextScaling::Factor { factor, rope_type })
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runtime_support::serde_json::json;
    use num_bigint::BigInt;

    fn scaling(model_type: &str, rope: agent_runtime_support::serde_json::Value) -> Option<ContextScaling> {
        let model_type = json!(model_type);
        let original = json!(4096);
        rope_scaling(
            ModelValue::Native(&model_type),
            ModelValue::Native(&rope),
            ModelValue::Native(&original),
        )
    }

    #[test]
    fn the_vllm_rule_applies_non_prescaled_factors_only() {
        let linear = scaling("llama", json!({"rope_type": "linear", "factor": 4.0})).unwrap();
        assert_eq!(linear.apply(&BigInt::from(8192)).0, BigInt::from(32768));
        assert!(scaling("qwen3", json!({"rope_type": "yarn", "factor": 4.0})).is_none());
        assert!(scaling("llama", json!({"rope_type": "llama3", "factor": 8.0})).is_none());
        assert!(scaling("gemma3", json!({"rope_type": "linear", "factor": 8.0})).is_none());
        assert!(scaling("llama", json!({"rope_type": "default"})).is_none());
        let per_layer = scaling(
            "x",
            json!({"full_attention": {"rope_type": "dynamic", "factor": 2.0}, "sliding_attention": {"rope_type": "default"}}),
        )
        .unwrap();
        assert_eq!(per_layer.apply(&BigInt::from(1000)).0, BigInt::from(2000));
        let long = scaling("phi3", json!({"type": "longrope", "long_factor": [1.0]})).unwrap();
        assert_eq!(long.apply(&BigInt::from(131072)).0, BigInt::from(4096));
    }
}
