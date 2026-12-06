//! Borrowed views of ordered shell JSON and exact open-record values.

use agent_runtime_support::encoding;
use agent_runtime_support::json::{
    self,
    wire::{self, Record, Text},
};
use agent_runtime_support::repr_text::exact::repr_code_points;
use agent_runtime_support::serde_json::{self, Value};
use num_bigint::BigInt;
use num_traits::{FromPrimitive, ToPrimitive};
use recipe_runtime::error::{Error as OperationError, ErrorKind};
use recipe_runtime::operation_record::{self, Layout};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;
use std::io::Read;

pub enum ShellJson {
    Native(Value),
    Wire(Record),
}

#[derive(Debug)]
pub enum LoadError {
    Decode {
        message: &'static str,
        line: usize,
        column: usize,
        position: usize,
    },
    Encoding(String),
    IntegerTooLong {
        digits: usize,
    },
    TooDeep {
        container: &'static str,
    },
}

impl LoadError {
    pub fn class(&self) -> &'static str {
        match self {
            Self::Decode { .. } => "JSONDecodeError",
            Self::Encoding(_) => "UnicodeDecodeError",
            Self::IntegerTooLong { .. } => "ValueError",
            Self::TooDeep { .. } => "RecursionError",
        }
    }
}

impl From<wire::Error> for LoadError {
    fn from(error: wire::Error) -> Self {
        match error {
            wire::Error::Syntax {
                message,
                line,
                column,
                position,
                ..
            } => Self::Decode {
                message,
                line,
                column,
                position,
            },
            wire::Error::Encoding(error) => Self::Encoding(error.to_string()),
            wire::Error::IntegerTooLong { digits } => Self::IntegerTooLong { digits },
            wire::Error::TooDeep { container } => Self::TooDeep { container },
            wire::Error::DuplicateKey(_) => {
                unreachable!("shell records keep the last duplicate value")
            }
        }
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode {
                message,
                line,
                column,
                position,
            } => write!(
                f,
                "{message}: line {line} column {column} (char {position})"
            ),
            Self::Encoding(message) => f.write_str(message),
            Self::IntegerTooLong { digits } => {
                wire::Error::IntegerTooLong { digits: *digits }.fmt(f)
            }
            Self::TooDeep { container } => wire::Error::TooDeep { container }.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {}

impl ShellJson {
    pub fn text(text: &str) -> Result<Self, LoadError> {
        if let Some(value) = native(text.as_bytes()) {
            return Ok(Self::Native(value));
        }
        wire::from_str(text)
            .map(|doc| Self::Wire(Record::decode(doc.root())))
            .map_err(Into::into)
    }

    pub(crate) fn point_text(text: &Text<'static>) -> Result<Self, LoadError> {
        if let Some(text) = text.as_str().map(str::to_owned) {
            return Self::text(&text);
        }
        wire::from_code_points(text.code_points(), false)
            .map(Self::Wire)
            .map_err(Into::into)
    }

    pub fn stdin() -> Option<Self> {
        let mut bytes = Vec::new();
        std::io::stdin().read_to_end(&mut bytes).ok()?;
        if let Some(value) = native(&bytes) {
            return Some(Self::Native(value));
        }
        let doc = wire::from_stdin(&bytes).ok()?;
        Some(Self::Wire(Record::decode(doc.root())))
    }

    pub fn file(bytes: &[u8]) -> Result<Self, LoadError> {
        if let Some(value) = native(bytes) {
            return Ok(Self::Native(value));
        }
        let text = encoding::decode_file_utf8(bytes)
            .map_err(|error| LoadError::Encoding(error.to_string()))?;
        let doc = wire::from_str(&text)?;
        Ok(Self::Wire(Record::decode(doc.root())))
    }

    pub fn root(&self) -> Field<'_> {
        match self {
            Self::Native(value) => Field::Native(value),
            Self::Wire(value) => Field::Wire(value),
        }
    }

    /// Own the record after retaining any exact integer or code-point values.
    pub fn into_record(self) -> Record {
        match self {
            Self::Native(value) => value.into(),
            Self::Wire(value) => value,
        }
    }

    pub(crate) fn array(values: Vec<Self>) -> Self {
        if values.iter().all(|value| matches!(value, Self::Native(_))) {
            return Self::Native(Value::Array(
                values
                    .into_iter()
                    .map(|value| {
                        let Self::Native(value) = value else {
                            unreachable!("native values only")
                        };
                        value
                    })
                    .collect(),
            ));
        }
        Self::Wire(Record::Array(
            values.into_iter().map(Self::into_record).collect(),
        ))
    }

    pub(crate) fn insert(&mut self, key: &str, value: Self) {
        let value = match (&mut *self, value) {
            (Self::Native(fields), Self::Native(value)) => {
                fields[key] = value;
                return;
            }
            (_, value) => value,
        };
        if let Self::Native(value) = self {
            *self = Self::Wire(std::mem::take(value).into());
        }
        let Self::Wire(Record::Object(fields)) = self else {
            unreachable!("record object")
        };
        if let Some((_, field)) = fields
            .iter_mut()
            .find(|(name, _)| name.as_str() == Some(key))
        {
            *field = value.into_record();
        } else {
            fields.push((key.to_owned().into(), value.into_record()));
        }
    }

    /// Render a default-layout ASCII transport record, optionally sorting object keys.
    pub fn ascii(self, sorted: bool) -> Result<String, OperationError> {
        let mut record = self.into_record();
        if sorted {
            sort_fields(&mut record);
        }
        operation_record::render_wire(&record, true, Layout::Compact)
            .map(|text| text.into_utf8().expect("ASCII record output"))
    }

    pub(crate) fn pretty(&self) -> String {
        match self {
            Self::Native(value) => json::pretty(value),
            Self::Wire(value) => match render(value, Layout::Pretty(2)) {
                Ok(text) => text.as_str().map(str::to_owned).unwrap_or_default(),
                Err(error) => error.to_string(),
            },
        }
    }

    pub(crate) fn sorted_text(mut self, layout: Layout) -> Result<Text<'static>, WriteError> {
        match &mut self {
            Self::Native(value) => {
                value.sort_all_objects();
                let text = match layout {
                    Layout::Pretty(indent) => json::pretty_indent(value, indent),
                    Layout::Compact => json::python_default(value),
                    Layout::Tight => json::tight(value),
                };
                Ok(Text::from(text.to_string()))
            }
            Self::Wire(value) => {
                sort_fields(value);
                render(value, layout)
            }
        }
    }

