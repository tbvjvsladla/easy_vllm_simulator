//! Owned blackbox rows and borrowed views over ordinary and exceptional JSON.

use super::{fr, native_json, parse_integer, read_json_text, repr, trunc_float, Raised};
use agent_runtime_support::json::wire::{self, Kind, Number, Text};
use agent_runtime_support::repr_text::exact::repr_code_points;
use agent_runtime_support::serde_json::{Map, Number as JsonNumber, Value};
use std::borrow::Cow;
use std::fmt;

#[derive(Clone, Debug)]
pub(crate) enum OpenJson {
    Native(Value),
    Historical(Exact),
}

/// Values from the bounded wire reader, including tokens serde cannot hold.
#[derive(Clone, Debug)]
pub(crate) enum Exact {
    Null,
    Bool(bool),
    Integer(String),
    Float(f64),
    String(Text<'static>),
    Array(Vec<Exact>),
    Object(Vec<(Text<'static>, Exact)>),
}

impl Exact {
    pub(crate) fn decode(value: wire::Value<'_>) -> Self {
        match value.kind() {
            Kind::Null => Self::Null,
            Kind::Bool(flag) => Self::Bool(flag),
            Kind::Number(Number::Integer(digits)) => {
                Self::Integer(normalize_integer(digits).into())
            }
            Kind::Number(Number::Float(text)) => {
                Self::Float(text.parse().expect("validated float"))
            }
            Kind::String(text) => Self::String(text.clone().into_owned()),
            Kind::Array(items) => Self::Array(items.iter().map(Self::decode).collect()),
            Kind::Object(fields) => Self::Object(
                fields
                    .iter()
                    .map(|(key, item)| (key.clone().into_owned(), Self::decode(item)))
                    .collect(),
            ),
        }
    }

    pub(crate) fn from_native(value: Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(v) => Self::Bool(v),
            Value::String(v) => Self::String(v.into()),
            Value::Number(n) if n.is_f64() => Self::Float(n.as_f64().unwrap()),
            Value::Number(n) => Self::Integer(n.to_string()),
            Value::Array(v) => Self::Array(v.into_iter().map(Self::from_native).collect()),
            Value::Object(v) => Self::Object(
                v.into_iter()
                    .map(|(k, v)| (k.into(), Self::from_native(v)))
                    .collect(),
            ),
        }
    }

    pub(crate) fn set(fields: &mut Vec<(Text<'static>, Exact)>, key: Text<'static>, value: Exact) {
        if let Some((_, old)) = fields.iter_mut().find(|(name, _)| *name == key) {
            *old = value;
        } else {
            fields.push((key, value));
        }
    }

    pub(crate) fn as_ref(&self) -> JsonRef<'_> {
        JsonRef::Historical(self)
    }
}

pub(crate) fn normalize_integer(text: &str) -> &str {
    if text == "-0" {
        "0"
    } else {
        text
    }
}

#[derive(Clone, Copy)]
pub(crate) enum TextRef<'a> {
    Native(&'a str),
    Exact(&'a Text<'a>),
}

impl<'a> TextRef<'a> {
    pub(crate) fn as_str(self) -> Option<&'a str> {
        match self {
            Self::Native(text) => Some(text),
            Self::Exact(text) => text.as_str(),
        }
    }

    pub(crate) fn code_points(self) -> impl Iterator<Item = u32> + Clone + 'a {
        let (native, exact) = match self {
            Self::Native(text) => (text, None),
            Self::Exact(text) => ("", Some(text)),
        };
        native
            .chars()
            .map(u32::from)
            .chain(exact.into_iter().flat_map(Text::code_points))
    }

    pub(crate) fn lossy(self) -> Cow<'a, str> {
        if let Some(text) = self.as_str() {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(
                self.code_points()
                    .map(|p| char::from_u32(p).unwrap_or('\u{fffd}'))
                    .collect(),
            )
        }
    }

    pub(crate) fn repr(self) -> String {
        match self {
            Self::Native(text) => repr(text),
            Self::Exact(text) => repr_code_points(text.code_points(), 0),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum JsonRef<'a> {
    Native(&'a Value),
    Historical(&'a Exact),
}

impl PartialEq for OpenJson {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Native(a), Self::Native(b)) => a == b,
            _ => self.as_ref().strict_eq(other.as_ref()),
        }
    }
}

