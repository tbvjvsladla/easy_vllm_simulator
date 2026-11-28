//! Owned JSON fields for records that outlive the input buffer.

use super::{Kind, Number, Text, Value as WireValue};
use crate::repr_text::exact::{float_repr, repr_code_points};
use serde_json::{Number as JsonNumber, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Null,
    Bool(bool),
    Integer(String),
    Float(f64),
    String(Text<'static>),
    Array(Vec<Self>),
    Object(Vec<(Text<'static>, Self)>),
}

impl Record {
    pub fn decode(value: WireValue<'_>) -> Self {
        match value.kind() {
            Kind::Null => Self::Null,
            Kind::Bool(flag) => Self::Bool(flag),
            Kind::Number(Number::Integer(digits)) => {
                Self::Integer(if digits == "-0" { "0" } else { digits }.to_owned())
            }
            Kind::Number(Number::Float(digits)) => {
                Self::Float(digits.parse().expect("validated float token"))
            }
            Kind::String(text) => Self::String(text.clone().into_owned()),
            Kind::Array(items) => Self::Array(items.iter().map(Self::decode).collect()),
            Kind::Object(fields) => Self::Object(
                fields
                    .iter()
                    .map(|(key, value)| (key.clone().into_owned(), Self::decode(value)))
                    .collect(),
            ),
        }
    }

    pub fn project(&self) -> Option<Value> {
        Some(match self {
            Self::Null => Value::Null,
            Self::Bool(flag) => Value::Bool(*flag),
            Self::Integer(n) => n
                .parse::<i64>()
                .map(Value::from)
                .or_else(|_| n.parse::<u64>().map(Value::from))
                .ok()?,
            Self::Float(n) => Value::Number(JsonNumber::from_f64(*n)?),
            Self::String(text) => Value::String(text.as_str()?.to_owned()),
            Self::Array(items) => {
                Value::Array(items.iter().map(Self::project).collect::<Option<_>>()?)
            }
            Self::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(key, value)| Some((key.as_str()?.to_owned(), value.project()?)))
                    .collect::<Option<_>>()?,
            ),
        })
    }

    pub fn get(&self, name: &str) -> Option<&Self> {
        self.members()
            .iter()
            .find(|(key, _)| key.as_str() == Some(name))
            .map(|(_, value)| value)
    }

    pub fn members(&self) -> &[(Text<'static>, Self)] {
        match self {
            Self::Object(fields) => fields,
            _ => &[],
        }
    }

    pub fn items(&self) -> Option<&[Self]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&Text<'static>> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Null => "NoneType",
            Self::Bool(_) => "bool",
            Self::Integer(_) => "int",
            Self::Float(_) => "float",
            Self::String(_) => "str",
            Self::Array(_) => "list",
            Self::Object(_) => "dict",
        }
    }

    pub fn repr(&self) -> String {
        match self {
            Self::Null => "None".into(),
            Self::Bool(flag) => if *flag { "True" } else { "False" }.into(),
            Self::Integer(n) => n.clone(),
            Self::Float(n) => float_repr(*n),
            Self::String(text) => repr_code_points(text.code_points(), 0),
            Self::Array(items) => format!(
                "[{}]",
                items.iter().map(Self::repr).collect::<Vec<_>>().join(", ")
            ),
            Self::Object(fields) => format!(
                "{{{}}}",
                fields
                    .iter()
                    .map(|(key, value)| {
                        format!(
                            "{}: {}",
                            repr_code_points(key.code_points(), 0),
                            value.repr()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

impl From<Value> for Record {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(flag) => Self::Bool(flag),
            Value::Number(n) if n.is_f64() => Self::Float(n.as_f64().unwrap()),
            Value::Number(n) => Self::Integer(n.to_string()),
            Value::String(text) => Self::String(text.into()),
            Value::Array(items) => Self::Array(items.into_iter().map(Self::from).collect()),
            Value::Object(fields) => Self::Object(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.into(), Self::from(value)))
                    .collect(),
            ),
        }
    }
}
