//! Ordered JSON reports from the Torch, NGC and wheel resolvers.

use agent_runtime_support::{json, serde_json};

pub(crate) enum Report {
    Null,
    Utf8(&'static str),
    Text(String),
    Array(Vec<Self>),
    Object(Vec<(&'static str, Self)>),
}

impl Report {
    pub(crate) fn optional(text: Option<String>) -> Self {
        text.map_or(Self::Null, Self::Text)
    }

    fn native(self) -> serde_json::Value {
        use serde_json::Value;

        match self {
            Self::Null => Value::Null,
            Self::Utf8(text) => Value::String(text.to_owned()),
            Self::Text(text) => Value::String(text),
            Self::Array(items) => Value::Array(items.into_iter().map(Self::native).collect()),
            Self::Object(fields) => Value::Object(
                fields
                    .into_iter()
                    .map(|(name, value)| (name.to_owned(), value.native()))
                    .collect(),
            ),
        }
    }

    pub(crate) fn pretty(self) -> String {
        json::pretty(&self.native())
    }
}
