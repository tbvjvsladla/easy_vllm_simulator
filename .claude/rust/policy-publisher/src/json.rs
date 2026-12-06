//! Small helpers over `serde_json::Value` (`agent_runtime_support::serde_json`): building objects, reading fields,
//! the Python-spelled `repr` the publisher's messages carry (shared with the gate: `policy_gate::pytext`), and
//! `json.dumps(..., sort_keys=True[, indent=2])` layouts.

use agent_runtime_support::serde_json::{Map, Number, Value};
pub use policy_gate::pytext::{MapExt, ValueExt};

pub type V = Value;

pub fn s(text: &str) -> V {
    Value::String(text.to_string())
}
pub fn opt_s(text: Option<&str>) -> V {
    text.map(s).unwrap_or(Value::Null)
}
pub fn b(value: bool) -> V {
    Value::Bool(value)
}
pub fn int(value: i64) -> V {
    Value::Number(Number::from(value))
}
pub fn null() -> V {
    Value::Null
}
pub fn list_s<S: AsRef<str>>(items: &[S]) -> V {
    Value::Array(items.iter().map(|x| s(x.as_ref())).collect())
}

/// An object display with string keys, in the given (insertion) order.
pub fn obj(items: Vec<(&str, V)>) -> V {
    let mut d = Map::new();
    for (k, v) in items {
        d.set(k, v);
    }
    Value::Object(d)
}

pub fn dict(value: &V) -> Option<&Map<String, Value>> {
    match value {
        Value::Object(d) => Some(d),
        _ => None,
    }
}
pub fn dict_mut(value: &mut V) -> Option<&mut Map<String, Value>> {
    match value {
        Value::Object(d) => Some(d),
        _ => None,
    }
}
pub fn text(value: &V) -> Option<String> {
    match value {
        Value::String(t) => Some(t.clone()),
        _ => None,
    }
}
/// `d.get(key)` as an owned clone (absent = None).
pub fn get(d: &V, key: &str) -> Option<V> {
    dict(d).and_then(|m| m.get(key)).cloned()
}
pub fn get_str(d: &V, key: &str) -> Option<String> {
    dict(d).and_then(|m| m.get(key)).and_then(text)
}
pub fn is_none(value: &V) -> bool {
    matches!(value, Value::Null)
}
pub fn is_dict(value: &V) -> bool {
    matches!(value, Value::Object(_))
}

/// Python `repr(str)`.
pub fn repr(t: &str) -> String {
    policy_gate::pytext::repr(t)
}
/// Python `repr(value)`.
pub fn repr_v(value: &V) -> String {
    policy_gate::pytext::repr_value(value)
}
/// Python `repr(x)` for `x: str | None`.
pub fn repr_opt(value: Option<&str>) -> String {
    match value {
        Some(t) => repr(t),
        None => "None".to_string(),
    }
}
/// `type(value).__name__`.
pub fn type_name(value: &V) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}
/// `repr(sorted(list_of_str))`.
pub fn repr_sorted<S: AsRef<str>>(items: &[S]) -> String {
    let mut v: Vec<&str> = items.iter().map(|x| x.as_ref()).collect();
    v.sort();
    Value::Array(v.into_iter().map(s).collect()).repr()
}
pub fn cmp_code_points(a: &str, c: &str) -> std::cmp::Ordering {
    // UTF-8 byte order is code point order.
    a.cmp(c)
}

/// Python `a == b` for JSON-shaped values: objects compare by key set (order-free), numbers across int/float/bool.
pub fn py_eq(a: &V, c: &V) -> bool {
    policy_gate::pytext::py_eq(a, c)
}

/// Recursively orders object keys the way `sort_keys=True` does (code-point order).
pub fn sorted_keys(value: &V) -> V {
    match value {
        Value::Object(d) => {
            let mut entries: Vec<(String, V)> =
                d.iter().map(|(k, v)| (k.clone(), sorted_keys(v))).collect();
            entries.sort_by(|a, c| a.0.cmp(&c.0));
            let mut out = Map::new();
            for (k, v) in entries {
                out.insert(k, v);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted_keys).collect()),
        other => other.clone(),
    }
}

/// `json.dumps(value, ensure_ascii=False, sort_keys=True, indent=2)`.
pub fn dumps_pretty_sorted(value: &V) -> String {
    agent_runtime_support::json::pretty(&sorted_keys(value))
}
/// `json.dumps(value, ensure_ascii=False, sort_keys=True)`.
pub fn dumps_compact_sorted(value: &V) -> String {
    agent_runtime_support::json::python_default(&sorted_keys(value))
}
/// `json.dumps(value)` layout (`", "`/`": "` separators, insertion order; non-ASCII stays UTF-8).
pub fn dumps_ascii(value: &V) -> String {
    agent_runtime_support::json::python_default(value)
}
