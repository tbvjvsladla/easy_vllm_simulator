//! The tracked conservative substitutes for serving values that could not be derived (plan_26120817 D5 · D5').
//!
//! The values live in `.claude/policies/serving_substitute_ledger.json` with per-entry evidence, not in code. A caller asks for
//! a key; the answer carries the provenance text to record next to the value (`derivation-failed-substitute(...)`). A missing
//! or unreadable ledger, or a missing key, fails closed: there is no code default behind the ledger.

use agent_runtime_support::serde_json::{self, Value};
use std::path::{Path, PathBuf};

/// The ledger path relative to the repository root.
pub const LEDGER: &str = role_contract::repo_input::RepoInput::runtime(".claude/policies/serving_substitute_ledger.json").rel;

/// The provenance word every substituted value carries.
pub const PROVENANCE: &str = "derivation-failed-substitute";

/// One substitute: the value and the provenance text that names its ledger entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Substitute {
    pub value: Value,
    pub source: String,
}

impl Substitute {
    pub fn as_i64(&self) -> Result<i64, String> {
        self.value
            .as_i64()
            .ok_or_else(|| format!("{LEDGER}: value {} is not an integer", self.value))
    }

    pub fn as_f64(&self) -> Result<f64, String> {
        self.value
            .as_f64()
            .ok_or_else(|| format!("{LEDGER}: value {} is not a number", self.value))
    }
}

fn ledger_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("{LEDGER}: current executable unknown: {e}"))?;
    exe.ancestors()
        .map(|dir| dir.join(LEDGER))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| format!("{LEDGER}: not found above {} (fail-closed · no code default)", exe.display()))
}

/// Read one entry from the ledger at `path`.
pub fn lookup_in(path: &Path, key: &str) -> Result<Substitute, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let ledger: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let entry = ledger["entries"]
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["key"] == key))
        .ok_or_else(|| format!("{}: no entry for {key} (fail-closed)", path.display()))?;
    let value = entry.get("value").filter(|value| value.is_number()).cloned().ok_or_else(|| {
        format!("{}: entry {key} has no numeric value (fail-closed)", path.display())
    })?;
    if entry["evidence"].as_str().is_none_or(|evidence| evidence.trim().is_empty()) {
        return Err(format!("{}: entry {key} has no evidence (fail-closed)", path.display()));
    }
    Ok(Substitute {
        value,
        source: format!("{PROVENANCE}(serving_substitute_ledger.json#{key})"),
    })
}

/// Read one entry from the tracked ledger.
pub fn lookup(key: &str) -> Result<Substitute, String> {
    lookup_in(&ledger_path()?, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tracked_ledger_carries_the_three_substitutes_with_evidence() {
        assert_eq!(lookup("max_model_len").unwrap().as_i64().unwrap(), 2048);
        assert_eq!(lookup("kv_cache_dtype_bytes").unwrap().as_i64().unwrap(), 2);
        let weight = lookup("weight_dtype_bytes").unwrap();
        assert_eq!(weight.as_f64().unwrap(), 2.0);
        assert_eq!(weight.source, "derivation-failed-substitute(serving_substitute_ledger.json#weight_dtype_bytes)");
        assert!(lookup("gpu_memory_utilization").is_err(), "no gmu substitute exists (D6)");
    }
}