impl OpenJson {
    pub(crate) fn parse(text: &str) -> Result<Self, wire::Error> {
        if let Some(value) = native_json(text) {
            return Ok(Self::Native(value));
        }
        let parsed = wire::from_str(text)?;
        Ok(Self::from_exact(Exact::decode(parsed.root())))
    }

    pub(crate) fn read(path: &str) -> Result<Self, Raised> {
        Self::parse(&read_json_text(path)?)
            .map_err(|e| Raised::new("json.decoder.JSONDecodeError", &e.to_string()))
    }

    pub(crate) fn from_exact(value: Exact) -> Self {
        match value.as_ref().project() {
            Ok(native) => Self::Native(native),
            Err(_) => Self::Historical(value),
        }
    }

    pub(crate) fn as_ref(&self) -> JsonRef<'_> {
        match self {
            Self::Native(value) => JsonRef::Native(value),
            Self::Historical(value) => JsonRef::Historical(value),
        }
    }

    pub(crate) fn into_exact(self) -> Exact {
        match self {
            Self::Native(value) => Exact::from_native(value),
            Self::Historical(value) => value,
        }
    }

    pub(crate) fn object(fields: impl IntoIterator<Item = (impl Into<String>, Self)>) -> Self {
        let mut record = Self::Native(Value::Object(Map::new()));
        for (key, value) in fields {
            record.set(&key.into(), value);
        }
        record
    }

    pub(crate) fn array(items: impl IntoIterator<Item = Self>) -> Self {
        let mut native = Vec::new();
        let mut items = items.into_iter();
        for item in items.by_ref() {
            match item {
                Self::Native(value) => native.push(value),
                Self::Historical(value) => {
                    return Self::Historical(Exact::Array(
                        native
                            .into_iter()
                            .map(Exact::from_native)
                            .chain([value])
                            .chain(items.map(Self::into_exact))
                            .collect(),
                    ))
                }
            }
        }
        Self::Native(Value::Array(native))
    }

    pub(crate) fn float(value: f64) -> Self {
        JsonNumber::from_f64(value).map_or(Self::Historical(Exact::Float(value)), |n| {
            Self::Native(Value::Number(n))
        })
    }

    pub(crate) fn integer(digits: String) -> Self {
        native_integer(&digits).map_or(Self::Historical(Exact::Integer(digits)), Self::Native)
    }

    pub(crate) fn set(&mut self, key: &str, value: Self) {
        match (self, value) {
            (Self::Native(Value::Object(fields)), Self::Native(value)) => {
                fields.insert(key.into(), value);
            }
            (Self::Historical(Exact::Object(fields)), value) => {
                Exact::set(fields, key.to_owned().into(), value.into_exact());
            }
            (record @ Self::Native(Value::Object(_)), Self::Historical(value)) => {
                let mut exact = std::mem::replace(record, Self::Native(Value::Null)).into_exact();
                let Exact::Object(fields) = &mut exact else {
                    unreachable!()
                };
                Exact::set(fields, key.to_owned().into(), value);
                *record = Self::Historical(exact);
            }
            _ => unreachable!("set requires a JSON object"),
        }
    }

    pub(crate) fn pretty(&self) -> String {
        crate::agent_control::pyhelp::record_pretty(self.as_ref(), false)
    }

    pub(crate) fn sorted_pretty(&self) -> String {
        crate::agent_control::pyhelp::record_pretty(self.as_ref(), true)
    }

    pub(crate) fn sorted_spaced(&self) -> String {
        crate::agent_control::pyhelp::record_spaced(self.as_ref(), true)
    }
}

fn native_integer(digits: &str) -> Option<Value> {
    digits
        .parse::<i64>()
        .ok()
        .map(Value::from)
        .or_else(|| digits.parse::<u64>().ok().map(Value::from))
}

#[derive(Clone, Copy)]
pub(crate) enum ScalarNumber<'a> {
    Integer(i128),
    Wide(&'a str),
    Float(f64),
}

