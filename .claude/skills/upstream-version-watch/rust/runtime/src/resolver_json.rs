//! Ordered JSON reports from the Torch, NGC and wheel resolvers.

use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::text::Failure;
use recipe_runtime::operation_record::{string, Layout};
use crate::protocol_record::{render, text};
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

    fn wire(self) -> Record {
        match self {
            Self::Null => Record::Null,
            Self::Utf8(value) => string(value),
            Self::Text(value) => Record::String(text(&value)),
            Self::Array(items) => Record::Array(items.into_iter().map(Self::wire).collect()),
            Self::Object(fields) => Record::Object(
                fields.into_iter().map(|(name, value)| (name.to_owned().into(), value.wire())).collect(),
            ),
        }
    }

    pub(crate) fn pretty(self) -> Result<PyStr, Failure> {
        if let Some(value) = self.native() {
            return Ok(PyStr::new(&json::pretty(&value)));
        }
        // Keep lone surrogates for the console's existing stream encoding.
        render(&self.wire(), false, Layout::Pretty(2))
    }
}
