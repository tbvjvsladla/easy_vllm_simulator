//! Ordered JSON records shared by campaign declarations and benchmark artifacts.
//! Values outside the native JSON domain keep their original wire representation.

use crate::guidellm::Failure;
use crate::pynumber::{
    float_call, float_from_int, float_from_str, int_call, int_from_float, int_from_str, PyException,
};
use crate::pystr::PyStr;
use crate::pyvalue::{DumpError, PyDict, PyValue};
use crate::report_support::{json_text, JsonText, ReportValue};
use agent_runtime_support::repr_text::exact;
use agent_runtime_support::serde_json::{self, Map, Number, Value};
use num_bigint::BigInt;
use std::borrow::Cow;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CampaignRecord {
    Native(Value),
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
        crate::pyjson::loads(text).map(Self::Wire)
    }

    /// A UTF-8 file uses universal newlines before decoding. Wire-decoded
    /// scalars can still use the native representation when the bridge is exact.
    pub(crate) fn parse_file(bytes: &[u8]) -> Result<Self, crate::pyjson::LoadError> {
        let text = crate::pyjson::decode_file_utf8(bytes)?;
        Self::parse(&text).map(Self::into_native_if_lossless)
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
                        Self::Wire(_) => unreachable!("all items are native"),
                    })
                    .collect(),
            ))
        } else {
            Self::Wire(PyValue::List(
                items.into_iter().map(Self::into_wire).collect(),
            ))
        }
    }

    pub(crate) fn from_text(text: PyStr) -> Self {
        match text.to_utf8() {
            Some(text) => Self::Native(Value::String(text)),
            None => Self::Wire(PyValue::Str(text)),
        }
    }

    pub(crate) fn from_integer(number: BigInt) -> Self {
        if let Ok(value) = i64::try_from(&number) {
            Self::Native(value.into())
        } else if let Ok(value) = u64::try_from(&number) {
            Self::Native(value.into())
        } else {
            Self::Wire(PyValue::Int(number))
        }
    }

    pub(crate) fn from_float(number: f64) -> Self {
        match agent_runtime_support::serde_json::Number::from_f64(number) {
            Some(number) => Self::Native(Value::Number(number)),
            None => Self::Wire(PyValue::Float(number)),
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
            native => native,
        }
    }

    pub(crate) fn value(&self) -> CampaignField<'_> {
        match self {
            Self::Native(value) => CampaignField::Native(value),
            Self::Wire(value) => CampaignField::Wire(value),
        }
    }

    pub(crate) fn without_annotations(self) -> Self {
        match self {
            Self::Native(Value::Object(mut fields)) => {
                fields.retain(|key, _| !key.starts_with('_'));
                Self::Native(Value::Object(fields))
            }
            Self::Wire(PyValue::Dict(fields)) => Self::Wire(PyValue::Dict(
                crate::campaign_validator::strip_annotations(&fields),
            )),
            other => other,
        }
    }

    pub(crate) fn set(&mut self, key: &str, value: Value) {
        match self {
            Self::Native(Value::Object(fields)) => {
                fields.insert(key.to_owned(), value);
            }
            Self::Wire(PyValue::Dict(fields)) => fields.set(key, PyValue::from(value)),
            _ => unreachable!("campaign updates require an object"),
        }
    }

    pub(crate) fn set_record(&mut self, key: &str, record: Self) {
        match record {
            Self::Native(value) => self.set(key, value),
            Self::Wire(value) => {
                let mut fields =
                    match std::mem::replace(self, Self::Native(Value::Null)).into_wire() {
                        PyValue::Dict(fields) => fields,
                        _ => unreachable!("record updates require an object"),
                    };
                fields.set(key, value);
                *self = Self::Wire(PyValue::Dict(fields));
            }
        }
    }

    pub(crate) fn set_text_key(&mut self, key: PyStr, record: Self) {
        if let Some(key) = key.to_utf8() {
            self.set_record(&key, record);
            return;
        }
        let mut fields = std::mem::replace(self, Self::Native(Value::Null))
            .into_wire_object()
            .expect("record updates require an object");
        fields.insert(key, record.into_wire());
        *self = Self::Wire(PyValue::Dict(fields));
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
            Self::Wire(value) => value,
        }
    }

    pub(crate) fn dumps_pretty(&self) -> Result<PyStr, DumpError> {
        match self {
            Self::Native(value) => Ok(json_text(value, JsonText::Pretty)),
            Self::Wire(value) => value.dumps_pretty(),
        }
    }

    pub(crate) fn dumps_compact(&self) -> Result<PyStr, DumpError> {
        match self {
            Self::Native(value) => Ok(json_text(value, JsonText::Wire)),
            Self::Wire(value) => value.dumps_unicode(),
        }
    }

    pub(crate) fn dumps_cli_pretty(&self) -> Result<PyStr, DumpError> {
        match self {
            Self::Native(value) => crate::report_support::cli_pretty_json(value),
            Self::Wire(value) => value.dumps_pretty(),
        }
    }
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
    Wire(&'a PyValue),
}