impl ScalarNumber<'_> {
    pub(crate) fn numeric_eq(self, other: Self) -> bool {
        match (self, other) {
            (Self::Float(a), Self::Float(b)) => a == b,
            (Self::Float(float), integer) | (integer, Self::Float(float)) => {
                float.fract() == 0.0
                    && match integer {
                        Self::Integer(value) => float as i128 == value,
                        Self::Wide(digits) => normalize_integer(&format!("{float:.0}")) == digits,
                        Self::Float(_) => unreachable!(),
                    }
            }
            _ => self.strict_eq(other),
        }
    }

    fn strict_eq(self, other: Self) -> bool {
        match (self, other) {
            (Self::Integer(a), Self::Integer(b)) => a == b,
            (Self::Wide(a), Self::Wide(b)) => a == b,
            (Self::Wide(digits), Self::Integer(value))
            | (Self::Integer(value), Self::Wide(digits)) => digits.parse::<i128>() == Ok(value),
            (Self::Float(a), Self::Float(b)) => a == b,
            _ => false,
        }
    }

    pub(crate) fn repr(self) -> String {
        match self {
            Self::Integer(n) => n.to_string(),
            Self::Wide(n) => n.to_owned(),
            Self::Float(n) => fr(n),
        }
    }
}

impl<'a> JsonRef<'a> {
    pub(crate) fn get(self, key: &str) -> Option<Self> {
        match self {
            Self::Native(value) => value.get(key).map(Self::Native),
            Self::Historical(Exact::Object(fields)) => fields
                .iter()
                .find(|(name, _)| name.as_str() == Some(key))
                .map(|(_, value)| Self::Historical(value)),
            _ => None,
        }
    }

