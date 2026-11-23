//! The Draft-07 subset validator of [`crate::schema`], over `serde_json::Value` instead of `PyValue` (`contract/types.md` 6절, c32).
//!
//! Same keywords, same violation order, same `(reason_code, message)` text and the same [`SchemaError`] as the `PyValue` version;
//! `checks/value_layer_cases.rs` runs both on one set of cases and compares. The messages quote values the way Python's `repr` does
//! (`['string', 'null']`, `True`, `1.0`); that text comes from the py layer's `PyStr::repr` and `float_repr`, so this module
//! stays tied to them until the messages are re-specified natively (a retirement decision for the cell that deletes the py layer).
//!
//! One difference by construction: a `Value` cannot hold an integer outside `i64`/`u64` or a non-finite float, so the cases where
//! the `PyValue` version compares such numbers do not exist here.

use crate::pystr::PyStr;
use crate::pyvalue::float_repr;
pub use crate::schema::{SchemaError, Violation};
use serde_json::{Map, Value};

type Out = Result<Vec<Violation>, SchemaError>;

fn text(value: &Value) -> Option<&str> {
    value.as_str()
}

fn py_repr_str(text: &str) -> String {
    PyStr::new(text).repr()
}

/// Python `repr(value)` of a JSON value.
fn repr(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(number) => match (number.as_i64(), number.as_u64()) {
            (Some(n), _) => n.to_string(),
            (None, Some(n)) => n.to_string(),
            _ => float_repr(number.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(s) => py_repr_str(s),
        Value::Array(items) => format!("[{}]", items.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Value::Object(map) => {
            format!("{{{}}}", map.iter().map(|(k, v)| format!("{}: {}", py_repr_str(k), repr(v))).collect::<Vec<_>>().join(", "))
        }
    }
}

/// Python `str(value)`: a string is itself, everything else its repr.
fn display_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => repr(other),
    }
}

/// Python `type(value).__name__`.
fn type_name(value: &Value) -> &'static str {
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

fn is_number(value: &Value) -> bool {
    value.is_number()
}

fn as_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// Python `==` between JSON values (`1 == 1.0`, `True == 1`; nothing else crosses types).
fn py_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Bool(x), Value::Number(_)) | (Value::Number(_), Value::Bool(x)) => {
            let other = if matches!(a, Value::Bool(_)) { b } else { a };
            as_f64(other) == Some(if *x { 1.0 } else { 0.0 })
        }
        (Value::Number(x), Value::Number(y)) => {
            if !x.is_f64() && !y.is_f64() {
                (x.as_i64(), x.as_u64()) == (y.as_i64(), y.as_u64())
            } else {
                x.as_f64() == y.as_f64()
            }
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_eq(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| py_eq(v, w)))
        }
        (Value::Null, Value::Null) => true,
        (Value::String(x), Value::String(y)) => x == y,
        _ => false,
    }
}

fn is_bool(v: &Value) -> bool {
    v.is_boolean()
}

fn type_matches(value: &Value, json_type: &str) -> Result<bool, SchemaError> {
    Ok(match json_type {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "integer" => matches!(value, Value::Number(n) if !n.is_f64()),
        "number" => is_number(value),
        "boolean" => is_bool(value),
        "null" => value.is_null(),
        other => {
            return Err(SchemaError {
                class: "ValueError",
                message: format!("completion_gate: schema uses unsupported type keyword {}", py_repr_str(other)),
            })
        }
    })
}

fn field(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn resolve_ref<'a>(reference: &str, root: &'a Value) -> Result<&'a Value, SchemaError> {
    if !reference.starts_with("#/") {
        return Err(SchemaError {
            class: "ValueError",
            message: format!("completion_gate: only local $ref is supported, got {}", py_repr_str(reference)),
        });
    }
    let mut node = root;
    for part in reference[2..].split('/') {
        match node.as_object().and_then(|d| d.get(part)) {
            Some(next) => node = next,
            None => return Err(SchemaError { class: "KeyError", message: py_repr_str(part) }),
        }
    }
    Ok(node)
}

/// `validate_against_schema(instance, schema)`.
pub fn validate_against_schema(instance: &Value, schema: &Value) -> Out {
    validate(instance, schema, schema, "")
}

/// The four-argument form: a sub-schema checked against its document's `root` (for local `$ref`), violations labelled from `path`.
pub fn validate_against_schema_at(instance: &Value, schema: &Value, root: &Value, path: &str) -> Out {
    validate(instance, schema, root, path)
}