    pub(crate) fn sorted(self, layout: Layout) -> Result<String, String> {
        self.sorted_text(layout)
            .map_err(|_| {
                if matches!(layout, Layout::Pretty(_)) {
                    "json.dump failed"
                } else {
                    "json.dumps failed"
                }
                .to_owned()
            })?
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "UnicodeEncodeError: surrogates not allowed".into())
    }
}

fn native(bytes: &[u8]) -> Option<Value> {
    let value = serde_json::from_str(std::str::from_utf8(bytes).ok()?).ok()?;

    // A serde f64 can represent a rounded wide integer or the integer -0.
    // Parse all such records from the original tokens.
    fn exact(value: &Value) -> bool {
        match value {
            Value::Number(number) => !number.is_f64(),
            Value::Object(fields) => fields.values().all(exact),
            Value::Array(items) => items.iter().all(exact),
            _ => true,
        }
    }
    exact(&value).then_some(value)
}

fn sort_fields(value: &mut Record) {
    match value {
        Record::Array(items) => items.iter_mut().for_each(sort_fields),
        Record::Object(fields) => {
            fields.sort_by(|(a, _), (b, _)| a.code_points().cmp(b.code_points()));
            fields.iter_mut().for_each(|(_, value)| sort_fields(value));
        }
        _ => {}
    }
}

#[derive(Debug)]
pub(crate) enum WriteError {
    IntegerTooLong,
    TooDeep,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

fn render(record: &Record, layout: Layout) -> Result<Text<'static>, WriteError> {
    crate::protocol_record::render(record, false, layout).map_err(|error| {
        if error.is_value_error() {
            WriteError::IntegerTooLong
        } else {
            WriteError::TooDeep
        }
    })
}

