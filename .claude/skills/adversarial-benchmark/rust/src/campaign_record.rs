//! Ordered JSON records shared by campaign declarations and benchmark artifacts.
//! Values outside the native JSON domain keep their original wire representation.

use crate::guidellm::Failure;
use crate::pynumber::{
    float_call, float_from_int, float_from_str, int_call, int_from_float, int_from_str, PyException,
};
use agent_runtime_support::text::CodePointString as PyStr;
use crate::pyvalue::{DumpError, PyDict, PyValue};
use crate::report_support::{json_text, JsonText, ReportValue};
use agent_runtime_support::json::wire::{self, Record, Text};
use agent_runtime_support::repr_text::exact;
use agent_runtime_support::serde_json::{self, Map, Number, Value};
use num_bigint::BigInt;
use std::borrow::Cow;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CampaignRecord {
    Native(Value),
    Open(Record),
    Wire(PyValue),
}

impl CampaignRecord {
    pub(crate) const NULL: Self = Self::Native(Value::Null);

    pub(crate) fn parse(text: &str) -> Result<Self, crate::pyjson::LoadError> {
        if numbers_fit_native(text) {
            if let Ok(value) = serde_json::from_str(text) {
                return Ok(Self::Native(value));
            }
        }
        wire::from_str(text)
            .map(|document| Self::Open(Record::decode(document.root())))
            .map_err(load_error)
    }

    /// A UTF-8 file uses universal newlines before decoding. Wire-decoded
    /// scalars can still use the native representation when the bridge is exact.
    pub(crate) fn parse_file(bytes: &[u8]) -> Result<Self, crate::pyjson::LoadError> {
        let text = agent_runtime_support::text::decode_file_utf8(bytes)
            .map_err(|error| crate::pyjson::LoadError::Encoding(error.to_string()))?;
        Self::parse(&text).map(Self::into_native_if_lossless)
    }

    pub(crate) fn parse_text(text: &PyStr) -> Result<Self, crate::pyjson::LoadError> {
        if let Some(text) = text.to_utf8() {
            Self::parse(&text).map(Self::into_native_if_lossless)
        } else if let Ok(bytes) = text.to_surrogateescape_bytes() {
            wire::from_stdin(&bytes)
                .map(|document| Self::Open(Record::decode(document.root())))
                .map_err(load_error)
        } else {
            crate::pyjson::loads_text(text).map(Self::from_wire)
        }
    }

    pub(crate) fn load_optional(path: &PyStr) -> Result<Option<Self>, Failure> {
        let Some(bytes) = crate::pyfs::read_optional_json_bytes(path) else {
            return Ok(None);
        };
        crate::pyfs::optional_json(Self::parse_file(&bytes))
    }

    pub(crate) fn object() -> Self {
        Self::Native(Value::Object(Map::new()))
    }

    pub(crate) fn array(items: Vec<Self>) -> Self {
        if items.iter().all(|item| matches!(item, Self::Native(_))) {
            Self::Native(Value::Array(
                items
                    .into_iter()
                    .map(|item| match item {
                        Self::Native(value) => value,
                        _ => unreachable!("all items are native"),
                    })
                    .collect(),
            ))
        } else if items.iter().any(|item| matches!(item, Self::Wire(_))) {
            Self::Wire(PyValue::List(
                items.into_iter().map(Self::into_wire).collect(),
            ))
        } else {
            Self::Open(Record::Array(
                items.into_iter().map(Self::into_open).collect(),
            ))
        }
    }

    pub(crate) fn from_text(text: PyStr) -> Self {
        match text.to_utf8() {
            Some(text) => Self::Native(Value::String(text)),
            None => Self::Open(Record::String(Text::from_code_points(
                text.code_points().to_vec(),
            ))),
        }
    }

    pub(crate) fn from_integer(number: BigInt) -> Self {
        if let Ok(value) = i64::try_from(&number) {
            Self::Native(value.into())
        } else if let Ok(value) = u64::try_from(&number) {
            Self::Native(value.into())
        } else {
            Self::Open(Record::Integer(number.to_string()))
        }
    }

    pub(crate) fn from_float(number: f64) -> Self {
        match agent_runtime_support::serde_json::Number::from_f64(number) {
            Some(number) => Self::Native(Value::Number(number)),
            None => Self::Open(Record::Float(number)),
        }
    }

    pub(crate) fn from_wire(value: PyValue) -> Self {
        match Value::try_from(&value) {
            Ok(native) => Self::Native(native),
            Err(_) => Self::Wire(value),
        }
    }

    pub(crate) fn into_native_if_lossless(self) -> Self {
        match self {
            Self::Wire(value) => Self::from_wire(value),
            Self::Open(value) => value.project().map_or(Self::Open(value), Self::Native),
            native => native,
        }
    }

