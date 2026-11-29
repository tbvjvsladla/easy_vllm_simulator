//! Bridge between the retiring [`PyValue`] and the native `serde_json::Value` (`contract/types.md` 6절). It lives here, in one place,
//! while consumers move one package at a time; it goes away with `PyValue`.
//!
//! - `Value -> PyValue` is total: `impl From<Value> for PyValue`. Object key order is kept. A `Value` whose numbers came from a
//!   reader without `arbitrary_precision` holds only `i64`, `u64` and finite `f64`, which `PyValue` carries exactly.
//! - `PyValue -> Value` is `TryFrom<&PyValue>` and refuses what JSON cannot carry. It never stringifies, nulls, rounds or
//!   replaces lossy: the refusal says which value and where ([`BridgeError`]).

use crate::text::CodePointString as PyStr;
use crate::pyvalue::{PyDict, PyValue};
use num_bigint::BigInt;
use num_traits::ToPrimitive;
use serde_json::{Map, Number, Value};
use std::fmt;

impl From<Value> for PyValue {
    fn from(value: Value) -> PyValue {
        match value {
            Value::Null => PyValue::None,
            Value::Bool(flag) => PyValue::Bool(flag),
            Value::Number(number) => {
                if let Some(n) = number.as_i64() {
                    PyValue::Int(BigInt::from(n))
                } else if let Some(n) = number.as_u64() {
                    PyValue::Int(BigInt::from(n))
                } else {
                    // Without `arbitrary_precision` every other `Number` is a finite f64.
                    PyValue::Float(number.as_f64().unwrap_or(f64::NAN))
                }
            }
            Value::String(text) => PyValue::Str(PyStr::new(&text)),
            Value::Array(items) => PyValue::List(items.into_iter().map(PyValue::from).collect()),
            Value::Object(map) => {
                // A `Map` has distinct keys, which is exactly what settled entries require.
                let entries: Vec<(PyStr, PyValue)> =
                    map.into_iter().map(|(key, item)| (PyStr::new(&key), PyValue::from(item))).collect();
                PyValue::Dict(PyDict::from_settled_entries(entries))
            }
        }
    }
}

impl From<&Value> for PyValue {
    fn from(value: &Value) -> PyValue {
        PyValue::from(value.clone())
    }
}

/// Compares as `PyValue::from(native) == *historical` without converting containers.
pub fn eq_native_historical(native: &Value, historical: &PyValue) -> bool {
    match (native, historical.peel()) {
        (Value::Array(native), PyValue::List(historical)) => {
            native.len() == historical.len()
                && native
                    .iter()
                    .zip(historical)
                    .all(|(value, other)| eq_native_historical(value, other))
        }
        (Value::Object(native), PyValue::Dict(historical)) => {
            native.len() == historical.len()
                && native.iter().zip(historical.keyed_entries()).all(
                    |((key, value), (key_kind, other_key, other))| {
                        key_kind.is_none()
                            && other_key.equals(key)
                            && eq_native_historical(value, other)
                    },
                )
        }
        (Value::String(text), PyValue::Str(historical)) => historical.equals(text),
        (Value::Null | Value::Bool(_) | Value::Number(_), historical) => {
            &PyValue::from(native) == historical
        }
        _ => false,
    }
}

/// Why a `PyValue` is not a JSON value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BridgeErrorKind {
    /// An `int` outside `i64`/`u64` (its decimal digit count).
    IntOutOfRange { digits: usize },
    /// A `float` that is NaN or an infinity.
    NonFiniteFloat,
    /// A string holding a lone surrogate (not UTF-8).
    LoneSurrogate,
    /// A dict key that is not a string (its Python `repr`).
    NonStringKey { repr: String },
    /// `bytes`, a `tuple`, or an opaque YAML-only object (its Python type name).
    Unsupported { type_name: &'static str },
    /// A container that contains itself (the YAML reader's cycle marker).
    Circular,
}

/// A refusal with the place it happened: `$` is the root, `.key` an object member, `[n]` an array item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BridgeError {
    pub path: String,
    pub kind: BridgeErrorKind,
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = &self.path;
        match &self.kind {
            BridgeErrorKind::IntOutOfRange { digits } => {
                write!(f, "{at}: an integer of {digits} digits does not fit i64 or u64")
            }
            BridgeErrorKind::NonFiniteFloat => write!(f, "{at}: a NaN or infinite float is not JSON"),
            BridgeErrorKind::LoneSurrogate => write!(f, "{at}: a string with a lone surrogate is not UTF-8"),
            BridgeErrorKind::NonStringKey { repr } => write!(f, "{at}: object key {repr} is not a string"),
            BridgeErrorKind::Unsupported { type_name } => write!(f, "{at}: a {type_name} value is not JSON"),
            BridgeErrorKind::Circular => write!(f, "{at}: a container that contains itself is not JSON"),
        }
    }
}

impl std::error::Error for BridgeError {}

impl TryFrom<&PyValue> for Value {
    type Error = BridgeError;

    fn try_from(value: &PyValue) -> Result<Value, BridgeError> {
        convert(value, &mut String::from("$"))
    }
}

fn fail<T>(path: &str, kind: BridgeErrorKind) -> Result<T, BridgeError> {
    Err(BridgeError { path: path.to_string(), kind })
}

fn convert(value: &PyValue, path: &mut String) -> Result<Value, BridgeError> {
    match value.peel() {
        PyValue::None => Ok(Value::Null),
        PyValue::Bool(flag) => Ok(Value::Bool(*flag)),
        PyValue::Int(number) => match (number.to_i64(), number.to_u64()) {
            (Some(n), _) => Ok(Value::Number(n.into())),
            (None, Some(n)) => Ok(Value::Number(n.into())),
            (None, None) => fail(path, BridgeErrorKind::IntOutOfRange { digits: number.magnitude().to_string().len() }),
        },
        PyValue::Float(number) => match Number::from_f64(*number) {
            Some(n) => Ok(Value::Number(n)),
            None => fail(path, BridgeErrorKind::NonFiniteFloat),
        },
        PyValue::Str(text) => match text.to_utf8() {
            Some(s) => Ok(Value::String(s)),
            None => fail(path, BridgeErrorKind::LoneSurrogate),
        },
        PyValue::List(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (at, item) in items.iter().enumerate() {
                let keep = path.len();
                path.push_str(&format!("[{at}]"));
                out.push(convert(item, path)?);
                path.truncate(keep);
            }
            Ok(Value::Array(out))
        }
        PyValue::Dict(dict) => {
            let mut out = Map::new();
            for (other, key, item) in dict.keyed_entries() {
                if let Some(other) = other {
                    return fail(path, BridgeErrorKind::NonStringKey { repr: other.repr.clone() });
                }
                let name = match key.to_utf8() {
                    Some(name) => name,
                    None => return fail(path, BridgeErrorKind::LoneSurrogate),
                };
                let keep = path.len();
                path.push('.');
                path.push_str(&name);
                out.insert(name, convert(item, path)?);
                path.truncate(keep);
            }
            Ok(Value::Object(out))
        }
        PyValue::Opaque(opaque) if opaque.cycle_up().is_some() => fail(path, BridgeErrorKind::Circular),
        other @ (PyValue::Bytes(_) | PyValue::Tuple(_) | PyValue::Opaque(_)) => {
            fail(path, BridgeErrorKind::Unsupported { type_name: other.type_name() })
        }
        PyValue::Shared(inner) => convert(inner, path),
    }
}