#[derive(Clone, Copy)]
pub enum Field<'a> {
    Native(&'a Value),
    Wire(&'a Record),
}

impl<'a> Field<'a> {
    // Outer None identifies a non-object, independently of a missing key.
    pub fn member(self, key: &str) -> Option<Option<Self>> {
        match self {
            Self::Native(Value::Object(fields)) => Some(fields.get(key).map(Self::Native)),
            Self::Wire(value @ Record::Object(_)) => Some(value.get(key).map(Self::Wire)),
            _ => None,
        }
    }

    pub fn get(self, key: &str) -> Option<Self> {
        self.member(key).flatten()
    }

    pub(crate) fn object_len(self) -> Option<usize> {
        match self {
            Self::Native(Value::Object(fields)) => Some(fields.len()),
            Self::Wire(Record::Object(fields)) => Some(fields.len()),
            _ => None,
        }
    }

    pub(crate) fn object(self) -> Option<impl Iterator<Item = (Cow<'a, str>, Self)>> {
        let (native, wire) = match self {
            Self::Native(Value::Object(fields)) => (Some(fields), &[][..]),
            Self::Wire(Record::Object(fields)) => (None, fields.as_slice()),
            _ => return None,
        };
        Some(
            native
                .into_iter()
                .flatten()
                .map(|(key, value)| (Cow::Borrowed(key.as_str()), Self::Native(value)))
                // Provenance projects a lone surrogate in a key to empty UTF-8 text.
                .chain(wire.iter().map(|(key, value)| {
                    (
                        Cow::Borrowed(key.as_str().unwrap_or_default()),
                        Self::Wire(value),
                    )
                })),
        )
    }

    pub(crate) fn equals_count(self, count: usize) -> bool {
        match self {
            Self::Native(Value::Number(number)) if !number.is_f64() => {
                number.as_u64() == Some(count as u64)
            }
            Self::Native(Value::Bool(flag)) | Self::Wire(Record::Bool(flag)) => {
                usize::from(*flag) == count
            }
            Self::Wire(Record::Integer(number)) => number.parse::<usize>() == Ok(count),
            _ => {
                self.float().and_then(BigInt::from_f64) == Some(count.into())
                    && self.float().is_some_and(|number| number.fract() == 0.0)
            }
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
            Self::Wire(value) => operation_record::truthy(value),
        }
    }

    pub fn is_null(self) -> bool {
        matches!(self, Self::Native(Value::Null) | Self::Wire(Record::Null))
    }

    pub fn boolean(self) -> Option<bool> {
        match self {
            Self::Native(Value::Bool(flag)) | Self::Wire(Record::Bool(flag)) => Some(*flag),
            _ => None,
        }
    }

    pub fn string(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Native(Value::String(text)) => Some(Cow::Borrowed(text)),
            Self::Wire(Record::String(text)) => text.as_str().map(Cow::Borrowed),
            _ => None,
        }
    }

    pub fn array(self) -> Option<impl Iterator<Item = Self>> {
        let (native, wire) = match self {
            Self::Native(Value::Array(items)) => (items.as_slice(), &[][..]),
            Self::Wire(Record::Array(items)) => (&[][..], items.as_slice()),
            _ => return None,
        };
        Some(
            native
                .iter()
                .map(Self::Native)
                .chain(wire.iter().map(Self::Wire)),
        )
    }

    pub fn item_count(self) -> Option<usize> {
        match self {
            Self::Native(Value::String(text)) => Some(text.chars().count()),
            Self::Wire(Record::String(text)) => Some(text.code_points().count()),
            _ => self
                .object_len()
                .or_else(|| self.array().map(Iterator::count)),
        }
    }

    pub fn stripped_len(self) -> Option<usize> {
        match self {
            Self::Native(Value::String(text)) => Some(strip(text).chars().count()),
            Self::Wire(Record::String(text)) => Some(text.as_str().map_or_else(
                || {
                    let mut len = 0;
                    let mut trailing = 0;
                    for point in text
                        .code_points()
                        .skip_while(|point| char::from_u32(*point).is_some_and(char::is_whitespace))
                    {
                        len += 1;
                        if char::from_u32(point).is_some_and(char::is_whitespace) {
                            trailing += 1;
                        } else {
                            trailing = 0;
                        }
                    }
                    len - trailing
                },
                |text| text.trim().chars().count(),
            )),
            _ if !self.truthy() => Some(0),
            _ => None,
        }
    }

    pub(crate) fn repr(self) -> String {
        match self {
            Self::Native(Value::String(text)) => repr_code_points(text.chars().map(u32::from), 0),
            Self::Native(value) => Record::from(value.clone()).repr(),
            Self::Wire(value) => value.repr(),
        }
    }

    pub fn display(self) -> String {
        match self {
            Self::Native(Value::String(text)) => text.clone(),
            Self::Wire(Record::String(text)) => text.to_string(),
            _ => self.repr(),
        }
    }

    pub(crate) fn display_utf8(self) -> String {
        match self {
            Self::Wire(Record::String(text)) => text.as_str().unwrap_or_default().to_owned(),
            _ => self.display(),
        }
    }

    pub fn is_string(self) -> bool {
        matches!(
            self,
            Self::Native(Value::String(_)) | Self::Wire(Record::String(_))
        )
    }

    pub(crate) fn integer(self) -> Option<i64> {
        match self {
            Self::Native(Value::Number(number)) => number.as_i64(),
            Self::Wire(Record::Integer(number)) => number.parse().ok(),
            Self::Wire(Record::Float(number)) => Some(*number as i64),
            _ => self.string()?.trim().parse().ok(),
        }
    }

    fn float(self) -> Option<f64> {
        match self {
            Self::Native(Value::Number(number)) if number.is_f64() => number.as_f64(),
            Self::Wire(Record::Float(number)) => Some(*number),
            _ => None,
        }
    }

    pub fn positive_integer(self) -> Option<String> {
        match self {
            Self::Native(Value::Number(number)) => {
                number.as_u64().filter(|n| *n > 0).map(|n| n.to_string())
            }
            Self::Wire(Record::Integer(number)) if number != "0" && !number.starts_with('-') => {
                Some(number.clone())
            }
            _ => None,
        }
    }

    pub(crate) fn to_owned_json(self) -> ShellJson {
        match self {
            Self::Native(value) => ShellJson::Native(value.clone()),
            Self::Wire(value) => ShellJson::Wire(value.clone()),
        }
    }

    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::Native(Value::Null) => "NoneType",
            Self::Native(Value::Bool(_)) => "bool",
            Self::Native(Value::Number(number)) if number.is_f64() => "float",
            Self::Native(Value::Number(_)) => "int",
            Self::Native(Value::String(_)) => "str",
            Self::Native(Value::Array(_)) => "list",
            Self::Native(Value::Object(_)) => "dict",
            Self::Wire(value) => value.type_name(),
        }
    }

    pub(crate) fn same_ordered(self, other: Self) -> bool {
        match (self, other) {
            (Self::Wire(a), Self::Wire(b)) => a == b,
            (Self::Native(a), Self::Wire(b)) | (Self::Wire(b), Self::Native(a)) => {
                &Record::from(a.clone()) == b
            }
            (Self::Native(a), Self::Native(b)) => match (a, b) {
                (Value::Object(a), Value::Object(b)) => {
                    a.len() == b.len()
                        && a.iter().zip(b).all(|((ak, av), (bk, bv))| {
                            ak == bk && Self::Native(av).same_ordered(Self::Native(bv))
                        })
                }
                (Value::Array(a), Value::Array(b)) => {
                    a.len() == b.len()
                        && a.iter()
                            .zip(b)
                            .all(|(a, b)| Self::Native(a).same_ordered(Self::Native(b)))
                }
                _ => a == b,
            },
        }
    }

    pub(crate) fn same_ledger(self, other: Self) -> bool {
        self.same_unordered(other, true)
    }

    pub(crate) fn same_value(self, other: Self) -> bool {
        self.same_unordered(other, false)
    }

    fn same_unordered(self, other: Self, ledger: bool) -> bool {
        if let (Some(size), Some(other_size)) = (self.object_len(), other.object_len()) {
            if size != other_size {
                return false;
            }
            if let (Self::Wire(Record::Object(a)), Self::Wire(Record::Object(b))) = (self, other) {
                return a.iter().all(|(key, value)| {
                    (!ledger || key.as_str().is_some())
                        && b.iter()
                            .find(|(other_key, _)| other_key == key)
                            .is_some_and(|(_, other_value)| {
                                Self::Wire(value).same_unordered(Self::Wire(other_value), ledger)
                            })
                });
            }
            if let (Self::Native(a), Self::Wire(Record::Object(b)))
            | (Self::Wire(Record::Object(b)), Self::Native(a)) = (self, other)
            {
                return b.iter().all(|(key, value)| {
                    key.as_str()
                        .and_then(|key| a.get(key))
                        .is_some_and(|native| {
                            Self::Native(native).same_unordered(Self::Wire(value), ledger)
                        })
                });
            }
            return self.object().unwrap().all(|(key, value)| {
                other
                    .get(&key)
                    .is_some_and(|other| value.same_unordered(other, ledger))
            });
        }
        if let (Some(a), Some(b)) = (self.array(), other.array()) {
            return self.item_count() == other.item_count()
                && a.zip(b).all(|(a, b)| a.same_unordered(b, ledger));
        }
        let (a, b) = (self.whole_number(), other.whole_number());
        let (af, bf) = (self.float(), other.float());
        if ledger {
            match (a.as_ref(), af, b.as_ref(), bf) {
                (Some((a, false)), _, _, Some(b)) => return a.to_f64() == Some(b),
                (_, Some(a), Some((b, false)), _) => return b.to_f64() == Some(a),
                (Some((_, true)), _, _, Some(_)) | (_, Some(_), Some((_, true)), _) => {
                    return false
                }
                _ => {}
            }
        }
        match numeric_order(a.as_ref(), af, b.as_ref(), bf) {
            Some(order) => order == Some(Ordering::Equal),
            None => self.same_ordered(other),
        }
    }

    pub(crate) fn less_than(self, other: Self) -> Result<bool, OperationError> {
        if let Some(order) = numeric_order(
            self.whole_number().as_ref(),
            self.float(),
            other.whole_number().as_ref(),
            other.float(),
        ) {
            return Ok(order == Some(Ordering::Less));
        }
        if let (Some(a), Some(b)) = (self.code_point_text(), other.code_point_text()) {
            return Ok(a.code_points().lt(b.code_points()));
        }
        if let (Some(a), Some(b)) = (self.array(), other.array()) {
            for (a, b) in a.zip(b) {
                if !a.same_value(b) {
                    return a.less_than(b);
                }
            }
            return Ok(self.item_count() < other.item_count());
        }
        Err(OperationError::new(
            ErrorKind::Type,
            format!(
                "'<' not supported between instances of '{}' and '{}'",
                self.type_name(),
                other.type_name()
            ),
        ))
    }

    pub(crate) fn code_point_text(self) -> Option<Text<'static>> {
        match self {
            Self::Native(Value::String(text)) => Some(Text::from((text).to_string())),
            Self::Wire(Record::String(text)) => Some(code_points(text)),
            _ => None,
        }
    }

    fn whole_number(self) -> Option<(BigInt, bool)> {
        match self {
            Self::Native(Value::Number(number)) if !number.is_f64() => number
                .to_string()
                .parse()
                .ok()
                .map(|number| (number, false)),
            Self::Wire(Record::Integer(number)) => {
                number.parse().ok().map(|number| (number, false))
            }
            _ => self
                .boolean()
                .map(|flag| (BigInt::from(u8::from(flag)), true)),
        }
    }
}

