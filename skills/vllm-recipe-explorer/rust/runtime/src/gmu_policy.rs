//! The gpu-memory-utilization rule of the explorer (plan_26120817 D6 · D6''), one owner for every place that needs it.
//!
//! - A human value (a lockset / candidate `gpu_memory_utilization`, a declared `target_gpu.target_gmu`) always wins.
//! - Otherwise the node's manifest `gpu_memory_model` decides: `unified` → [`UNIFIED_GMU`]; `discrete` → no value is emitted
//!   and vLLM keeps its own default. The value vLLM actually applied is then read from the engine log (`measured`).
//! - `gpu_memory_model` absent, null or anything else is an initialization defect: fail closed, never guess.
//!
//! No discrete default is written here or in any ledger: that choice belongs to the target vLLM.

use agent_runtime_support::serde_json::Value;

/// The gmu of a unified-memory node (CPU and GPU share one pool, so the engine must leave the host its share).
///
/// Provenance: [`UNIFIED_GMU_SOURCE`]. This is the only hardcoded serving value plan_26120817 admits (D6), and it is written
/// once here: every other place (Phase-1 candidates, the target-GPU hard clamp, the policy predicate) reads this constant.
pub const UNIFIED_GMU: f64 = 0.90;

/// The provenance recorded next to [`UNIFIED_GMU`] wherever it is used.
pub const UNIFIED_GMU_SOURCE: &str =
    "code-constant(unified-memory gmu 0.90 · plan_26120817 D6 · vLLM: set gmu explicitly on unified-memory devices)";

/// The provenance of a gmu left to the target vLLM (discrete node, nothing declared).
pub const UPSTREAM_DEFAULT_SOURCE: &str =
    "upstream-default(discrete: not emitted · the applied value is measured from the engine log)";

/// The node's memory model, a manifest fact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryModel {
    Unified,
    Discrete,
}

impl MemoryModel {
    pub fn name(self) -> &'static str {
        match self {
            Self::Unified => "unified",
            Self::Discrete => "discrete",
        }
    }

    /// Parse a declared spelling (`unified` / `discrete`, surrounding space ignored); anything else is `None`.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "unified" => Some(Self::Unified),
            "discrete" => Some(Self::Discrete),
            _ => None,
        }
    }

    /// The manifest's `gpu_memory_model`, or the initialization-defect message when it is absent or unknown.
    pub fn from_manifest(manifest: &Value) -> Result<Self, String> {
        let declared = &manifest["gpu_memory_model"];
        declared
            .as_str()
            .and_then(Self::parse)
            .ok_or_else(|| uninitialized_message(declared))
    }

    /// The gmu to emit when nothing human-declared is present: `Some(UNIFIED_GMU)` or `None` (leave it to vLLM).
    pub fn default_gmu(self) -> Option<f64> {
        match self {
            Self::Unified => Some(UNIFIED_GMU),
            Self::Discrete => None,
        }
    }

    /// The provenance of [`Self::default_gmu`].
    pub fn default_gmu_source(self) -> &'static str {
        match self {
            Self::Unified => UNIFIED_GMU_SOURCE,
            Self::Discrete => UPSTREAM_DEFAULT_SOURCE,
        }
    }
}

/// The fail-closed text for an absent / unknown `gpu_memory_model` (plan_26120817 D6'').
pub fn uninitialized_message(declared: &Value) -> String {
    let shown = match declared {
        Value::Null => "부재".to_owned(),
        other => other.to_string(),
    };
    format!(
        "[recipe] FAIL: manifest gpu_memory_model={shown} — unified|discrete 가 아니다. gmu·디바이스 메모리 판정의 권위가 없다(추측 ✗ · /proc/meminfo·GPU 이름으로 메우지 않는다). terraforming_node 초기화 갱신으로 gpu_memory_model 을 채운 뒤 다시 실행하라(plan_26120817 D6'' · fail-closed)."
    )
}

/// The unified-memory hard clamp of a declared target gmu: a declared value above [`UNIFIED_GMU`] on a unified target is
/// lowered to it (`Some(declared)` → the value to use, and whether it was clamped).
pub fn clamp_unified(declared: f64) -> (f64, bool) {
    if declared > UNIFIED_GMU {
        (UNIFIED_GMU, true)
    } else {
        (declared, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runtime_support::serde_json::json;

    #[test]
    fn the_manifest_fact_decides_and_unknown_fails_closed() {
        let unified = MemoryModel::from_manifest(&json!({"gpu_memory_model": "unified"})).unwrap();
        assert_eq!(unified.default_gmu(), Some(UNIFIED_GMU));
        let discrete = MemoryModel::from_manifest(&json!({"gpu_memory_model": " discrete "})).unwrap();
        assert_eq!(discrete.default_gmu(), None);
        assert!(discrete.default_gmu_source().starts_with("upstream-default"));
        for bad in [json!({}), json!({"gpu_memory_model": null}), json!({"gpu_memory_model": "unknown"})] {
            let message = MemoryModel::from_manifest(&bad).unwrap_err();
            assert!(message.contains("terraforming_node 초기화 갱신"), "{message}");
        }
    }

    #[test]
    fn the_unified_clamp_uses_the_one_constant() {
        assert_eq!(clamp_unified(0.95), (UNIFIED_GMU, true));
        assert_eq!(clamp_unified(0.80), (0.80, false));
    }
}
