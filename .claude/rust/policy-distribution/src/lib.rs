//! `policy-distribution`: Rust port of `.claude/policies/runtime/verify_distribution.py` (fail-closed acceptance of the
//! five-skill self-contained distribution). Check names, the JSON report (`json.dumps(indent=2, ensure_ascii=False)`
//! key order) and exit codes (0 PASS · 1 FAIL · 2 usage) follow the original; README.md lists the differences (the
//! clock-scan checks, no `policy_as_of`, the policy programs started through their Rust launchers).
pub mod checks;
pub mod cli;
pub mod fsglob;
pub mod pyassert;
pub mod pytext;
pub mod runner;
pub mod toml;

pub use agent_runtime_support::serde_json::{Map, Value};
pub use checks::{
    active_retirement_consumers, codex_discovery_checks, ordered_between_detail, policy_registry_check, shell_array,
    shipped_python_paths, tracked_scratch_paths, verify, verify_with, walk_strings, Hooks,
};
pub use runner::run;

/// A JSON object in insertion order.
pub fn dict(items: Vec<(&str, Value)>) -> Value {
    let mut d = Map::new();
    for (k, v) in items {
        d.insert(k.to_string(), v);
    }
    Value::Object(d)
}

pub fn json_str(text: &str) -> Value {
    Value::String(text.to_string())
}

pub fn json_int(n: i64) -> Value {
    Value::Number(n.into())
}

pub fn list_strs<S: AsRef<str>>(items: &[S]) -> Value {
    Value::Array(items.iter().map(|s| json_str(s.as_ref())).collect())
}

pub fn list_ints(items: &[i64]) -> Value {
    Value::Array(items.iter().map(|&n| json_int(n)).collect())
}

pub fn opt_str(v: &Option<String>) -> Value {
    match v {
        Some(s) => json_str(s),
        None => Value::Null,
    }
}

/// Set keys on an object value (for `check.update(...)`, which keeps an existing key's position).
pub fn update(target: &mut Value, items: Vec<(&str, Value)>) {
    if let Value::Object(d) = target {
        for (k, v) in items {
            d.insert(k.to_string(), v);
        }
    }
}

pub fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(d) => d.get(key),
        _ => None,
    }
}

/// `type(value).__name__` of a JSON value (the AttributeError text of the hint-index probe names it).
pub fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}
