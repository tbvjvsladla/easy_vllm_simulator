//! Small helpers over `serde_json::Value`: key lookup that reads a missing key as `null`, Python-spelled `str`/`repr` text for
//! violation messages, and the few shape tests the registry rules use.

use agent_runtime_support::repr_text;
use agent_runtime_support::serde_json::{Map, Number, Value};

pub static NONE: Value = Value::Null;

/// `d.get(key)` (`null` when absent or when `v` is not an object).
pub fn get<'a>(v: &'a Value, key: &str) -> &'a Value {
    match v {
        Value::Object(d) => d.get(key).unwrap_or(&NONE),
        _ => &NONE,
    }
}

pub fn has(v: &Value, key: &str) -> bool {
    matches!(v, Value::Object(d) if d.contains_key(key))
}

pub fn dict(v: &Value) -> Option<&Map<String, Value>> {
    match v {
        Value::Object(d) => Some(d),
        _ => None,
    }
}

pub fn is_dict(v: &Value) -> bool {
    dict(v).is_some()
}

pub fn list(v: &Value) -> Option<&Vec<Value>> {
    match v {
        Value::Array(l) => Some(l),
        _ => None,
    }
}

/// Python truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(t) => !t.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

/// `x or []` iterated: a list's items; a truthy object's keys; a truthy string's characters; anything else (falsy) nothing.
pub fn or_items(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(l) => l.clone(),
        Value::Object(d) => d.keys().map(|k| Value::String(k.clone())).collect(),
        Value::String(t) => t.chars().map(|c| Value::String(c.to_string())).collect(),
        _ => Vec::new(),
    }
}

pub fn as_str(v: &Value) -> Option<String> {
    match v {
        Value::String(t) => Some(t.clone()),
        _ => None,
    }
}

fn number_repr(n: &Number) -> String {
    if n.is_f64() {
        repr_text::repr_float(n.as_f64().unwrap_or(0.0))
    } else {
        n.to_string()
    }
}

/// `repr(v)`
pub fn repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => number_repr(n),
        Value::String(t) => r(t),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(repr).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, x)| format!("{}: {}", r(k), repr(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// `value.repr()` spelling of [`repr`] (the messages read it off the value).
pub trait ReprExt {
    fn repr(&self) -> String;
}

impl ReprExt for Value {
    fn repr(&self) -> String {
        repr(self)
    }
}

/// `str(v)`
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        other => repr(other),
    }
}

/// `type(v).__name__`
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

/// `repr(s)` of a str
pub fn r(s: &str) -> String {
    repr_text::repr_str(s)
}

pub fn s(text: &str) -> Value {
    Value::String(text.to_string())
}

pub fn opt_s(text: Option<&str>) -> Value {
    text.map(s).unwrap_or(Value::Null)
}

/// `repr(list_of_str)`
pub fn list_repr<I: IntoIterator<Item = S>, S: AsRef<str>>(items: I) -> String {
    let v: Vec<String> = items.into_iter().map(|x| r(x.as_ref())).collect();
    format!("[{}]", v.join(", "))
}

/// `repr((a, b))` of a pair of values.
pub fn pair_repr(a: &Value, b: &Value) -> String {
    format!("({}, {})", repr(a), repr(b))
}

/// `v == n` for an integer literal (a bool or a whole float compares equal, as in Python).
pub fn eq_int(v: &Value, n: i64) -> bool {
    match v {
        Value::Number(x) => x.as_i64() == Some(n) || x.as_f64() == Some(n as f64),
        Value::Bool(b) => (*b as i64) == n,
        _ => false,
    }
}

/// `isinstance(v, str) and v.strip()` style: a non-blank str.
pub fn nonblank_str(v: &Value) -> bool {
    match v {
        Value::String(t) => !crate::pyids::py_strip(t).is_empty(),
        _ => false,
    }
}

/// A dict's keys in their stored order.
pub fn keys(d: &Map<String, Value>) -> Vec<String> {
    d.keys().cloned().collect()
}
