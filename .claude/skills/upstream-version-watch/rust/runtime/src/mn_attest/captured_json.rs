use super::R;
use crate::shell_json::{Field, ShellJson};
use agent_runtime_support::json;
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use agent_runtime_support::serde_json::Value;

pub(super) fn copy(value: Option<Field<'_>>) -> ShellJson {
    match value {
        Some(Field::Native(value)) => ShellJson::Native(value.clone()),
        Some(Field::Historical(value)) => ShellJson::Historical(value.clone()),
        None => ShellJson::Native(Value::Null),
    }
}

// Captures can contain values that serde_json cannot round-trip. Only containers
// carrying such captures need the historical writer.
pub(super) fn object<const N: usize>(object: Value, captured: [(&str, ShellJson); N]) -> ShellJson {
    let mut output = ShellJson::Native(object);
    for (name, value) in captured {
        insert(&mut output, name, value);
    }
    output
}

pub(super) fn insert(target: &mut ShellJson, name: &str, value: ShellJson) {
    match (target, value) {
        (ShellJson::Native(object), ShellJson::Native(value)) => object[name] = value,
        (ShellJson::Historical(PyValue::Dict(fields)), value) => {
            fields.set(name, value.into_historical());
        }
        (target @ ShellJson::Native(_), ShellJson::Historical(value)) => {
            let ShellJson::Native(object) =
                std::mem::replace(target, ShellJson::Native(Value::Null))
            else {
                unreachable!("native attestation object")
            };
            let PyValue::Dict(mut fields) = PyValue::from(object) else {
                unreachable!("attestation object")
            };
            fields.set(name, value);
            *target = ShellJson::Historical(PyValue::Dict(fields));
        }
        (ShellJson::Historical(_), _) => unreachable!("attestation object"),
    }
}

pub(super) fn array(values: Vec<ShellJson>) -> ShellJson {
    if values.iter().any(is_historical) {
        ShellJson::Historical(PyValue::List(
            values.into_iter().map(ShellJson::into_historical).collect(),
        ))
    } else {
        ShellJson::Native(Value::Array(values.into_iter().map(into_native).collect()))
    }
}

fn is_historical(value: &ShellJson) -> bool {
    matches!(value, ShellJson::Historical(_))
}

fn into_native(value: ShellJson) -> Value {
    match value {
        ShellJson::Native(value) => value,
        ShellJson::Historical(_) => unreachable!("historical captures use the exact writer"),
    }
}

pub(super) fn type_name(value: Field<'_>) -> &'static str {
    match value {
        Field::Native(Value::Null) => "NoneType",
        Field::Native(Value::Bool(_)) => "bool",
        Field::Native(Value::Number(_)) => "int",
        Field::Native(Value::String(_)) => "str",
        Field::Native(Value::Array(_)) => "list",
        Field::Native(Value::Object(_)) => "dict",
        Field::Historical(value) => value.type_name(),
    }
}

pub(super) fn sorted_pretty(document: ShellJson) -> R<String> {
    match document {
        ShellJson::Native(mut value) => {
            value.sort_all_objects();
            Ok(json::pretty(&value))
        }
        ShellJson::Historical(value) => utf8(sorted(&value).dumps_pretty(), "json.dump failed"),
    }
}

pub(super) fn sorted_preimage(document: ShellJson) -> R<String> {
    match document {
        ShellJson::Native(mut value) => {
            value.sort_all_objects();
            Ok(json::python_default(&value))
        }
        ShellJson::Historical(value) => utf8(sorted(&value).dumps_unicode(), "json.dumps failed"),
    }
}

fn utf8(text: Result<PyStr, agent_runtime_support::pyvalue::DumpError>, error: &str) -> R<String> {
    text.map_err(|_| error.to_owned())?
        .to_utf8()
        .ok_or_else(|| "UnicodeEncodeError: surrogates not allowed".into())
}

fn sorted(value: &PyValue) -> PyValue {
    match value {
        PyValue::Dict(fields) => {
            let mut entries: Vec<_> = fields.iter().collect();
            entries.sort_by(|a, b| a.0.code_points().cmp(b.0.code_points()));
            let mut output = PyDict::new();
            for (key, value) in entries {
                output.insert(key.clone(), sorted(value));
            }
            PyValue::Dict(output)
        }
        PyValue::List(items) => PyValue::List(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}