fn numeric_order(
    a: Option<&(BigInt, bool)>,
    af: Option<f64>,
    b: Option<&(BigInt, bool)>,
    bf: Option<f64>,
) -> Option<Option<Ordering>> {
    fn integer_float(integer: &BigInt, float: f64) -> Option<Ordering> {
        if float.is_nan() {
            return None;
        }
        if float == f64::INFINITY {
            return Some(Ordering::Less);
        }
        if float == f64::NEG_INFINITY {
            return Some(Ordering::Greater);
        }
        let truncated = BigInt::from_f64(float).expect("the float is finite");
        Some(
            integer
                .cmp(&truncated)
                .then_with(|| 0.0_f64.partial_cmp(&float.fract()).unwrap()),
        )
    }
    match (a, af, b, bf) {
        (Some((a, _)), _, Some((b, _)), _) => Some(Some(a.cmp(b))),
        (_, Some(a), _, Some(b)) => Some(a.partial_cmp(&b)),
        (Some((a, _)), _, _, Some(b)) => Some(integer_float(a, b)),
        (_, Some(a), Some((b, _)), _) => Some(integer_float(b, a).map(Ordering::reverse)),
        _ => None,
    }
}

pub(crate) fn code_points(text: &Text<'_>) -> Text<'static> {
    text.clone().into_owned()
}

pub fn strip(text: &str) -> &str {
    text.trim()
}
