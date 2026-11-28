//! `recipe_numeric_api`: the numeric functions as a JSON-lines service for callers that keep their own process.
//!
//! `constants` prints the original modules' constants as one JSON object. `evaluate-jsonl` reads one request object per
//! line (`{id, operation: "module.function", args, kwargs}`) and writes exactly one record per request, in order:
//! `{id, kind: "value", value, stdout, stderr}` or `{id, kind: "exception", type, message, stdout, stderr}`. A tuple
//! result is `{"__tuple__": [...]}`; every other value is plain JSON (NaN, Infinity, large integers and lone surrogates
//! as the common reader and writer carry them). A request that is not a usable request object is answered by a record
//! of kind `exception` with a `RequestError` class, never skipped and never mixed with a function's own exception.

use crate::model_files::wire_text;
use crate::operations::resolve;
use crate::{estimate_vram, quant_table};
use agent_runtime_support::failure::Failure;
use agent_runtime_support::json::call::{BindError, ErrorKind};
use agent_runtime_support::json::wire::{self, Array, Document, Fields, Kind, Number};
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};

/// The constants object (`quant_table` constants plus the two of `estimate_vram`).
pub fn constants() -> PyValue {
    let mut all = quant_table::constants();
    all.set("GIB", PyValue::int(estimate_vram::GIB));
    all.set(
        "KV_BLOCK_ALIGN_BUFFER",
        PyValue::Float(estimate_vram::KV_BLOCK_ALIGN_BUFFER),
    );
    PyValue::Dict(all)
}

/// Tuples become `{"__tuple__": [...]}`, recursively.
fn encode(value: &PyValue) -> PyValue {
    match value {
        PyValue::Tuple(items) => {
            let mut tagged = PyDict::new();
            tagged.set(
                "__tuple__",
                PyValue::List(items.iter().map(encode).collect()),
            );
            PyValue::Dict(tagged)
        }
        PyValue::List(items) => PyValue::List(items.iter().map(encode).collect()),
        PyValue::Dict(map) => {
            let mut copy = PyDict::new();
            for (key, item) in map.iter() {
                copy.insert(key.clone(), encode(item));
            }
            PyValue::Dict(copy)
        }
        other => other.clone(),
    }
}

fn record(id: PyValue, outcome: Result<PyValue, Failure>) -> PyValue {
    let mut row = PyDict::new();
    row.set("id", id);
    match outcome {
        Ok(value) => {
            row.set("kind", PyValue::str("value"));
            row.set("value", encode(&value));
        }
        Err(failure) => {
            row.set("kind", PyValue::str("exception"));
            row.set("type", PyValue::str(failure.class));
            row.set("message", PyValue::Str(failure.message));
        }
    }
    row.set("stdout", PyValue::str(""));
    row.set("stderr", PyValue::str(""));
    PyValue::Dict(row)
}

fn request_error(message: &str) -> Failure {
    Failure::new("RequestError", message)
}

/// Request fields shared by the numeric and model operation owners.
pub(crate) struct WireRequest<'a> {
    pub id: PyValue,
    pub operation: &'a str,
    pub args: Array<'a>,
    pub kwargs: Fields<'a>,
    pub members: Fields<'a>,
}

pub(crate) fn request_bytes(line: &PyStr) -> Result<Vec<u8>, String> {
    line.to_surrogateescape_bytes().map_err(|error| error.to_string())
}

pub(crate) fn read_request(bytes: &[u8]) -> Result<Document<'_>, String> {
    wire::from_stdin(bytes).map_err(|error| format!("not JSON: {error}"))
}

pub(crate) fn wire_value(value: wire::Value<'_>) -> PyValue {
    protocol_value(value, false)
}

