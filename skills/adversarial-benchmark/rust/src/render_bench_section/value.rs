//! The record the reader hands out: insertion-ordered, with the value model of the report writer.
use std::fmt::Write as _;
use std::ops::Index;

use agent_runtime_support::repr_text::{repr_float, repr_str};
use agent_runtime_support::serde_json::{self, Value};

/// Insertion-ordered string-keyed map.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Map(pub Vec<(String, J)>);

impl Map {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &J)> {
        self.0.iter().map(|(k, v)| (k, v))
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.iter().map(|(k, _)| k)
    }

    pub fn get(&self, key: &str) -> Option<&J> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut J> {
        self.0.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// An existing key keeps its position.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<J>) {
        let (key, value) = (key.into(), value.into());
        match self.get_mut(&key) {
            Some(slot) => *slot = value,
            None => self.0.push((key, value)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum J {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<J>),
    Dict(Map),
}

pub static NULL: J = J::Null;

impl J {
    pub fn dict() -> J {
        J::Dict(Map::new())
    }

    /// A string as itself, anything else as the report writer prints it.
    pub fn display(&self) -> String {
        match self {
            J::Str(s) => s.clone(),
            other => other.repr(),
        }
    }

    fn repr(&self) -> String {
        match self {
            J::Null => "None".into(),
            J::Bool(true) => "True".into(),
            J::Bool(false) => "False".into(),
            J::Int(i) => i.to_string(),
            J::Float(f) => repr_float(*f),
            J::Str(s) => repr_str(s),
            J::List(v) => format!("[{}]", v.iter().map(J::repr).collect::<Vec<_>>().join(", ")),
            J::Dict(m) => {
                let parts: Vec<String> = m
                    .iter()
                    .map(|(k, v)| format!("{}: {}", repr_str(k), v.repr()))
                    .collect();
                format!("{{{}}}", parts.join(", "))
            }
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, J::Null)
    }

    pub fn truthy(&self) -> bool {
        match self {
            J::Null => false,
            J::Bool(b) => *b,
            J::Int(i) => *i != 0,
            J::Float(f) => *f != 0.0,
            J::Str(s) => !s.is_empty(),
            J::List(v) => !v.is_empty(),
            J::Dict(m) => !m.0.is_empty(),
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            J::Int(i) => Some(*i as f64),
            J::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn as_list_mut(&mut self) -> Option<&mut Vec<J>> {
        match self {
            J::List(v) => Some(v),
            _ => None,
        }
    }

    /// Items of a list (empty for anything else).
    pub fn items(&self) -> &[J] {
        match self {
            J::List(v) => v,
            _ => &[],
        }
    }

    pub fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Dict(m) => m.get(key),
            _ => None,
        }
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut J> {
        match self {
            J::Dict(m) => m.get_mut(key),
            _ => None,
        }
    }

    /// Sets a key of a record; anything else is left as it is.
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<J>) {
        if let J::Dict(m) = self {
            m.insert(key, value);
        }
    }

    /// The type name a report error shows.
    pub fn type_name(&self) -> &'static str {
        match self {
            J::Null => "NoneType",
            J::Bool(_) => "bool",
            J::Int(_) => "int",
            J::Float(_) => "float",
            J::Str(_) => "str",
            J::List(_) => "list",
            J::Dict(_) => "dict",
        }
    }
}

impl Index<&str> for J {
    type Output = J;
    fn index(&self, key: &str) -> &J {
        self.get(key).unwrap_or(&NULL)
    }
}

macro_rules! from_value_type {
    ($($source:ty => $variant:ident($value:ident) $convert:expr;)+) => {$(
        impl From<$source> for J {
            fn from($value: $source) -> J {
                J::$variant($convert)
            }
        }
    )+};
}

from_value_type! {
    &str => Str(v) v.to_string();
    String => Str(v) v;
    &String => Str(v) v.clone();
    bool => Bool(v) v;
    i64 => Int(v) v;
    i32 => Int(v) i64::from(v);
    usize => Int(v) v as i64;
    f64 => Float(v) v;
    Vec<J> => List(v) v;
}

impl<T: Into<J>> From<Option<T>> for J {
    fn from(value: Option<T>) -> J {
        value.map_or(J::Null, Into::into)
    }
}

macro_rules! jd {
    ($($key:expr => $value:expr),+ $(,)?) => {{
        let mut map = $crate::render_bench_section::value::Map::default();
        $( map.insert($key, $crate::render_bench_section::value::J::from($value)); )+
        $crate::render_bench_section::value::J::Dict(map)
    }};
}

macro_rules! jl {
    ($($value:expr),+ $(,)?) => {
        $crate::render_bench_section::value::J::List(vec![$($crate::render_bench_section::value::J::from($value)),+])
    };
}

fn from_json(value: &Value) -> J {
    match value {
        Value::Null => J::Null,
        Value::Bool(b) => J::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => J::Int(i),
            None => J::Float(n.as_f64().unwrap_or(f64::INFINITY)),
        },
        Value::String(s) => J::Str(s.clone()),
        Value::Array(items) => J::List(items.iter().map(from_json).collect()),
        Value::Object(map) => {
            let mut out = Map::default();
            for (key, item) in map {
                out.insert(key.clone(), from_json(item));
            }
            J::Dict(out)
        }
    }
}

/// Reads JSON text.
///
/// # Errors
/// With the reader's message when the text is not JSON.
pub fn loads(text: &str) -> Result<J, String> {
    serde_json::from_str::<Value>(text)
        .map(|v| from_json(&v))
        .map_err(|e| e.to_string())
}

/// Compact JSON text with non-ASCII characters kept.
pub fn dumps_unicode(value: &J) -> String {
    let mut out = String::new();
    write_value(&mut out, value);
    out
}

fn write_value(out: &mut String, value: &J) {
    match value {
        J::Null => out.push_str("null"),
        J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        J::Int(i) => out.push_str(&i.to_string()),
        J::Float(f) if f.is_nan() => out.push_str("NaN"),
        J::Float(f) if f.is_infinite() => {
            out.push_str(if *f > 0.0 { "Infinity" } else { "-Infinity" })
        }
        J::Float(f) => out.push_str(&repr_float(*f)),
        J::Str(s) => write_str(out, s),
        J::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_value(out, item);
            }
            out.push(']');
        }
        J::Dict(map) => {
            out.push('{');
            for (i, (key, item)) in map.0.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_str(out, key);
                out.push_str(": ");
                write_value(out, item);
            }
            out.push('}');
        }
    }
}

fn write_str(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
