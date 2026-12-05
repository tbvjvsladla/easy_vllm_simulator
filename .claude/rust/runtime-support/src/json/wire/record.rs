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

/// Failure to project an open record into ordinary JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectionError {
    pub path: String,
    kind: ProjectionErrorKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ProjectionErrorKind {
    IntegerOutOfRange(usize),
    NonFinite,
    Surrogate,
}

impl std::fmt::Display for ProjectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let at = &self.path;
        match self.kind {
            ProjectionErrorKind::IntegerOutOfRange(digits) => {
                write!(
                    f,
                    "{at}: an integer of {digits} digits does not fit i64 or u64"
                )
            }
            ProjectionErrorKind::NonFinite => {
                write!(f, "{at}: a NaN or infinite float is not JSON")
            }
            ProjectionErrorKind::Surrogate => {
                write!(f, "{at}: a string with a lone surrogate is not UTF-8")
            }
        }
    }
}

impl std::error::Error for ProjectionError {}

/// A rendering limit at the JSON output boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    IntegerTooLong,
    TooDeep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// ASCII escapes and the default separators.
    Ascii,
    /// Code-point text with two-space indentation and recursively sorted keys.
    PrettySorted,
}

impl Record {
    /// Set a field of an object, preserving the position of an existing key.
    pub fn set(&mut self, name: &str, value: Self) {
        let Self::Object(fields) = self else {
            panic!("setting a JSON field requires an object");
        };
        match fields
            .iter_mut()
            .find(|(key, _)| key.as_str() == Some(name))
        {
            Some((_, current)) => *current = value,
            None => fields.push((name.to_owned().into(), value)),
        }
    }

    pub fn is_truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(flag) => *flag,
            Self::Integer(number) => number != "0" && number != "-0",
            Self::Float(number) => *number != 0.0,
            Self::String(text) => text.code_points().next().is_some(),
            Self::Array(items) => !items.is_empty(),
            Self::Object(fields) => !fields.is_empty(),
        }
    }

    /// Project to ordinary JSON, identifying the first field that loses information.
    pub fn project_checked(&self) -> Result<Value, ProjectionError> {
        self.project_at(&mut String::from("$"))
    }

    fn project_at(&self, path: &mut String) -> Result<Value, ProjectionError> {
        use std::fmt::Write;

        let fail = |kind| ProjectionError {
            path: path.clone(),
            kind,
        };
        match self {
            Self::Null => Ok(Value::Null),
            Self::Bool(flag) => Ok(Value::Bool(*flag)),
            Self::Integer(number) => number
                .parse::<i64>()
                .map(Value::from)
                .or_else(|_| number.parse::<u64>().map(Value::from))
                .map_err(|_| {
                    fail(ProjectionErrorKind::IntegerOutOfRange(
                        number.trim_start_matches('-').len(),
                    ))
                }),
            Self::Float(number) => JsonNumber::from_f64(*number)
                .map(Value::Number)
                .ok_or_else(|| fail(ProjectionErrorKind::NonFinite)),
            Self::String(text) => text
                .as_str()
                .map(|text| Value::String(text.to_owned()))
                .ok_or_else(|| fail(ProjectionErrorKind::Surrogate)),
            Self::Array(items) => {
                let mut values = Vec::with_capacity(items.len());
                for (index, item) in items.iter().enumerate() {
                    let end = path.len();
                    write!(path, "[{index}]").expect("write into String");
                    values.push(item.project_at(path)?);
                    path.truncate(end);
                }
                Ok(Value::Array(values))
            }
            Self::Object(fields) => {
                let mut values = serde_json::Map::with_capacity(fields.len());
                for (key, item) in fields {
                    let Some(key) = key.as_str() else {
                        return Err(ProjectionError {
                            path: path.clone(),
                            kind: ProjectionErrorKind::Surrogate,
                        });
                    };
                    let end = path.len();
                    path.push('.');
                    path.push_str(key);
                    values.insert(key.to_owned(), item.project_at(path)?);
                    path.truncate(end);
                }
                Ok(Value::Object(values))
            }
        }
    }

    /// Encode an ordered wire record. ASCII output always has a UTF-8 representation.
    /// Pretty output preserves any lone surrogates for the caller's stream encoder.
    pub fn encode_text(&self, format: Format) -> Result<Text<'static>, EncodeError> {
        let mut out = Text::from(String::new());
        format.write(self, &mut out, 0)?;
        Ok(out)
    }
}