    pub(crate) fn value(&self) -> CampaignField<'_> {
        match self {
            Self::Native(value) => CampaignField::Native(value),
            Self::Open(value) => CampaignField::Open(value),
            Self::Wire(value) => CampaignField::Wire(value),
        }
    }

    pub(crate) fn without_annotations(self) -> Self {
        match self {
            Self::Native(Value::Object(mut fields)) => {
                fields.retain(|key, _| !key.starts_with('_'));
                Self::Native(Value::Object(fields))
            }
            Self::Open(Record::Object(mut fields)) => {
                fields.retain(|(key, _)| !key.as_str().is_some_and(|text| text.starts_with('_')));
                Self::Open(Record::Object(fields))
            }
            Self::Wire(PyValue::Dict(fields)) => Self::Wire(PyValue::Dict(
                crate::campaign_validator::strip_annotations(&fields),
            )),
            other => other,
        }
    }

    pub(crate) fn set(&mut self, key: &str, value: Value) {
        self.set_record(key, Self::Native(value));
    }

    pub(crate) fn set_record(&mut self, key: &str, record: Self) {
        match (&mut *self, record) {
            (Self::Native(Value::Object(fields)), Self::Native(value)) => {
                fields.insert(key.to_owned(), value);
            }
            (_, record) => self.set_key(key.to_owned().into(), record),
        }
    }

    pub(crate) fn set_text_key(&mut self, key: PyStr, record: Self) {
        if let Some(key) = key.to_utf8() {
            self.set_record(&key, record);
        } else {
            self.set_key(Text::from_code_points(key.code_points().to_vec()), record);
        }
    }

    fn set_key(&mut self, key: Text<'static>, record: Self) {
        let previous = std::mem::replace(self, Self::NULL);
        if matches!(previous, Self::Wire(_)) || matches!(record, Self::Wire(_)) {
            let mut fields = previous
                .into_wire_object()
                .expect("record updates require an object");
            fields.insert(
                PyStr::from_code_points(key.code_points().collect()),
                record.into_wire(),
            );
            *self = Self::Wire(PyValue::Dict(fields));
            return;
        }
        let Record::Object(mut fields) = previous.into_open() else {
            unreachable!("record updates require an object");
        };
        let value = record.into_open();
        if let Some((_, old)) = fields.iter_mut().find(|(name, _)| *name == key) {
            *old = value;
        } else {
            fields.push((key, value));
        }
        *self = Self::Open(Record::Object(fields));
    }

    pub(crate) fn open(self) -> Result<Record, PyValue> {
        match self {
            Self::Wire(value) => Err(value),
            record => Ok(record.into_open()),
        }
    }

    pub(crate) fn into_open(self) -> Record {
        match self {
            Self::Native(value) => value.into(),
            Self::Open(value) => value,
            Self::Wire(_) => unreachable!("tagged values stay at their existing boundary"),
        }
    }

    pub(crate) fn into_wire_object(self) -> Option<PyDict> {
        match self.into_wire() {
            PyValue::Dict(fields) => Some(fields),
            _ => None,
        }
    }

    pub(crate) fn into_wire(self) -> PyValue {
        match self {
            Self::Native(value) => PyValue::from(value),
            Self::Open(value) => legacy_json(&value),
            Self::Wire(value) => value,
        }
    }

    pub(crate) fn dumps_ascii(&self) -> Result<String, DumpError> {
        match self {
            Self::Native(value) => Ok(json_text(value, JsonText::AsciiWire)
                .to_utf8()
                .expect("ASCII JSON")),
            Self::Open(value) => Ok(Self::open_ascii(value, false)?
                .to_utf8()
                .expect("ASCII JSON")),
            Self::Wire(value) => value.dumps_ascii(),
        }
    }

    pub(crate) fn dumps_pretty(&self) -> Result<PyStr, DumpError> {
        match self {
            Self::Native(value) => Ok(json_text(value, JsonText::Pretty)),
            Self::Open(value) => dump_open(value, Some(2), false, false),
            Self::Wire(value) => value.dumps_pretty(),
        }
    }

    pub(crate) fn dumps_compact(&self) -> Result<PyStr, DumpError> {
        match self {
            Self::Native(value) => Ok(json_text(value, JsonText::Wire)),
            Self::Open(value) => dump_open(value, None, false, false),
            Self::Wire(value) => value.dumps_unicode(),
        }
    }

    pub(crate) fn dumps_cli_pretty(&self) -> Result<PyStr, DumpError> {
        match self {
            Self::Native(value) => crate::report_support::cli_pretty_json(value),
            Self::Open(value) => dump_open(value, Some(2), false, false),
            Self::Wire(value) => value.dumps_pretty(),
        }
    }

    pub(crate) fn open_ascii(value: &Record, tight: bool) -> Result<PyStr, DumpError> {
        dump_open(value, None, true, tight)
    }
}