fn validate(instance: &Value, schema: &Value, root: &Value, path: &str) -> Out {
    let empty = Map::new();
    let schema_dict = schema.as_object().unwrap_or(&empty);
    let mut violations: Vec<Violation> = Vec::new();
    let label = if path.is_empty() { "$" } else { path };
    if let Some(reference) = schema_dict.get("$ref") {
        let target = resolve_ref(text(reference).unwrap_or_default(), root)?;
        return validate(instance, target, root, path);
    }
    if let Some(kind) = schema_dict.get("type") {
        let allowed: Value = match kind {
            Value::Array(_) => kind.clone(),
            _ => Value::Array(vec![kind.clone()]),
        };
        let mut matched = false;
        if let Value::Array(items) = &allowed {
            for t in items {
                if type_matches(instance, text(t).unwrap_or_default())? {
                    matched = true;
                    break;
                }
            }
        }
        if !matched {
            violations.push((
                format!("SCHEMA_TYPE_MISMATCH:{label}"),
                format!("{label}: expected type {}, got {} ({})", repr(&allowed), type_name(instance), repr(instance)),
            ));
            return Ok(violations);
        }
    }
    if let Some(Value::Array(subs)) = schema_dict.get("allOf") {
        for sub in subs {
            violations.extend(validate(instance, sub, root, path)?);
        }
    }
    if let Some(cond) = schema_dict.get("if") {
        if validate(instance, cond, root, path)?.is_empty() {
            if let Some(then) = schema_dict.get("then") {
                violations.extend(validate(instance, then, root, path)?);
            }
        } else if let Some(other) = schema_dict.get("else") {
            violations.extend(validate(instance, other, root, path)?);
        }
    }
    if let Some(expected) = schema_dict.get("const") {
        if !py_eq(instance, expected) || is_bool(instance) != is_bool(expected) {
            violations.push((
                format!("SCHEMA_CONST_VIOLATION:{label}"),
                format!("{label}: must equal {}, got {}", repr(expected), repr(instance)),
            ));
        }
    }
    if let Some(allowed) = schema_dict.get("enum") {
        let items: &[Value] = match allowed {
            Value::Array(l) => l,
            _ => &[],
        };
        if !items.iter().any(|v| py_eq(instance, v) && is_bool(instance) == is_bool(v)) {
            violations.push((
                format!("SCHEMA_ENUM_VIOLATION:{label}"),
                format!("{label}: {} is not one of {}", repr(instance), repr(allowed)),
            ));
        }
    }
    if let (Value::String(s), Some(min)) = (instance, schema_dict.get("minLength")) {
        if let Some(m) = as_f64(min) {
            let length = s.chars().count();
            if (length as f64) < m {
                violations.push((
                    format!("SCHEMA_MIN_LENGTH_VIOLATION:{label}"),
                    format!("{label}: length {length} < minLength {}", display_text(min)),
                ));
            }
        }
    }
    if is_number(instance) {
        if let Some(min) = schema_dict.get("minimum") {
            if let (Some(i), Some(m)) = (as_f64(instance), as_f64(min)) {
                if i < m {
                    violations.push((
                        format!("SCHEMA_MINIMUM_VIOLATION:{label}"),
                        format!("{label}: {} < minimum {}", repr(instance), display_text(min)),
                    ));
                }
            }
        }
    }
    if let (Value::Array(items), Some(min)) = (instance, schema_dict.get("minItems")) {
        if let Some(m) = as_f64(min) {
            if (items.len() as f64) < m {
                violations.push((
                    format!("SCHEMA_MIN_ITEMS_VIOLATION:{label}"),
                    format!("{label}: length {} < minItems {}", items.len(), display_text(min)),
                ));
            }
        }
    }
    if let Value::Object(inst) = instance {
        let props = schema_dict.get("properties").and_then(Value::as_object).unwrap_or(&empty);
        if let Some(Value::Array(req)) = schema_dict.get("required") {
            for key in req {
                let key = text(key).unwrap_or_default();
                if !inst.contains_key(key) {
                    let f = field(path, key);
                    violations.push((format!("SCHEMA_MISSING_REQUIRED_KEY:{f}"), format!("{f}: required property is missing")));
                }
            }
        }
        let additional = schema_dict.get("additionalProperties");
        if matches!(additional, Some(Value::Bool(false))) {
            for key in inst.keys() {
                if !props.contains_key(key) {
                    let f = field(path, key);
                    violations.push((
                        format!("SCHEMA_UNKNOWN_PROPERTY:{f}"),
                        format!("{f}: unrecognized property (additionalProperties: false)"),
                    ));
                }
            }
        }
        for (key, sub) in props {
            if let Some(value) = inst.get(key) {
                violations.extend(validate(value, sub, root, &field(path, key))?);
            }
        }
        if let Some(extra) = additional.filter(|v| v.is_object()) {
            for (key, value) in inst {
                if !props.contains_key(key) {
                    violations.extend(validate(value, extra, root, &field(path, key))?);
                }
            }
        }
    }
    if let (Value::Array(items), Some(sub)) = (instance, schema_dict.get("items")) {
        for (i, item) in items.iter().enumerate() {
            violations.extend(validate(item, sub, root, &format!("{path}[{i}]"))?);
        }
    }
    Ok(violations)
}