    pub(crate) fn string(self) -> Option<TextRef<'a>> {
        match self {
            Self::Native(Value::String(value)) => Some(TextRef::Native(value)),
            Self::Historical(Exact::String(value)) => Some(TextRef::Exact(value)),
            _ => None,
        }
    }

    pub(crate) fn text(self) -> Option<Cow<'a, str>> {
        self.string().map(TextRef::lossy)
    }

    pub(crate) fn boolean(self) -> Option<bool> {
        match self {
            Self::Native(Value::Bool(v)) | Self::Historical(Exact::Bool(v)) => Some(*v),
            _ => None,
        }
    }

    pub(crate) fn number(self) -> Option<ScalarNumber<'a>> {
        match self {
            Self::Native(Value::Number(n)) => Some(if let Some(v) = n.as_i64() {
                ScalarNumber::Integer(v.into())
            } else if let Some(v) = n.as_u64() {
                ScalarNumber::Integer(v.into())
            } else {
                ScalarNumber::Float(n.as_f64().unwrap())
            }),
            Self::Historical(Exact::Integer(n)) => Some(ScalarNumber::Wide(n)),
            Self::Historical(Exact::Float(n)) => Some(ScalarNumber::Float(*n)),
            _ => None,
        }
    }

    pub(crate) fn truthy(self) -> bool {
        match self {
            Self::Native(value) => crate::agent_control::pyhelp::truthy(value),
            Self::Historical(value) => match value {
                Exact::Null => false,
                Exact::Bool(flag) => *flag,
                Exact::Integer(n) => n != "0",
                Exact::Float(n) => *n != 0.0,
                Exact::String(t) => t.code_points().next().is_some(),
                Exact::Array(a) => !a.is_empty(),
                Exact::Object(o) => !o.is_empty(),
            },
        }
    }

    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::Native(value) => crate::agent_control::pyhelp::type_name(value),
            Self::Historical(value) => match value {
                Exact::Null => "NoneType",
                Exact::Bool(_) => "bool",
                Exact::Integer(_) => "int",
                Exact::Float(_) => "float",
                Exact::String(_) => "str",
                Exact::Array(_) => "list",
                Exact::Object(_) => "dict",
            },
        }
    }

    pub(crate) fn repr(self) -> String {
        if let Self::Native(value) = self {
            return crate::agent_control::pyhelp::repr(value);
        }
        match self {
            Self::Historical(Exact::Object(_)) => {
                let entries: Vec<_> = self
                    .entries()
                    .map(|(k, v)| format!("{}: {}", k.repr(), v.repr()))
                    .collect();
                format!("{{{}}}", entries.join(", "))
            }
            Self::Historical(Exact::Array(_)) => {
                let items: Vec<_> = self.elements().map(Self::repr).collect();
                format!("[{}]", items.join(", "))
            }
            Self::Historical(Exact::Null) => "None".into(),
            Self::Historical(Exact::Bool(v)) => if *v { "True" } else { "False" }.into(),
            Self::Historical(Exact::String(_)) => self.string().unwrap().repr(),
            _ => self.number().unwrap().repr(),
        }
    }

    pub(crate) fn display(self) -> String {
        self.text().map_or_else(|| self.repr(), Cow::into_owned)
    }

    pub(crate) fn is_object(self) -> bool {
        matches!(
            self,
            Self::Native(Value::Object(_)) | Self::Historical(Exact::Object(_))
        )
    }

    pub(crate) fn is_array(self) -> bool {
        matches!(
            self,
            Self::Native(Value::Array(_)) | Self::Historical(Exact::Array(_))
        )
    }

    pub(crate) fn is_null(self) -> bool {
        matches!(
            self,
            Self::Native(Value::Null) | Self::Historical(Exact::Null)
        )
    }

    pub(crate) fn entries(self) -> impl Iterator<Item = (TextRef<'a>, Self)> + 'a {
        let (native, exact) = match self {
            Self::Native(Value::Object(fields)) => (Some(fields), None),
            Self::Historical(Exact::Object(fields)) => (None, Some(fields)),
            _ => (None, None),
        };
        native
            .into_iter()
            .flatten()
            .map(|(k, v)| (TextRef::Native(k), Self::Native(v)))
            .chain(
                exact
                    .into_iter()
                    .flatten()
                    .map(|(k, v)| (TextRef::Exact(k), Self::Historical(v))),
            )
    }

    pub(crate) fn fields(self) -> Vec<(Cow<'a, str>, Self)> {
        self.entries()
            .map(|(key, value)| (key.lossy(), value))
            .collect()
    }

    pub(crate) fn elements(self) -> impl Iterator<Item = Self> + 'a {
        let (native, exact) = match self {
            Self::Native(Value::Array(items)) => (Some(items), None),
            Self::Historical(Exact::Array(items)) => (None, Some(items)),
            _ => (None, None),
        };
        native
            .into_iter()
            .flatten()
            .map(Self::Native)
            .chain(exact.into_iter().flatten().map(Self::Historical))
    }

    pub(crate) fn items(self) -> Option<Vec<Self>> {
        self.is_array().then(|| self.elements().collect())
    }

    pub(crate) fn integer_text(self) -> Result<String, Raised> {
        if let Some(number) = self.number() {
            return match number {
                ScalarNumber::Float(n) => {
                    let n = trunc_float(n)?;
                    Ok(if n == 0.0 {
                        "0".into()
                    } else {
                        format!("{n:.0}")
                    })
                }
                _ => Ok(number.repr()),
            };
        }
        if let Some(flag) = self.boolean() {
            return Ok(u8::from(flag).to_string());
        }
        if let Some(text) = self.string() {
            return match text.as_str() {
                Some(text) => parse_integer(text),
                None => Err(Raised::new(
                    "ValueError",
                    &format!(
                        "invalid literal for int() with base 10: {}",
                        text.repr().chars().take(200).collect::<String>()
                    ),
                )),
            };
        }
        Err(Raised::new(
            "TypeError",
            &format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                self.type_name()
            ),
        ))
    }

    pub(crate) fn to_owned(self) -> OpenJson {
        match self {
            Self::Native(value) => OpenJson::Native(value.clone()),
            Self::Historical(value) => match self.project() {
                Ok(native) => OpenJson::Native(native),
                Err(_) => OpenJson::Historical(value.clone()),
            },
        }
    }

    pub(crate) fn scalar_eq(self, other: Self, numeric: bool) -> bool {
        if let (Some(a), Some(b)) = (self.string(), other.string()) {
            return a.code_points().eq(b.code_points());
        }
        let number = |value: Self| {
            value.number().or_else(|| {
                numeric
                    .then(|| value.boolean())
                    .flatten()
                    .map(|flag| ScalarNumber::Integer(i128::from(flag)))
            })
        };
        if let (Some(a), Some(b)) = (number(self), number(other)) {
            return if numeric {
                a.numeric_eq(b)
            } else {
                a.strict_eq(b)
            };
        }
        self.is_null() && other.is_null()
            || self
                .boolean()
                .is_some_and(|flag| other.boolean() == Some(flag))
    }

    pub(crate) fn strict_eq(self, other: Self) -> bool {
        if self.is_array() && other.is_array() {
            return same_sequence(self.elements(), other.elements(), Self::strict_eq);
        }
        if self.is_object() && other.is_object() {
            return same_sequence(self.entries(), other.entries(), |(a, v), (b, w)| {
                a.code_points().eq(b.code_points()) && v.strict_eq(w)
            });
        }
        self.scalar_eq(other, false)
    }

    pub(crate) fn numeric_eq(self, other: Self) -> bool {
        if self.is_array() && other.is_array() {
            return same_sequence(self.elements(), other.elements(), Self::numeric_eq);
        }
        if self.is_object() && other.is_object() {
            return self.entries().count() == other.entries().count()
                && self.entries().all(|(key, value)| {
                    other.entries().any(|(other_key, item)| {
                        key.code_points().eq(other_key.code_points()) && value.numeric_eq(item)
                    })
                });
        }
        self.scalar_eq(other, true)
    }

    pub(crate) fn has_surrogate(self) -> bool {
        self.string().is_some_and(|text| text.as_str().is_none())
            || self
                .entries()
                .any(|(key, value)| key.as_str().is_none() || value.has_surrogate())
            || self.elements().any(Self::has_surrogate)
    }

    pub(crate) fn project(self) -> Result<Value, ProjectionError> {
        self.project_at(&mut "$".into())
    }

    fn project_at(self, path: &mut String) -> Result<Value, ProjectionError> {
        let Self::Historical(value) = self else {
            let Self::Native(value) = self else {
                unreachable!()
            };
            return Ok(value.clone());
        };
        let error = |path: &str, kind| ProjectionError {
            path: path.into(),
            kind,
        };
        match value {
            Exact::Null => Ok(Value::Null),
            Exact::Bool(flag) => Ok(Value::Bool(*flag)),
            Exact::Integer(n) => native_integer(n).ok_or_else(|| {
                error(
                    path,
                    ProjectionKind::Integer {
                        digits: n.trim_start_matches('-').len(),
                    },
                )
            }),
            Exact::Float(n) => JsonNumber::from_f64(*n)
                .map(Value::Number)
                .ok_or_else(|| error(path, ProjectionKind::NonFinite)),
            Exact::String(t) => t
                .as_str()
                .map(|t| Value::String(t.into()))
                .ok_or_else(|| error(path, ProjectionKind::Surrogate)),
            Exact::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (index, value) in items.iter().enumerate() {
                    let end = path.len();
                    use std::fmt::Write;
                    write!(path, "[{index}]").unwrap();
                    out.push(value.as_ref().project_at(path)?);
                    path.truncate(end);
                }
                Ok(Value::Array(out))
            }
            Exact::Object(fields) => {
                let mut out = Map::new();
                for (key, value) in fields {
                    let key = key
                        .as_str()
                        .ok_or_else(|| error(path, ProjectionKind::Surrogate))?;
                    let end = path.len();
                    path.push('.');
                    path.push_str(key);
                    out.insert(key.into(), value.as_ref().project_at(path)?);
                    path.truncate(end);
                }
                Ok(Value::Object(out))
            }
        }
    }
}

fn same_sequence<T>(
    mut a: impl Iterator<Item = T>,
    mut b: impl Iterator<Item = T>,
    equal: impl Fn(T, T) -> bool,
) -> bool {
    loop {
        match (a.next(), b.next()) {
            (Some(a), Some(b)) => {
                if !equal(a, b) {
                    return false;
                }
            }
            (None, None) => return true,
            _ => return false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectionError {
    path: String,
    pub(crate) kind: ProjectionKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectionKind {
    Integer { digits: usize },
    NonFinite,
    Surrogate,
}

impl fmt::Display for ProjectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = &self.path;
        match self.kind {
            ProjectionKind::Integer { digits } => write!(
                f,
                "{at}: an integer of {digits} digits does not fit i64 or u64"
            ),
            ProjectionKind::NonFinite => write!(f, "{at}: a NaN or infinite float is not JSON"),
            ProjectionKind::Surrogate => {
                write!(f, "{at}: a string with a lone surrogate is not UTF-8")
            }
        }
    }
}