pub(crate) fn load_error(error: wire::Error) -> crate::pyjson::LoadError {
    use crate::pyjson::LoadError;
    match error {
        wire::Error::Syntax {
            message,
            line,
            column,
            position,
            ..
        } => LoadError::Decode {
            message,
            line,
            column,
            position,
        },
        wire::Error::Encoding(error) => LoadError::Encoding(error.to_string()),
        wire::Error::IntegerTooLong { digits } => LoadError::IntegerTooLong { digits },
        wire::Error::TooDeep { container } => LoadError::TooDeep { container },
        wire::Error::DuplicateKey(_) => unreachable!("campaign records allow repeated keys"),
    }
}

// Adapters whose public entry points still take tagged compatibility values.
fn legacy_json(value: &Record) -> PyValue {
    match value {
        Record::Null => PyValue::None,
        Record::Bool(flag) => PyValue::Bool(*flag),
        Record::Integer(number) => PyValue::Int(number.parse().expect("decoded integer")),
        Record::Float(number) => PyValue::Float(*number),
        Record::String(text) => PyValue::Str(PyStr::from_code_points(text.code_points().collect())),
        Record::Array(items) => PyValue::List(items.iter().map(legacy_json).collect()),
        Record::Object(fields) => {
            let mut out = PyDict::new();
            for (key, value) in fields {
                out.insert(
                    PyStr::from_code_points(key.code_points().collect()),
                    legacy_json(value),
                );
            }
            PyValue::Dict(out)
        }
    }
}

fn dump_open(
    value: &Record,
    indent: Option<usize>,
    ascii: bool,
    tight: bool,
) -> Result<PyStr, DumpError> {
    struct Layout {
        width: Option<usize>,
        ascii: bool,
        tight: bool,
    }
    impl Layout {
        fn string(&self, out: &mut PyStr, text: &Text<'_>) {
            PyStr::from_code_points(text.code_points().collect()).write_json(out, self.ascii);
        }

        fn indent(&self, out: &mut PyStr, depth: usize) {
            if let Some(width) = self.width {
                out.push_str("\n");
                out.push_str(&" ".repeat(width * depth));
            }
        }

        fn separator(&self, out: &mut PyStr, index: usize, depth: usize) {
            if index > 0 {
                out.push_str(if self.width.is_some() || self.tight {
                    ","
                } else {
                    ", "
                });
            }
            self.indent(out, depth);
        }

        fn write(&self, value: &Record, out: &mut PyStr, depth: usize) -> Result<(), DumpError> {
            let pretty = self.width.is_some();
            match value {
                Record::Null => out.push_str("null"),
                Record::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
                Record::Integer(number) => {
                    if number.trim_start_matches('-').len() > 4300 {
                        return Err(DumpError::IntegerTooLong);
                    }
                    out.push_str(number);
                }
                Record::Float(number) => {
                    if pretty && depth >= 995 {
                        return Err(DumpError::TooDeep);
                    }
                    let text = if number.is_nan() {
                        "NaN".into()
                    } else if *number == f64::INFINITY {
                        "Infinity".into()
                    } else if *number == f64::NEG_INFINITY {
                        "-Infinity".into()
                    } else {
                        exact::float_repr(*number)
                    };
                    out.push_str(&text);
                }
                Record::String(text) => self.string(out, text),
                Record::Array(items) => {
                    if pretty && depth >= 995 {
                        return Err(DumpError::TooDeep);
                    }
                    out.push_str("[");
                    if !items.is_empty() {
                        for (index, item) in items.iter().enumerate() {
                            self.separator(out, index, depth + 1);
                            self.write(item, out, depth + 1)?;
                        }
                        self.indent(out, depth);
                    }
                    out.push_str("]");
                }
                Record::Object(fields) => {
                    if pretty && depth >= 995 {
                        return Err(DumpError::TooDeep);
                    }
                    out.push_str("{");
                    if !fields.is_empty() {
                        for (index, (key, value)) in fields.iter().enumerate() {
                            self.separator(out, index, depth + 1);
                            self.string(out, key);
                            out.push_str(if self.tight { ":" } else { ": " });
                            self.write(value, out, depth + 1)?;
                        }
                        self.indent(out, depth);
                    }
                    out.push_str("}");
                }
            }
            Ok(())
        }
    }

    let mut out = PyStr::default();
    Layout {
        width: indent,
        ascii,
        tight,
    }
    .write(value, &mut out, 0)?;
    Ok(out)
}