impl Text<'_> {
    /// Append a JSON string literal. In UTF-8 mode, lone surrogates are kept
    /// for the stream encoder to handle.
    pub fn push_json_string(&mut self, text: &Text<'_>, ascii: bool) {
        append_json_string(text.code_points(), ascii, |piece| match piece {
            JsonStringPiece::Text(text) => self.push_str(text),
            JsonStringPiece::Point(point) => self.push(point),
        });
    }
}

/// Append a JSON string literal from UTF-8 without a wire-text buffer.
pub fn push_json_str(out: &mut String, text: &str, ascii: bool) {
    append_json_string(text.chars().map(u32::from), ascii, |piece| match piece {
        JsonStringPiece::Text(text) => out.push_str(text),
        JsonStringPiece::Point(point) => {
            out.push(char::from_u32(point).expect("UTF-8 input contains only scalars"));
        }
    });
}

enum JsonStringPiece<'a> {
    Text(&'a str),
    Point(u32),
}

fn append_json_string(
    points: impl Iterator<Item = u32>,
    ascii: bool,
    mut push: impl FnMut(JsonStringPiece<'_>),
) {
    use JsonStringPiece::{Point, Text};

    push(Text("\""));
    for point in points {
        match point {
            0x22 => push(Text("\\\"")),
            0x5c => push(Text("\\\\")),
            0x08 => push(Text("\\b")),
            0x0c => push(Text("\\f")),
            0x0a => push(Text("\\n")),
            0x0d => push(Text("\\r")),
            0x09 => push(Text("\\t")),
            point if point < 0x20 || (ascii && (0x7f..=0xffff).contains(&point)) => {
                push(Text(&format!("\\u{point:04x}")));
            }
            point if ascii && point >= 0x10000 => {
                let offset = point - 0x10000;
                let high = 0xd800 + (offset >> 10);
                let low = 0xdc00 + (offset & 0x3ff);
                push(Text(&format!("\\u{high:04x}\\u{low:04x}")));
            }
            point => push(Point(point)),
        }
    }
    push(Text("\""));
}

impl Format {
    fn separator(self, out: &mut Text<'_>, index: usize, depth: usize) {
        match self {
            Self::Ascii if index != 0 => out.push_str(", "),
            Self::Ascii => (),
            Self::PrettySorted => {
                if index != 0 {
                    out.push_str(",");
                }
                self.indent(out, depth);
            }
        }
    }

    fn indent(self, out: &mut Text<'_>, depth: usize) {
        if self == Self::PrettySorted {
            out.push_str("\n");
            out.push_str(&"  ".repeat(depth));
        }
    }

    fn write(self, value: &Record, out: &mut Text<'_>, depth: usize) -> Result<(), EncodeError> {
        if self == Self::PrettySorted
            && depth >= 995
            && matches!(
                value,
                Record::Float(_) | Record::Array(_) | Record::Object(_)
            )
        {
            return Err(EncodeError::TooDeep);
        }
        match value {
            Record::Null => out.push_str("null"),
            Record::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
            Record::Integer(number) => {
                if number.trim_start_matches('-').len() > crate::decimal::MAX_INT_DIGITS {
                    return Err(EncodeError::IntegerTooLong);
                }
                out.push_str(number);
            }
            Record::Float(number) if number.is_nan() => out.push_str("NaN"),
            Record::Float(number) if *number == f64::INFINITY => out.push_str("Infinity"),
            Record::Float(number) if *number == f64::NEG_INFINITY => out.push_str("-Infinity"),
            Record::Float(number) => out.push_str(&float_repr(*number)),
            Record::String(text) => out.push_json_string(text, self == Self::Ascii),
            Record::Array(items) => {
                out.push_str("[");
                for (index, item) in items.iter().enumerate() {
                    self.separator(out, index, depth + 1);
                    self.write(item, out, depth + 1)?;
                }
                if !items.is_empty() {
                    self.indent(out, depth);
                }
                out.push_str("]");
            }
            Record::Object(fields) => {
                let mut ordered: Vec<_> = fields.iter().collect();
                if self == Self::PrettySorted {
                    ordered.sort_by(|(a, _), (b, _)| a.code_points().cmp(b.code_points()));
                }
                out.push_str("{");
                for (index, (key, item)) in ordered.into_iter().enumerate() {
                    self.separator(out, index, depth + 1);
                    out.push_json_string(key, self == Self::Ascii);
                    out.push_str(": ");
                    self.write(item, out, depth + 1)?;
                }
                if !fields.is_empty() {
                    self.indent(out, depth);
                }
                out.push_str("}");
            }
        }
        Ok(())
    }
}
