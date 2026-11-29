//! Lossless inputs and constructor arguments for the scanner's saved replay.
//! Shared values identify the caller's allocation when a report returns it.

use crate::scan_node::{raise, Res};
use agent_runtime_support::decimal::BigInt;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::exact::float_repr;
use agent_runtime_support::text::CodePointString;
use std::fmt::Write as _;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum FixtureValue {
    Null,
    Bool(bool),
    Integer(BigInt),
    Float(f64),
    Text(CodePointString),
    Bytes(Vec<u8>),
    List(Vec<Self>),
    Tuple(Vec<Self>),
    Object(FixtureFields),
    Shared(Arc<Self>),
}

impl PartialEq for FixtureValue {
    fn eq(&self, other: &Self) -> bool {
        match (self.resolved(), other.resolved()) {
            (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Integer(a), Self::Integer(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => a == b,
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::Bytes(a), Self::Bytes(b)) => a == b,
            (Self::List(a), Self::List(b)) | (Self::Tuple(a), Self::Tuple(b)) => a == b,
            (Self::Object(a), Self::Object(b)) => a == b,
            _ => false,
        }
    }
}

/// Text-keyed fields in insertion order. Reassigning a key preserves its position.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FixtureFields(Vec<(CodePointString, FixtureValue)>);

impl FixtureFields {
    pub fn set(&mut self, name: &str, value: FixtureValue) {
        self.insert(CodePointString::new(name), value);
    }

    pub fn insert(&mut self, key: CodePointString, value: FixtureValue) {
        if let Some((_, stored)) = self.0.iter_mut().find(|(name, _)| name == &key) {
            *stored = value;
        } else {
            self.0.push((key, value));
        }
    }

    pub fn get(&self, name: &str) -> Option<&FixtureValue> {
        self.0
            .iter()
            .find(|(key, _)| key.equals(name))
            .map(|(_, value)| value)
    }

    pub(crate) fn contains_key(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &(CodePointString, FixtureValue)> {
        self.0.iter()
    }
}

impl FixtureValue {
    pub fn integer(value: impl Into<BigInt>) -> Self {
        Self::Integer(value.into())
    }

    pub fn text(value: &str) -> Self {
        Self::Text(CodePointString::new(value))
    }

    pub fn resolved(&self) -> &Self {
        match self {
            Self::Shared(value) => value.resolved(),
            value => value,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self.resolved() {
            Self::Null => "NoneType",
            Self::Bool(_) => "bool",
            Self::Integer(_) => "int",
            Self::Float(_) => "float",
            Self::Text(_) => "str",
            Self::Bytes(_) => "bytes",
            Self::List(_) => "list",
            Self::Tuple(_) => "tuple",
            Self::Object(_) => "dict",
            Self::Shared(_) => unreachable!("resolved value"),
        }
    }

    pub fn is_truthy(&self) -> bool {
        match self.resolved() {
            Self::Null => false,
            Self::Bool(flag) => *flag,
            Self::Integer(number) => number.bits() != 0,
            Self::Float(number) => *number != 0.0,
            Self::Text(text) => !text.is_empty(),
            Self::Bytes(bytes) => !bytes.is_empty(),
            Self::List(items) | Self::Tuple(items) => !items.is_empty(),
            Self::Object(fields) => !fields.0.is_empty(),
            Self::Shared(_) => unreachable!("resolved value"),
        }
    }

    pub fn display_text(&self) -> CodePointString {
        match self.resolved() {
            Self::Text(text) => text.clone(),
            other => CodePointString::new(&other.repr()),
        }
    }

    pub fn repr(&self) -> String {
        match self.resolved() {
            Self::Null => "None".into(),
            Self::Bool(true) => "True".into(),
            Self::Bool(false) => "False".into(),
            Self::Integer(number) => number.to_string(),
            Self::Float(number) => float_repr(*number),
            Self::Text(text) => text.repr(),
            Self::Bytes(bytes) => bytes_repr(bytes),
            Self::List(items) => format!("[{}]", repr_items(items)),
            Self::Tuple(items) if items.len() == 1 => format!("({},)", items[0].repr()),
            Self::Tuple(items) => format!("({})", repr_items(items)),
            Self::Object(fields) => {
                let items: Vec<_> = fields
                    .iter()
                    .map(|(key, value)| format!("{}: {}", key.repr(), value.repr()))
                    .collect();
                format!("{{{}}}", items.join(", "))
            }
            Self::Shared(_) => unreachable!("resolved value"),
        }
    }

    /// Elements encountered by the scanner when inspecting a supplied collection.
    pub(crate) fn elements(&self) -> Res<Vec<Self>> {
        match self.resolved() {
            Self::List(items) | Self::Tuple(items) => Ok(items.clone()),
            Self::Object(fields) => Ok(fields
                .iter()
                .map(|(key, _)| Self::Text(key.clone()))
                .collect()),
            Self::Text(text) => Ok(text
                .code_points()
                .iter()
                .map(|&point| Self::Text(CodePointString::from_code_points(vec![point])))
                .collect()),
            Self::Bytes(bytes) => Ok(bytes.iter().copied().map(Self::integer).collect()),
            other => Err(raise(
                "TypeError",
                &format!("'{}' object is not iterable", other.type_name()),
            )),
        }
    }

    pub(crate) fn from_record(value: Record) -> Self {
        match value {
            Record::Null => Self::Null,
            Record::Bool(flag) => Self::Bool(flag),
            Record::Integer(number) => Self::Integer(number.parse().expect("canonical integer")),
            Record::Float(number) => Self::Float(number),
            Record::String(text) => Self::Text(CodePointString::from_code_points(
                text.code_points().collect(),
            )),
            Record::Array(items) => Self::List(items.into_iter().map(Self::from_record).collect()),
            Record::Object(fields) => Self::Object(FixtureFields(
                fields
                    .into_iter()
                    .map(|(key, value)| {
                        let key = CodePointString::from_code_points(key.code_points().collect());
                        (key, Self::from_record(value))
                    })
                    .collect(),
            )),
        }
    }
}

fn repr_items(items: &[FixtureValue]) -> String {
    items
        .iter()
        .map(FixtureValue::repr)
        .collect::<Vec<_>>()
        .join(", ")
}

fn bytes_repr(bytes: &[u8]) -> String {
    let quote = if bytes.contains(&b'\'') && !bytes.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut out = format!("b{quote}");
    for &byte in bytes {
        match byte {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b if char::from(b) == quote => {
                out.push('\\');
                out.push(quote);
            }
            0x20..=0x7e => out.push(char::from(byte)),
            _ => write!(out, "\\x{byte:02x}").expect("write to String"),
        }
    }
    out.push(quote);
    out
}
