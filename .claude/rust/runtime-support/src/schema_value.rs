//! The Draft-07 subset validator of [`crate::schema`], over borrowed `serde_json::Value`s.
//!
//! Both entry points share keyword and diagnostic order. The native representation keeps its
//! own numeric and equality rules and uses the exact Python diagnostic renderer.

use crate::repr_text::exact::{float_repr, repr_str};
use crate::schema::{validate, Kind, SchemaValue};
pub use crate::schema::{SchemaError, Violation};
use serde_json::{Map, Value};
use std::borrow::Cow;

type Out = Result<Vec<Violation>, SchemaError>;

/// `validate_against_schema(instance, schema)`.
pub fn validate_against_schema(instance: &Value, schema: &Value) -> Out {
    validate(instance, schema, schema, "")
}

/// The four-argument form: a sub-schema checked against its document's `root` (for local `$ref`), violations labelled from `path`.
pub fn validate_against_schema_at(
    instance: &Value,
    schema: &Value,
    root: &Value,
    path: &str,
) -> Out {
    validate(instance, schema, root, path)
}

impl SchemaValue for Value {
    fn kind(&self) -> Kind {
        match self {
            Value::Null => Kind::Null,
            Value::Bool(_) => Kind::Boolean,
            Value::Number(n) if n.is_f64() => Kind::Float,
            Value::Number(_) => Kind::Integer,
            Value::String(_) => Kind::String,
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }

    fn type_name(&self) -> &'static str {
        match self {
            Value::Null => "NoneType",
            Value::Bool(_) => "bool",
            Value::Number(n) if n.is_f64() => "float",
            Value::Number(_) => "int",
            Value::String(_) => "str",
            Value::Array(_) => "list",
            Value::Object(_) => "dict",
        }
    }

    fn boolean(&self) -> Option<bool> {
        self.as_bool()
    }

    fn array(&self) -> Option<&[Self]> {
        self.as_array().map(Vec::as_slice)
    }

    fn member(&self, key: &str) -> Option<&Self> {
        self.as_object()?.get(key)
    }

    fn members(&self) -> impl Iterator<Item = (Cow<'_, str>, &Self)> {
        self.as_object()
            .into_iter()
            .flat_map(Map::iter)
            .map(|(key, value)| (Cow::Borrowed(key.as_str()), value))
    }

    fn text(&self) -> Option<Cow<'_, str>> {
        self.as_str().map(Cow::Borrowed)
    }

    fn string_length(&self) -> Option<usize> {
        self.as_str().map(|s| s.chars().count())
    }

    fn number(&self) -> Option<f64> {
        self.as_f64()
    }

    /// Python `repr(value)` of a JSON value, using the native number accessors.
    fn repr(&self) -> String {
        match self {
            Value::Null => "None".to_string(),
            Value::Bool(true) => "True".to_string(),
            Value::Bool(false) => "False".to_string(),
            Value::Number(number) => match (number.as_i64(), number.as_u64()) {
                (Some(n), _) => n.to_string(),
                (None, Some(n)) => n.to_string(),
                _ => float_repr(number.as_f64().unwrap_or(f64::NAN)),
            },
            Value::String(s) => repr_str(s),
            Value::Array(items) => {
                format!(
                    "[{}]",
                    items.iter().map(Self::repr).collect::<Vec<_>>().join(", ")
                )
            }
            Value::Object(map) => format!(
                "{{{}}}",
                map.iter()
                    .map(|(k, v)| format!("{}: {}", repr_str(k), v.repr()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    fn equivalent(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Bool(flag), Value::Number(n)) | (Value::Number(n), Value::Bool(flag)) => {
                n.as_f64() == Some(f64::from(*flag))
            }
            (Value::Number(a), Value::Number(b)) => {
                if !a.is_f64() && !b.is_f64() {
                    (a.as_i64(), a.as_u64()) == (b.as_i64(), b.as_u64())
                } else {
                    a.as_f64() == b.as_f64()
                }
            }
            (Value::Array(a), Value::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.equivalent(q))
            }
            (Value::Object(a), Value::Object(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .all(|(k, v)| b.get(k).is_some_and(|w| v.equivalent(w)))
            }
            _ => self == other,
        }
    }
}
