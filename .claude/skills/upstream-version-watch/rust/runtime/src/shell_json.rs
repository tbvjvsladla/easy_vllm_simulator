//! Native JSON for shell reports and open ledger records, with exact historical JSON at the I/O boundary.

use agent_runtime_support::pyjson::{self, LoadError};
use agent_runtime_support::pystr::{is_python_space, PyStr};
use agent_runtime_support::pyvalue::PyValue;
use agent_runtime_support::serde_json::{self, Value};
use std::borrow::Cow;
use std::io::Read;

pub enum ShellJson {
    Native(Value),
    Historical(PyValue),
}

impl ShellJson {
    pub fn text(text: &str) -> Result<Self, LoadError> {
        if let Some(value) = native(text.as_bytes()) {
            return Ok(Self::Native(value));
        }
        pyjson::loads(text).map(Self::Historical)
    }

    pub fn stdin() -> Option<Self> {
        let mut bytes = Vec::new();
        std::io::stdin().read_to_end(&mut bytes).ok()?;
        if let Some(value) = native(&bytes) {
            return Some(Self::Native(value));
        }
        pyjson::loads_text(&pyjson::decode_stdin_text(&bytes))
            .ok()
            .map(Self::Historical)
    }

    pub fn file(bytes: &[u8]) -> Result<Self, LoadError> {
        if let Some(value) = native(bytes) {
            return Ok(Self::Native(value));
        }
        pyjson::loads_text(&pyjson::decode_file_text(bytes)?).map(Self::Historical)
    }

    pub fn root(&self) -> Field<'_> {
        match self {
            Self::Native(value) => Field::Native(value),
            Self::Historical(value) => Field::Historical(value),
        }
    }

    pub(crate) fn into_historical(self) -> PyValue {
        match self {
            Self::Native(value) => value.into(),
            Self::Historical(value) => value,
        }
    }
}

fn native(bytes: &[u8]) -> Option<Value> {
    let value = serde_json::from_str(std::str::from_utf8(bytes).ok()?).ok()?;
    // The shell readers can observe exact integer digits, float truthiness and Python
    // display text. A native f64 may also represent a rounded integer or integer -0.
    fn has_float(value: &Value) -> bool {
        match value {
            Value::Number(number) => number.is_f64(),
            Value::Object(fields) => fields.values().any(has_float),
            Value::Array(items) => items.iter().any(has_float),
            _ => false,
        }
    }
    (!has_float(&value)).then_some(value)
}