/// Serde checks the JSON grammar. Check the number tokens first because its
/// default decoder can round wide integers and parse some decimals differently.
fn numbers_fit_native(text: &str) -> bool {
    let mut quoted = false;
    let mut bytes = text.bytes().enumerate().peekable();
    while let Some((start, byte)) = bytes.next() {
        match byte {
            b'"' => quoted = !quoted,
            b'\\' if quoted => {
                bytes.next();
            }
            b'0'..=b'9' | b'-' if !quoted => {
                while bytes.peek().is_some_and(|(_, next)| {
                    matches!(next, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
                }) {
                    bytes.next();
                }
                let end = bytes.peek().map_or(text.len(), |&(index, _)| index);
                let token = &text[start..end];
                if token.contains(['.', 'e', 'E']) {
                    let Ok(number) = serde_json::from_str::<Number>(token) else {
                        return false;
                    };
                    let exact = token.parse::<f64>().ok().map(f64::to_bits);
                    if number.as_f64().map(f64::to_bits) != exact {
                        return false;
                    }
                } else if token == "-0"
                    || (token.parse::<i64>().is_err() && token.parse::<u64>().is_err())
                {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

#[derive(Clone, Copy)]
pub(crate) enum CampaignField<'a> {
    Native(&'a Value),
    Open(&'a Record),
    Wire(&'a PyValue),
}

#[derive(Clone, Copy)]
enum MixedEquality {
    PythonNativeFirst,
    PythonWireFirst,
}

impl MixedEquality {
    fn matches(self, native: &Value, wire: &PyValue) -> bool {
        use crate::pysort::py_eq;

        match (native, wire.peel()) {
            (Value::Array(native), PyValue::List(wire)) => {
                native.len() == wire.len()
                    && native
                        .iter()
                        .zip(wire)
                        .all(|(left, right)| self.matches(left, right))
            }
            (Value::Object(native), PyValue::Dict(wire)) => {
                if native.len() != wire.len() {
                    return false;
                }
                // Python-style equality searches the right-hand entries by rendered key.
                // A specialized wire key can render the same text as a string key.
                match self {
                    Self::PythonNativeFirst => native.iter().all(|(name, value)| {
                        wire.iter()
                            .find(|(key, _)| key.equals(name))
                            .is_some_and(|(_, other)| self.matches(value, other))
                    }),
                    Self::PythonWireFirst => wire.iter().all(|(key, value)| {
                        native
                            .iter()
                            .find(|(name, _)| key.equals(name))
                            .is_some_and(|(_, other)| self.matches(other, value))
                    }),
                }
            }
            (Value::Array(_) | Value::Object(_), _) => false,
            (Value::String(text), PyValue::Str(wire)) => wire.equals(text),
            (Value::String(_), _) => false,
            (native, wire) => {
                let native = PyValue::from(native);
                match self {
                    Self::PythonNativeFirst => py_eq(&native, wire),
                    Self::PythonWireFirst => py_eq(wire, &native),
                }
            }
        }
    }
}

impl<'a> CampaignField<'a> {
    pub(crate) const NULL: Self = Self::Native(&Value::Null);

    pub(crate) fn is_object(self) -> bool {
        match self {
            Self::Native(value) => value.is_object(),
            Self::Open(value) => matches!(value, Record::Object(_)),
            Self::Wire(value) => matches!(value.peel(), PyValue::Dict(_)),
        }
    }

    pub(crate) fn is_array(self) -> bool {
        match self {
            Self::Native(value) => value.is_array(),
            Self::Open(value) => matches!(value, Record::Array(_)),
            Self::Wire(value) => matches!(value.peel(), PyValue::List(_)),
        }
    }

    pub(crate) fn length(self) -> Option<usize> {
        match self {
            Self::Native(value) => value.length(),
            Self::Open(Record::String(text)) => Some(text.code_points().count()),
            Self::Open(Record::Array(items)) => Some(items.len()),
            Self::Open(Record::Object(fields)) => Some(fields.len()),
            Self::Open(_) => None,
            Self::Wire(value) => value.length(),
        }
    }

    pub(crate) fn dumps_compact(self) -> Result<PyStr, DumpError> {
        match self {
            Self::Native(value) => Ok(json_text(value, JsonText::Wire)),
            Self::Open(value) => dump_open(value, None, false, false),
            Self::Wire(value) => value.dumps_unicode(),
        }
    }

    pub(crate) fn get(self, key: &str) -> Option<Self> {
        match self {
            Self::Native(value) => value.as_object()?.get(key).map(Self::Native),
            Self::Open(value) => value.get(key).map(Self::Open),
            Self::Wire(value) => match value.peel() {
                PyValue::Dict(fields) => fields.get(key).map(Self::Wire),
                _ => None,
            },
        }
    }

    pub(crate) fn checked_get(self, key: &str) -> Result<Option<Self>, Failure> {
        match self {
            Self::Native(value) => value
                .checked_field(key)
                .map(|field| field.map(Self::Native)),
            Self::Open(value @ Record::Object(_)) => Ok(value.get(key).map(Self::Open)),
            Self::Open(value) => Err(Failure::new(
                "AttributeError",
                &format!("'{}' object has no attribute 'get'", value.type_name()),
            )),
            Self::Wire(value) => value.checked_field(key).map(|field| field.map(Self::Wire)),
        }
    }

    pub(crate) fn required(self, key: &str) -> Result<Self, Failure> {
        match self {
            Self::Native(value) => value.required(key).map(Self::Native),
            Self::Open(value) => {
                if let Record::Object(_) = value {
                    value
                        .get(key)
                        .map(Self::Open)
                        .ok_or_else(|| Failure::new("KeyError", &exact::repr_str(key)))
                } else {
                    Err(crate::pydyn::subscript(&legacy_json(value), key)
                        .expect_err("string lookup on a non-object"))
                }
            }
            Self::Wire(value) => crate::pydyn::subscript(value, key).map(Self::Wire),
        }
    }

    pub(crate) fn get_or_null(self, key: &str) -> Result<Self, Failure> {
        Ok(self.checked_get(key)?.unwrap_or(Self::Native(&Value::Null)))
    }

    /// Reads a member of an optional object historically expressed as `value or {}`.
    pub(crate) fn optional_member(self, key: &str) -> Result<Self, Failure> {
        if self.truthy() {
            self.get_or_null(key)
        } else {
            Ok(Self::NULL)
        }
    }

    pub(crate) fn same_value(self, other: Self) -> bool {
        match (self, other) {
            (Self::Native(left), Self::Native(right)) => left.same_value(right),
            (Self::Wire(left), Self::Wire(right)) => crate::pysort::py_eq(left, right),
            (Self::Open(_), Self::Wire(_)) | (Self::Wire(_), Self::Open(_)) => {
                crate::pysort::py_eq(&self.to_wire(), &other.to_wire())
            }
            (Self::Open(_), _) | (_, Self::Open(_)) => self.same_json(other, false),
            (Self::Native(native), Self::Wire(wire)) => {
                MixedEquality::PythonNativeFirst.matches(native, wire)
            }
            (Self::Wire(wire), Self::Native(native)) => {
                MixedEquality::PythonWireFirst.matches(native, wire)
            }
        }
    }

    /// Declaration duplicate checks compare types and object entry order.
    pub(crate) fn same_declaration_value(self, other: Self) -> bool {
        match (self, other) {
            (Self::Native(Value::Object(left)), Self::Native(Value::Object(right))) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|((key, value), (other_key, other_value))| {
                            key == other_key
                                && Self::Native(value)
                                    .same_declaration_value(Self::Native(other_value))
                        })
            }
            (Self::Native(Value::Array(left)), Self::Native(Value::Array(right))) => {
                left.len() == right.len()
                    && left.iter().zip(right).all(|(value, other_value)| {
                        Self::Native(value).same_declaration_value(Self::Native(other_value))
                    })
            }
            (Self::Native(left), Self::Native(right)) => left == right,
            (Self::Wire(left), Self::Wire(right)) => left == right,
            (Self::Open(_), Self::Wire(_)) | (Self::Wire(_), Self::Open(_)) => {
                self.to_wire() == other.to_wire()
            }
            (Self::Open(_), _) | (_, Self::Open(_)) => self.same_json(other, true),
            (Self::Native(native), Self::Wire(wire)) | (Self::Wire(wire), Self::Native(native)) => {
                agent_runtime_support::value_bridge::eq_native_historical(native, wire)
            }
        }
    }

    fn same_json(self, other: Self, ordered: bool) -> bool {
        use crate::pyops::Num;

        if self.is_array() && other.is_array() {
            return self.items().count() == other.items().count()
                && self
                    .items()
                    .zip(other.items())
                    .all(|(a, b)| a.same_json(b, ordered));
        }
        if self.is_object() && other.is_object() {
            let left = || self.json_members();
            let right = || other.json_members();
            if left().count() != right().count() {
                return false;
            }
            let keys_equal = |a: JsonKey<'_>, b: JsonKey<'_>| a.code_points().eq(b.code_points());
            return if ordered {
                left()
                    .zip(right())
                    .all(|((a, v), (b, w))| keys_equal(a, b) && v.same_json(w, true))
            } else {
                left().all(|(a, v)| {
                    right()
                        .find(|(b, _)| keys_equal(a, *b))
                        .is_some_and(|(_, w)| v.same_json(w, false))
                })
            };
        }
        if let (Some(a), Some(b)) = (self.text_points(), other.text_points()) {
            return a == b;
        }
        if ordered && (self.boolean().is_some() || other.boolean().is_some()) {
            return self.boolean() == other.boolean();
        }
        match (self.number(), other.number()) {
            (Some(Num::Int(a)), Some(Num::Int(b))) => a == b,
            (Some(Num::Float(a)), Some(Num::Float(b))) => a == b,
            (Some(Num::Int(n)), Some(Num::Float(f))) | (Some(Num::Float(f)), Some(Num::Int(n))) => {
                !ordered
                    && f.is_finite()
                    && f.fract() == 0.0
                    && int_from_float(f).is_ok_and(|i| i == n)
            }
            _ => self.is_null() && other.is_null(),
        }
    }

    fn json_members(self) -> impl Iterator<Item = (JsonKey<'a>, Self)> {
        let (native, open) = match self {
            Self::Native(value) => (value.as_object(), &[][..]),
            Self::Open(value) => (None, value.members()),
            Self::Wire(_) => (None, &[][..]),
        };
        native
            .into_iter()
            .flatten()
            .map(|(key, value)| (JsonKey::Native(key), Self::Native(value)))
            .chain(
                open.iter()
                    .map(|(key, value)| (JsonKey::Open(key), Self::Open(value))),
            )
    }

    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::Native(value) => ReportValue::type_name(value),
            Self::Open(value) => value.type_name(),
            Self::Wire(value) => value.type_name(),
        }
    }

    pub(crate) fn text_is(self, expected: &str) -> bool {
        match self {
            Self::Native(value) => value.as_str() == Some(expected),
            Self::Open(value) => value.text().and_then(Text::as_str) == Some(expected),
            Self::Wire(value) => crate::pydyn::is_text(value, expected),
        }
    }

    pub(crate) fn display_text(self) -> PyStr {
        match self {
            Self::Native(value) => crate::report_support::display_json(value),
            Self::Open(value) => value.text().map_or_else(
                || PyStr::new(&value.repr()),
                |text| PyStr::from_code_points(text.code_points().collect()),
            ),
            Self::Wire(value) => value.display_text(),
        }
    }

    pub(crate) fn repr(self) -> String {
        match self {
            Self::Native(Value::String(text)) => exact::repr_str(text),
            Self::Native(value) => crate::report_support::display_json(value)
                .to_utf8()
                .expect("native JSON contains Unicode text"),
            Self::Open(value) => value.repr(),
            Self::Wire(value) => value.repr(),
        }
    }

    /// The exact integer or float used by the legacy arithmetic contracts.
    pub(crate) fn number(self) -> Option<crate::pyops::Num> {
        use crate::pyops::{num_of, Num};
        match self {
            Self::Native(Value::Bool(value)) => Some(Num::Int(u8::from(*value).into())),
            Self::Native(Value::Number(value)) => {
                if let Some(value) = value.as_i64() {
                    Some(Num::Int(value.into()))
                } else if let Some(value) = value.as_u64() {
                    Some(Num::Int(value.into()))
                } else {
                    value.as_f64().map(Num::Float)
                }
            }
            Self::Native(_) => None,
            Self::Open(Record::Bool(flag)) => Some(Num::Int(u8::from(*flag).into())),
            Self::Open(Record::Integer(number)) => number.parse().ok().map(Num::Int),
            Self::Open(Record::Float(number)) => Some(Num::Float(*number)),
            Self::Open(_) => None,
            Self::Wire(value) => num_of(value),
        }
    }

    pub(crate) fn coerce_float(self) -> Result<f64, PyException> {
        use crate::pyops::Num;
        match self {
            Self::Wire(value) => float_call(value),
            Self::Open(Record::String(_)) | Self::Native(Value::String(_)) => {
                float_from_str(&self.text_points().unwrap())
            }
            _ => match self.number() {
                Some(Num::Int(number)) => float_from_int(&number),
                Some(Num::Float(number)) => Ok(number),
                None => Err(PyException::new(
                    "TypeError",
                    format!(
                        "float() argument must be a string or a real number, not '{}'",
                        self.type_name(),
                    ),
                )),
            },
        }
    }

    pub(crate) fn coerce_integer(self) -> Result<BigInt, PyException> {
        use crate::pyops::Num;
        match self {
            Self::Wire(value) => int_call(value),
            Self::Open(Record::String(_)) | Self::Native(Value::String(_)) => int_from_str(&self.text_points().unwrap()),
            _ => match self.number() {
                Some(Num::Int(number)) => Ok(number),
                Some(Num::Float(number)) => int_from_float(number),
                None => Err(PyException::new(
                    "TypeError",
                    format!(
                        "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                        self.type_name(),
                    ),
                )),
            },
        }
    }

    pub(crate) fn plain_integer(self) -> Option<BigInt> {
        match self {
            Self::Native(Value::Number(number)) => number
                .as_i64()
                .map(BigInt::from)
                .or_else(|| number.as_u64().map(BigInt::from)),
            Self::Open(Record::Integer(number)) => number.parse().ok(),
            Self::Wire(value) => value.peel().as_plain_int().cloned(),
            _ => None,
        }
    }

    pub(crate) fn to_record(self) -> CampaignRecord {
        match self {
            Self::Native(value) => CampaignRecord::Native(value.clone()),
            Self::Open(value) => CampaignRecord::Open(value.clone()).into_native_if_lossless(),
            Self::Wire(value) => CampaignRecord::from_wire(value.clone()),
        }
    }

    pub(crate) fn text(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Native(value) => value.as_str().map(Cow::Borrowed),
            Self::Open(value) => value.text()?.as_str().map(Cow::Borrowed),
            Self::Wire(value) => match value.peel() {
                PyValue::Str(text) => text.to_utf8().map(Cow::Owned),
                _ => None,
            },
        }
    }

    pub(crate) fn text_points(self) -> Option<PyStr> {
        match self {
            Self::Native(value) => value.as_str().map(PyStr::new),
            Self::Open(value) => value
                .text()
                .map(|t| PyStr::from_code_points(t.code_points().collect())),
            Self::Wire(value) => match value.peel() {
                PyValue::Str(text) => Some(text.clone()),
                _ => None,
            },
        }
    }

    pub(crate) fn truthy(self) -> bool {
        match self {
            Self::Native(value) => match value {
                Value::Null => false,
                Value::Bool(flag) => *flag,
                Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
                Value::String(text) => !text.is_empty(),
                Value::Array(items) => !items.is_empty(),
                Value::Object(fields) => !fields.is_empty(),
            },
            Self::Open(value) => match value {
                Record::Null => false,
                Record::Bool(flag) => *flag,
                Record::Integer(number) => number != "0",
                Record::Float(number) => *number != 0.0,
                Record::String(text) => text.code_points().next().is_some(),
                Record::Array(items) => !items.is_empty(),
                Record::Object(fields) => !fields.is_empty(),
            },
            Self::Wire(value) => value.is_truthy(),
        }
    }

    pub(crate) fn integer(self) -> Option<i64> {
        match self {
            Self::Native(value) => value.as_i64(),
            Self::Open(Record::Integer(number)) => number.parse().ok(),
            Self::Open(_) => None,
            Self::Wire(value) => match value.peel() {
                PyValue::Int(number) => i64::try_from(number.clone()).ok(),
                _ => None,
            },
        }
    }

    pub(crate) fn integer_or_bool(self) -> Option<i64> {
        self.integer().or_else(|| self.boolean().map(i64::from))
    }

    pub(crate) fn boolean(self) -> Option<bool> {
        match self {
            Self::Native(value) => value.as_bool(),
            Self::Open(Record::Bool(flag)) => Some(*flag),
            Self::Open(_) => None,
            Self::Wire(value) => match value.peel() {
                PyValue::Bool(flag) => Some(*flag),
                _ => None,
            },
        }
    }

    pub(crate) fn is_null(self) -> bool {
        match self {
            Self::Native(value) => value.is_null(),
            Self::Open(value) => matches!(value, Record::Null),
            Self::Wire(value) => matches!(value.peel(), PyValue::None),
        }
    }

    pub(crate) fn items(self) -> impl DoubleEndedIterator<Item = Self> {
        let (native, open, wire) = match self {
            Self::Native(value) => (
                value.as_array().map(Vec::as_slice).unwrap_or_default(),
                &[][..],
                &[][..],
            ),
            Self::Open(value) => (&[][..], value.items().unwrap_or_default(), &[][..]),
            Self::Wire(value) => match value.peel() {
                PyValue::List(items) => (&[][..], &[][..], items.as_slice()),
                _ => (&[][..], &[][..], &[][..]),
            },
        };
        native
            .iter()
            .map(Self::Native)
            .chain(open.iter().map(Self::Open))
            .chain(wire.iter().map(Self::Wire))
    }

    /// JSON arrays yield values, objects yield keys and strings yield characters.
    pub(crate) fn visit_items(
        self,
        mut visit: impl FnMut(CampaignField<'_>) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        match self {
            Self::Native(value) => value
                .items()?
                .iter()
                .try_for_each(|item| visit(CampaignField::Native(item))),
            Self::Open(Record::Array(items)) => {
                items.iter().try_for_each(|item| visit(Self::Open(item)))
            }
            Self::Open(Record::Object(fields)) => fields
                .iter()
                .try_for_each(|(key, _)| visit(CampaignField::Open(&Record::String(key.clone())))),
            Self::Open(Record::String(text)) => text.code_points().try_for_each(|point| {
                visit(CampaignField::Open(&Record::String(
                    Text::from_code_points(vec![point]),
                )))
            }),
            Self::Open(value) => Err(Failure::new(
                "TypeError",
                &format!("'{}' object is not iterable", value.type_name()),
            )),
            Self::Wire(value) => value
                .items()?
                .iter()
                .try_for_each(|item| visit(CampaignField::Wire(item))),
        }
    }

    pub(crate) fn join_text(self, separator: &str) -> Result<PyStr, Failure> {
        match self {
            Self::Native(value @ (Value::Array(_) | Value::Object(_) | Value::String(_))) => {
                let items = value.items()?;
                let mut joined = String::new();
                for (index, item) in items.iter().enumerate() {
                    let text = item.as_str().ok_or_else(|| {
                        crate::pydyn::type_error(&format!(
                            "sequence item {index}: expected str instance, {} found",
                            item.type_name()
                        ))
                    })?;
                    if index > 0 {
                        joined.push_str(separator);
                    }
                    joined.push_str(text);
                }
                Ok(PyStr::new(&joined))
            }
            Self::Native(_) => Err(crate::pydyn::type_error("can only join an iterable")),
            Self::Open(value) => {
                if !matches!(
                    value,
                    Record::Array(_) | Record::Object(_) | Record::String(_)
                ) {
                    return Err(crate::pydyn::type_error("can only join an iterable"));
                }
                let mut joined = PyStr::new("");
                let mut index = 0;
                self.visit_items(|item| {
                    let text = item.text_points().ok_or_else(|| {
                        crate::pydyn::type_error(&format!(
                            "sequence item {index}: expected str instance, {} found",
                            item.type_name()
                        ))
                    })?;
                    if index > 0 {
                        joined.push_str(separator);
                    }
                    joined.push_py(&text);
                    index += 1;
                    Ok(())
                })?;
                Ok(joined)
            }
            Self::Wire(value) => crate::pydyn::join(separator, value),
        }
    }

    pub(crate) fn members(self) -> impl Iterator<Item = (Cow<'a, str>, Self)> {
        let (native, open, wire) = match self {
            Self::Native(value) => (value.as_object(), &[][..], None),
            Self::Open(value) => (None, value.members(), None),
            Self::Wire(value) => match value.peel() {
                PyValue::Dict(fields) => (None, &[][..], Some(fields)),
                _ => (None, &[][..], None),
            },
        };
        native
            .into_iter()
            .flatten()
            .map(|(key, value)| (Cow::Borrowed(key.as_str()), Self::Native(value)))
            .chain(open.iter().map(|(key, value)| {
                (
                    Cow::Borrowed(key.as_str().unwrap_or_default()),
                    Self::Open(value),
                )
            }))
            .chain(wire.into_iter().flat_map(|fields| {
                fields.iter().map(|(key, value)| {
                    (
                        Cow::Owned(key.to_utf8().unwrap_or_default()),
                        Self::Wire(value),
                    )
                })
            }))
    }

    pub(crate) fn to_wire(self) -> PyValue {
        match self {
            Self::Native(value) => PyValue::from(value),
            Self::Open(value) => legacy_json(value),
            Self::Wire(value) => value.clone(),
        }
    }

    pub(crate) fn display(self) -> String {
        match self {
            Self::Native(value) => crate::report_support::display_json(value).to_utf8(),
            Self::Open(value) => value
                .text()
                .map_or_else(|| Some(value.repr()), |t| t.as_str().map(str::to_owned)),
            Self::Wire(value) => value.display_text().to_utf8(),
        }
        .unwrap_or_default()
    }
}

#[derive(Clone, Copy)]
enum JsonKey<'a> {
    Native(&'a str),
    Open(&'a Text<'a>),
}

impl JsonKey<'_> {
    fn code_points(&self) -> impl Iterator<Item = u32> + '_ {
        let (native, open) = match self {
            Self::Native(text) => (*text, None),
            Self::Open(text) => ("", Some(*text)),
        };
        native
            .chars()
            .map(u32::from)
            .chain(open.into_iter().flat_map(Text::code_points))
    }
}
