//! Ordered JSON reports from the Torch, NGC and wheel resolvers.

use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{DumpError, PyDict, PyValue};
use agent_runtime_support::{json, serde_json};

pub(crate) enum Report {
    Null,
    Utf8(&'static str),
    Text(PyStr),
    Array(Vec<Self>),
    Object(Vec<(&'static str, Self)>),
}

impl Report {
    pub(crate) fn optional(text: Option<PyStr>) -> Self {
        text.map_or(Self::Null, Self::Text)
    }

    fn native(&self) -> Option<serde_json::Value> {
        use serde_json::Value;

        match self {
            Self::Null => Some(Value::Null),
            Self::Utf8(text) => Some(Value::String((*text).to_owned())),
            Self::Text(text) => text.to_utf8().map(Value::String),
            Self::Array(items) => items
                .iter()
                .map(Self::native)
                .collect::<Option<Vec<_>>>()
                .map(Value::Array),
            Self::Object(fields) => fields
                .iter()
                .map(|(name, value)| Some(((*name).to_owned(), value.native()?)))
                .collect::<Option<serde_json::Map<_, _>>>()
                .map(Value::Object),
        }
    }

    pub(crate) fn historical(self) -> PyValue {
        match self {
            Self::Null => PyValue::None,
            Self::Utf8(text) => PyValue::str(text),
            Self::Text(text) => PyValue::Str(text),
            Self::Array(items) => PyValue::List(items.into_iter().map(Self::historical).collect()),
            Self::Object(fields) => {
                let mut row = PyDict::with_capacity(fields.len());
                for (key, value) in fields {
                    row.set(key, value.historical());
                }
                PyValue::Dict(row)
            }
        }
    }

    pub(crate) fn pretty(self) -> Result<PyStr, DumpError> {
        if let Some(value) = self.native() {
            return Ok(PyStr::new(&json::pretty(&value)));
        }
        // Keep lone surrogates for the console's existing stream encoding.
        self.historical().dumps_pretty()
    }
}