#[derive(Clone, Copy)]
pub enum Field<'a> {
    Native(&'a Value),
    Historical(&'a PyValue),
}

impl<'a> Field<'a> {
    // Outer None marks a non-object, which shell reports distinguish from a missing key.
    pub fn member(self, key: &str) -> Option<Option<Self>> {
        match self {
            Self::Native(Value::Object(fields)) => Some(fields.get(key).map(Self::Native)),
            Self::Historical(PyValue::Dict(fields)) => Some(fields.get(key).map(Self::Historical)),
            _ => None,
        }
    }

    pub(crate) fn get(self, key: &str) -> Option<Self> {
        self.member(key).flatten()
    }

    pub(crate) fn object_len(self) -> Option<usize> {
        match self {
            Self::Native(Value::Object(fields)) => Some(fields.len()),
            Self::Historical(PyValue::Dict(fields)) => Some(fields.len()),
            _ => None,
        }
    }

    // Provenance projects a lone surrogate in a key to empty UTF-8 text.
    pub(crate) fn object(self) -> Option<impl Iterator<Item = (Cow<'a, str>, Self)>> {
        let (native, historical) = match self {
            Self::Native(Value::Object(fields)) => (Some(fields), None),
            Self::Historical(PyValue::Dict(fields)) => (None, Some(fields)),
            _ => return None,
        };
        Some(
            native
                .into_iter()
                .flatten()
                .map(|(key, value)| (Cow::Borrowed(key.as_str()), Self::Native(value)))
                .chain(historical.into_iter().flat_map(|fields| {
                    fields.iter().map(|(key, value)| {
                        (
                            Cow::Owned(key.to_utf8().unwrap_or_default()),
                            Self::Historical(value),
                        )
                    })
                })),
        )
    }

    pub(crate) fn equals_count(self, count: usize) -> bool {
        match self {
            Self::Native(Value::Number(number)) => number.as_u64() == Some(count as u64),
            Self::Native(Value::Bool(flag)) => usize::from(*flag) == count,
            Self::Historical(value) => value.equals_int(&count.into()),
            _ => false,
        }
    }

    pub fn truthy(self) -> bool {
        match self {
            Self::Native(value) => match value {
                Value::Null => false,
                Value::Bool(flag) => *flag,
                Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
                Value::String(text) => !text.is_empty(),
                Value::Array(items) => !items.is_empty(),
                Value::Object(fields) => !fields.is_empty(),
            },
            Self::Historical(value) => value.is_truthy(),
        }
    }

    pub fn is_null(self) -> bool {
        matches!(
            self,
            Self::Native(Value::Null) | Self::Historical(PyValue::None)
        )
    }

    pub fn string(self) -> Option<std::borrow::Cow<'a, str>> {
        match self {
            Self::Native(Value::String(text)) => Some(text.into()),
            Self::Historical(PyValue::Str(text)) => text.to_utf8().map(Into::into),
            _ => None,
        }
    }

    pub fn array(self) -> Option<impl Iterator<Item = Self>> {
        let (native, historical) = match self {
            Self::Native(Value::Array(items)) => (items.as_slice(), &[][..]),
            Self::Historical(PyValue::List(items)) => (&[][..], items.as_slice()),
            _ => return None,
        };
        Some(
            native
                .iter()
                .map(Self::Native)
                .chain(historical.iter().map(Self::Historical)),
        )
    }

    pub fn item_count(self) -> Option<usize> {
        match self {
            Self::Native(Value::Object(fields)) => Some(fields.len()),
            Self::Native(Value::String(text)) => Some(text.chars().count()),
            Self::Historical(PyValue::Dict(fields)) => Some(fields.len()),
            Self::Historical(PyValue::Str(text)) => Some(text.len()),
            _ => self.array().map(Iterator::count),
        }
    }

    pub fn stripped_len(self) -> Option<usize> {
        match self {
            Self::Native(Value::String(text)) => Some(strip(text).chars().count()),
            Self::Historical(PyValue::Str(text)) => Some(text.strip().len()),
            _ if !self.truthy() => Some(0),
            _ => None,
        }
    }

    pub fn display(self) -> String {
        match self {
            Self::Native(Value::String(text)) => text.clone(),
            Self::Native(Value::Null) => "None".to_string(),
            Self::Native(Value::Bool(true)) => "True".to_string(),
            Self::Native(Value::Bool(false)) => "False".to_string(),
            Self::Native(Value::Number(number)) if !number.is_f64() => number.to_string(),
            // parity-summary, delivery-source, chat-verdict and open-sessions print
            // these fields with Python str(), including containers and quoted members.
            Self::Native(value) => display_py(&PyValue::from(value).display_text()),
            Self::Historical(value) => display_py(&value.display_text()),
        }
    }

    pub fn is_string(self) -> bool {
        matches!(
            self,
            Self::Native(Value::String(_)) | Self::Historical(PyValue::Str(_))
        )
    }

    pub fn positive_integer(self) -> Option<String> {
        match self {
            Self::Native(Value::Number(number)) => {
                number.as_u64().filter(|n| *n > 0).map(|n| n.to_string())
            }
            Self::Historical(PyValue::Int(number)) if number.sign() == num_bigint::Sign::Plus => {
                Some(number.to_string())
            }
            _ => None,
        }
    }
}

pub fn strip(text: &str) -> &str {
    text.trim_matches(|c| is_python_space(c as u32))
}

// The exact native reader only produces integers. Open records still compare
// JSON booleans and their matching integers as equal.
pub(crate) fn same_native(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left.iter().all(|(key, value)| {
                    right
                        .get(key)
                        .is_some_and(|other| same_native(value, other))
                })
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(a, b)| same_native(a, b))
        }
        (Value::Bool(flag), Value::Number(number)) | (Value::Number(number), Value::Bool(flag)) => {
            number.as_u64() == Some(u64::from(*flag))
        }
        _ => left == right,
    }
}

fn display_py(text: &PyStr) -> String {
    if let Some(text) = text.to_utf8() {
        return text;
    }
    String::from_utf8(text.to_backslashreplace_bytes()).expect("backslash replacement writes UTF-8")
}