/// The observed fixture protocol treats a literal NaN as a shared constant.
pub(crate) fn protocol_value(value: wire::Value<'_>, shared_nan: bool) -> PyValue {
    match value.kind() {
        Kind::Null => PyValue::None,
        Kind::Bool(flag) => PyValue::Bool(flag),
        Kind::Number(Number::Integer(number)) => PyValue::Int(number.parse().expect("valid integer")),
        Kind::Number(Number::Float("NaN")) if shared_nan => {
            agent_runtime_support::pyvalue::json_nan_constant()
        }
        Kind::Number(Number::Float(number)) => PyValue::Float(number.parse().expect("valid float")),
        Kind::String(text) => PyValue::Str(wire_text(text)),
        Kind::Array(items) => PyValue::List(items.iter().map(|value| protocol_value(value, shared_nan)).collect()),
        Kind::Object(fields) => PyValue::Dict(protocol_kwargs(fields, shared_nan)),
    }
}

pub(crate) fn protocol_kwargs(fields: Fields<'_>, shared_nan: bool) -> PyDict {
    let mut kwargs = PyDict::new();
    for (key, value) in fields.iter() {
        kwargs.insert(wire_text(key), protocol_value(value, shared_nan));
    }
    kwargs
}

pub(crate) fn bind_failure(error: BindError<'_>) -> Failure {
    let message = match &error.kind {
        ErrorKind::UnexpectedKeyword(key) => format!(
            "{}() got an unexpected keyword argument {}",
            error.function,
            agent_runtime_support::repr_text::exact::repr_code_points(key.code_points(), 0),
        ),
        _ => error.to_string(),
    };
    Failure::new("TypeError", &message)
}

impl<'a> WireRequest<'a> {
    pub fn parse(
        document: &'a Document<'a>,
        extra_members: Option<&[&str]>,
    ) -> Result<Self, (PyValue, String)> {
        let Kind::Object(members) = document.root().kind() else {
            return Err((PyValue::None, "the request is not an object".into()));
        };
        let Some(id) = members.get("id").map(wire_value) else {
            return Err((PyValue::None, "the request has no id".into()));
        };
        if let Some(extra_members) = extra_members {
            for (key, _) in members.iter() {
                let known = ["id", "operation", "args", "kwargs"].iter().chain(extra_members)
                    .any(|name| key.as_str() == Some(*name));
                if !known {
                    let name = agent_runtime_support::repr_text::exact::repr_code_points(key.code_points(), 0);
                    return Err((id, format!("the request has a member this service does not take: {name}")));
                }
            }
        }
        let operation = match members.get("operation").map(|value| value.kind()) {
            Some(Kind::String(operation)) => operation.as_str().unwrap_or_default(),
            _ => return Err((id, "operation must be a string 'module.function'".into())),
        };
        let args = match members.get("args").map(|value| value.kind()) {
            None => Array::default(),
            Some(Kind::Array(items)) => items,
            Some(_) => return Err((id, "args must be an array".into())),
        };
        let kwargs = match members.get("kwargs").map(|value| value.kind()) {
            None => Fields::default(),
            Some(Kind::Object(map)) => map,
            Some(_) => return Err((id, "kwargs must be an object".into())),
        };
        Ok(Self { id, operation, args, kwargs, members })
    }
}

/// Answers one request line.
pub fn answer(line: &PyStr) -> PyValue {
    let bytes = match request_bytes(line) {
        Ok(bytes) => bytes,
        Err(error) => return record(PyValue::None, Err(request_error(&error))),
    };
    let document = match read_request(&bytes) {
        Ok(document) => document,
        Err(error) => return record(PyValue::None, Err(request_error(&error))),
    };
    let request = match WireRequest::parse(&document, None) {
        Ok(request) => request,
        Err((id, message)) => return record(id, Err(request_error(&message))),
    };
    let outcome = resolve(request.operation)
        .and_then(|function| function.call_wire(request.args, request.kwargs));
    record(request.id, outcome)
}

/// One output line of a record.
pub fn render(row: &PyValue) -> Result<String, Failure> {
    row.dumps_ascii()
        .map_err(|error| Failure::new(error.python_type(), &error.to_string()))
}