#[derive(Clone, Copy)]
enum MixedEquality {
    PythonNativeFirst,
    PythonWireFirst,
    Declaration,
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
                    Self::Declaration => native.iter().zip(wire.keyed_entries()).all(
                        |((name, value), (other_kind, key, other))| {
                            other_kind.is_none() && key.equals(name) && self.matches(value, other)
                        },
                    ),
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
                    Self::Declaration => &native == wire,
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
            Self::Wire(value) => matches!(value.peel(), PyValue::Dict(_)),
        }
    }

    pub(crate) fn is_array(self) -> bool {
        match self {
            Self::Native(value) => value.is_array(),
            Self::Wire(value) => matches!(value.peel(), PyValue::List(_)),
        }
    }

    pub(crate) fn get(self, key: &str) -> Option<Self> {
        match self {
            Self::Native(value) => value.as_object()?.get(key).map(Self::Native),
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
            Self::Wire(value) => value.checked_field(key).map(|field| field.map(Self::Wire)),
        }
    }

    pub(crate) fn required(self, key: &str) -> Result<Self, Failure> {
        match self {
            Self::Native(value) => value.required(key).map(Self::Native),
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
            (Self::Native(native), Self::Wire(wire)) | (Self::Wire(wire), Self::Native(native)) => {
                MixedEquality::Declaration.matches(native, wire)
            }
        }
    }

    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::Native(value) => ReportValue::type_name(value),
            Self::Wire(value) => value.type_name(),
        }
    }

    pub(crate) fn text_is(self, expected: &str) -> bool {
        match self {
            Self::Native(value) => value.as_str() == Some(expected),
            Self::Wire(value) => crate::pydyn::is_text(value, expected),
        }
    }

    pub(crate) fn display_text(self) -> PyStr {
        match self {
            Self::Native(value) => crate::report_support::display_json(value),
            Self::Wire(value) => value.display_text(),
        }
    }

    pub(crate) fn repr(self) -> String {
        match self {
            Self::Native(Value::String(text)) => exact::repr_str(text),
            Self::Native(value) => crate::report_support::display_json(value)
                .to_utf8()
                .expect("native JSON contains Unicode text"),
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
            Self::Wire(value) => num_of(value),
        }
    }

    pub(crate) fn coerce_float(self) -> Result<f64, PyException> {
        use crate::pyops::Num;
        match self {
            Self::Wire(value) => float_call(value),
            Self::Native(Value::String(text)) => float_from_str(&PyStr::new(text)),
            Self::Native(_) => match self.number() {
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
            Self::Native(Value::String(text)) => int_from_str(&PyStr::new(text)),
            Self::Native(_) => match self.number() {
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
            Self::Wire(value) => value.peel().as_plain_int().cloned(),
            _ => None,
        }
    }

    pub(crate) fn to_record(self) -> CampaignRecord {
        match self {
            Self::Native(value) => CampaignRecord::Native(value.clone()),
            Self::Wire(value) => CampaignRecord::from_wire(value.clone()),
        }
    }

    pub(crate) fn text(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Native(value) => value.as_str().map(Cow::Borrowed),
            Self::Wire(value) => match value.peel() {
                PyValue::Str(text) => text.to_utf8().map(Cow::Owned),
                _ => None,
            },
        }
    }

    pub(crate) fn text_points(self) -> Option<PyStr> {
        match self {
            Self::Native(value) => value.as_str().map(PyStr::new),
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
            Self::Wire(value) => value.is_truthy(),
        }
    }

    pub(crate) fn integer(self) -> Option<i64> {
        match self {
            Self::Native(value) => value.as_i64(),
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
            Self::Wire(value) => match value.peel() {
                PyValue::Bool(flag) => Some(*flag),
                _ => None,
            },
        }
    }

    pub(crate) fn is_null(self) -> bool {
        match self {
            Self::Native(value) => value.is_null(),
            Self::Wire(value) => matches!(value.peel(), PyValue::None),
        }
    }

    pub(crate) fn items(self) -> impl DoubleEndedIterator<Item = Self> {
        let (native, wire) = match self {
            Self::Native(value) => (
                value.as_array().map(Vec::as_slice).unwrap_or_default(),
                &[][..],
            ),
            Self::Wire(value) => match value.peel() {
                PyValue::List(items) => (&[][..], items.as_slice()),
                _ => (&[][..], &[][..]),
            },
        };
        native
            .iter()
            .map(Self::Native)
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
            Self::Wire(value) => crate::pydyn::join(separator, value),
        }
    }

    pub(crate) fn members(self) -> impl Iterator<Item = (Cow<'a, str>, Self)> {
        let (native, wire) = match self {
            Self::Native(value) => (value.as_object(), None),
            Self::Wire(value) => match value.peel() {
                PyValue::Dict(fields) => (None, Some(fields)),
                _ => (None, None),
            },
        };
        native
            .into_iter()
            .flatten()
            .map(|(key, value)| (Cow::Borrowed(key.as_str()), Self::Native(value)))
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
            Self::Wire(value) => value.clone(),
        }
    }

    pub(crate) fn display(self) -> String {
        match self {
            Self::Native(value) => crate::report_support::display_json(value).to_utf8(),
            Self::Wire(value) => value.display_text().to_utf8(),
        }
        .unwrap_or_default()
    }
}
