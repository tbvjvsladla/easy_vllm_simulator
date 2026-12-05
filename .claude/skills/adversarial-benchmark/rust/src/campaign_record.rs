//! Ordered JSON records shared by campaign declarations and benchmark artifacts.
//! Values outside the native JSON domain keep their original wire representation.
use crate::error::ErrorKind;

use crate::guidellm::Failure;
use crate::report_support::{json_text, JsonText, ReportValue};
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::decimal::{
    float_from_code_points, float_from_int, float_from_text, int_from_code_points, int_from_float,
    int_from_text, NumberError,
};
use agent_runtime_support::json::wire::{self, EncodeError, Format, Record, Text};
use agent_runtime_support::repr_text::exact;
use agent_runtime_support::serde_json::{self, Map, Number, Value};
use num_bigint::BigInt;
use std::borrow::Cow;

/// A numeric campaign field keeps integer precision until an operation asks for a float.
#[derive(Clone, Debug)]
pub(crate) enum RecordNumber {
    Int(BigInt),
    Float(f64),
}

impl RecordNumber {
    pub(crate) fn to_f64(&self) -> Result<f64, NumberError> {
        match self {
            Self::Int(value) => float_from_int(value),
            Self::Float(value) => Ok(*value),
        }
    }

    pub(crate) fn order(&self, other: &Self) -> Option<std::cmp::Ordering> {
        use std::cmp::Ordering;
        let int_float = |integer: &BigInt, float: f64| {
            if float.is_nan() {
                return None;
            }
            if float.is_infinite() {
                return Some(if float.is_sign_positive() {
                    Ordering::Less
                } else {
                    Ordering::Greater
                });
            }
            let truncated = int_from_float(float).expect("finite float");
            Some(integer.cmp(&truncated).then_with(|| {
                0.0_f64
                    .partial_cmp(&float.fract())
                    .expect("finite fraction")
            }))
        };
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => Some(a.cmp(b)),
            (Self::Float(a), Self::Float(b)) => a.partial_cmp(b),
            (Self::Int(a), Self::Float(b)) => int_float(a, *b),
            (Self::Float(a), Self::Int(b)) => int_float(b, *a).map(Ordering::reverse),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CampaignRecord {
    Native(Value),
    Open(Record),
}

impl role_contract::scan_node::GateReportValue for CampaignRecord {
    type Object = Self;
    const NULL: Self = CampaignRecord::NULL;

    fn flag(value: bool) -> Self {
        Self::Native(value.into())
    }
    fn literal(value: &str) -> Self {
        Self::Native(value.into())
    }
    fn wire_text(value: agent_runtime_support::json::wire::Text<'_>) -> Self {
        Self::from_text(value.into_owned())
    }
    fn number(value: f64) -> Self {
        Self::from_float(value)
    }
    fn integer(value: BigInt) -> Self {
        Self::from_integer(value)
    }
    fn list(values: Vec<Self>) -> Self {
        Self::array(values)
    }
    fn record(entries: Vec<(&'static str, Self)>) -> Self {
        let mut record = Self::object();
        for (key, value) in entries {
            record.set_record(key, value);
        }
        record
    }
    fn object(entries: Vec<(&'static str, Self)>) -> Self::Object {
        Self::record(entries)
    }
}

impl CampaignRecord {
    pub(crate) const NULL: Self = Self::Native(Value::Null);

    pub(crate) fn parse(text: &str) -> Result<Self, wire::Error> {
        if numbers_fit_native(text) {
            if let Ok(value) = serde_json::from_str(text) {
                return Ok(Self::Native(value));
            }
        }
        wire::from_str(text).map(|document| Self::Open(Record::decode(document.root())))
    }

    /// A UTF-8 file uses universal newlines before decoding. Wire-decoded
    /// scalars can still use ordinary JSON when projection is lossless.
    pub(crate) fn parse_file(bytes: &[u8]) -> Result<Self, wire::Error> {
        let text = agent_runtime_support::encoding::decode_file_utf8(bytes)
            .map_err(wire::Error::Encoding)?;
        Self::parse(&text).map(Self::into_native_if_lossless)
    }

    pub(crate) fn parse_open_line(text: &Text<'_>, trim: bool) -> Result<Self, wire::Error> {
        if !trim {
            return wire::from_code_points(text.code_points(), false).map(Self::Open);
        }
        let space = |point| char::from_u32(point).is_some_and(char::is_whitespace);
        let points: Vec<_> = text
            .code_points()
            .skip_while(|&point| space(point))
            .collect();
        let end = points
            .iter()
            .rposition(|&point| !space(point))
            .map_or(0, |at| at + 1);
        wire::from_code_points(points[..end].iter().copied(), false).map(Self::Open)
    }

    pub(crate) fn parse_stdin(bytes: &[u8]) -> Result<Self, wire::Error> {
        match std::str::from_utf8(bytes) {
            Ok(text) => Self::parse(text).map(Self::into_native_if_lossless),
            Err(_) => {
                wire::from_stdin(bytes).map(|document| Self::Open(Record::decode(document.root())))
            }
        }
    }

    pub(crate) fn load_path(path: &std::path::Path) -> Result<Option<Self>, Failure> {
        let Some(bytes) = crate::pyfs::native::read_optional_json_bytes(path) else {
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
        } else {
            Self::Open(Record::Array(
                items.into_iter().map(Self::into_open).collect(),
            ))
        }
    }

    pub(crate) fn from_text(text: impl Into<WireText>) -> Self {
        let text = text.into();
        if text.as_str().is_some() {
            Self::Native(Value::String(text.into_utf8().expect("checked UTF-8")))
        } else {
            Self::Open(Record::String(text))
        }
    }

    pub(crate) fn from_path(path: &std::path::Path) -> Self {
        Self::Open(record_path(path)).into_native_if_lossless()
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

    pub(crate) fn into_native_if_lossless(self) -> Self {
        match self {
            Self::Open(value) => value.project().map_or(Self::Open(value), Self::Native),
            native => native,
        }
    }

    pub(crate) fn value(&self) -> CampaignField<'_> {
        match self {
            Self::Native(value) => CampaignField::Native(value),
            Self::Open(value) => CampaignField::Open(value),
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

    pub(crate) fn set_text_key(&mut self, key: WireText, record: Self) {
        if let Some(key) = key.to_utf8() {
            self.set_record(&key, record);
        } else {
            self.set_key(Text::from_code_points(key.code_points().collect()), record);
        }
    }

    fn set_key(&mut self, key: Text<'static>, record: Self) {
        let previous = std::mem::replace(self, Self::NULL);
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

    pub(crate) fn into_open(self) -> Record {
        match self {
            Self::Native(value) => value.into(),
            Self::Open(value) => value,
        }
    }

    pub(crate) fn dumps_ascii(&self) -> Result<String, EncodeError> {
        match self {
            Self::Native(value) => Ok(json_text(value, JsonText::AsciiWire)),
            Self::Open(value) => Ok(Self::open_ascii(value, false)?
                .to_utf8()
                .expect("ASCII JSON")),
        }
    }

    pub(crate) fn dumps_pretty(&self) -> Result<WireText, EncodeError> {
        match self {
            Self::Native(value) => Ok(json_text(value, JsonText::Pretty).into()),
            Self::Open(value) => dump_open(value, Some(2), false, false),
        }
    }

    pub(crate) fn dumps_compact(&self) -> Result<WireText, EncodeError> {
        match self {
            Self::Native(value) => Ok(json_text(value, JsonText::Wire).into()),
            Self::Open(value) => dump_open(value, None, false, false),
        }
    }

    pub(crate) fn dumps_cli_pretty(&self) -> Result<WireText, EncodeError> {
        match self {
            Self::Native(value) => crate::report_support::cli_pretty_json(value).map(Into::into),
            Self::Open(value) => dump_open(value, Some(2), false, false),
        }
    }

    pub(crate) fn open_ascii(value: &Record, tight: bool) -> Result<WireText, EncodeError> {
        if tight {
            dump_open(value, None, true, true)
        } else {
            value.encode_text(Format::Ascii)
        }
    }
}

pub(crate) fn dump_open(
    value: &Record,
    indent: Option<usize>,
    ascii: bool,
    tight: bool,
) -> Result<WireText, EncodeError> {
    struct Layout {
        width: Option<usize>,
        ascii: bool,
        tight: bool,
    }
    impl Layout {
        fn string(&self, out: &mut WireText, text: &Text<'_>) {
            WireText::from_code_points(text.code_points().collect()).write_json(out, self.ascii);
        }

        fn indent(&self, out: &mut WireText, depth: usize) {
            if let Some(width) = self.width {
                out.push_str("\n");
                out.push_str(&" ".repeat(width * depth));
            }
        }

        fn separator(&self, out: &mut WireText, index: usize, depth: usize) {
            if index > 0 {
                out.push_str(if self.width.is_some() || self.tight {
                    ","
                } else {
                    ", "
                });
            }
            self.indent(out, depth);
        }

        fn write(
            &self,
            value: &Record,
            out: &mut WireText,
            depth: usize,
        ) -> Result<(), EncodeError> {
            let pretty = self.width.is_some();
            match value {
                Record::Null => out.push_str("null"),
                Record::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
                Record::Integer(number) => {
                    if number.trim_start_matches('-').len()
                        > agent_runtime_support::decimal::MAX_INT_DIGITS
                    {
                        return Err(EncodeError::IntegerTooLong);
                    }
                    out.push_str(number);
                }
                Record::Float(number) => {
                    if pretty && depth >= 995 {
                        return Err(EncodeError::TooDeep);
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
                        return Err(EncodeError::TooDeep);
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
                        return Err(EncodeError::TooDeep);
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

    let mut out = WireText::default();
    Layout {
        width: indent,
        ascii,
        tight,
    }
    .write(value, &mut out, 0)?;
    Ok(out)
}

pub(crate) fn record_encode_failure(error: EncodeError) -> Failure {
    match error {
        EncodeError::IntegerTooLong => Failure::builtin(ErrorKind::ValueError,
            &format!(
                "Exceeds the limit ({} digits) for integer string conversion; use sys.set_int_max_str_digits() to increase the limit",
                agent_runtime_support::decimal::MAX_INT_DIGITS,
            ),
        ),
        EncodeError::TooDeep => Failure::builtin(ErrorKind::RecursionError, "maximum recursion depth exceeded"),
    }
}

pub(crate) fn encode_error_text(error: EncodeError) -> String {
    record_encode_failure(error).line()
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
}

fn type_error(message: &str) -> Failure {
    Failure::builtin(ErrorKind::TypeError, message)
}

impl<'a> CampaignField<'a> {
    pub(crate) const NULL: Self = Self::Native(&Value::Null);

    pub(crate) fn is_object(self) -> bool {
        match self {
            Self::Native(value) => value.is_object(),
            Self::Open(value) => matches!(value, Record::Object(_)),
        }
    }

    pub(crate) fn is_array(self) -> bool {
        match self {
            Self::Native(value) => value.is_array(),
            Self::Open(value) => matches!(value, Record::Array(_)),
        }
    }

    pub(crate) fn length(self) -> Option<usize> {
        match self {
            Self::Native(value) => value.length(),
            Self::Open(Record::String(text)) => Some(text.code_points().count()),
            Self::Open(Record::Array(items)) => Some(items.len()),
            Self::Open(Record::Object(fields)) => Some(fields.len()),
            Self::Open(_) => None,
        }
    }

    pub(crate) fn dumps_compact(self) -> Result<WireText, EncodeError> {
        match self {
            Self::Native(value) => Ok(json_text(value, JsonText::Wire).into()),
            Self::Open(value) => dump_open(value, None, false, false),
        }
    }

    pub(crate) fn get(self, key: &str) -> Option<Self> {
        match self {
            Self::Native(value) => value.as_object()?.get(key).map(Self::Native),
            Self::Open(value) => value.get(key).map(Self::Open),
        }
    }

    pub(crate) fn checked_get(self, key: &str) -> Result<Option<Self>, Failure> {
        match self {
            Self::Native(value) => value
                .checked_field(key)
                .map(|field| field.map(Self::Native)),
            Self::Open(value @ Record::Object(_)) => Ok(value.get(key).map(Self::Open)),
            Self::Open(value) => Err(Failure::builtin(
                ErrorKind::AttributeError,
                &format!("'{}' object has no attribute 'get'", value.type_name()),
            )),
        }
    }

    pub(crate) fn required(self, key: &str) -> Result<Self, Failure> {
        match self {
            Self::Native(value) => value.required(key).map(Self::Native),
            Self::Open(value) => value.required(key).map(Self::Open),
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
            _ => self.same_json(other, false, false),
        }
    }

    /// Compare decoded configuration fields, where each literal NaN denotes the same constant.
    pub(crate) fn same_decoded_json(self, other: Self) -> bool {
        self.same_json(other, false, true)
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
            _ => self.same_json(other, true, false),
        }
    }

    fn same_json(self, other: Self, ordered: bool, shared_nan_literal: bool) -> bool {
        if self.is_array() && other.is_array() {
            return self.items().count() == other.items().count()
                && self
                    .items()
                    .zip(other.items())
                    .all(|(a, b)| a.same_json(b, ordered, shared_nan_literal));
        }
        if self.is_object() && other.is_object() {
            let left = || self.json_members();
            let right = || other.json_members();
            if left().count() != right().count() {
                return false;
            }
            let keys_equal = |a: JsonKey<'_>, b: JsonKey<'_>| a.code_points().eq(b.code_points());
            return if ordered {
                left().zip(right()).all(|((a, v), (b, w))| {
                    keys_equal(a, b) && v.same_json(w, true, shared_nan_literal)
                })
            } else {
                left().all(|(a, v)| {
                    right()
                        .find(|(b, _)| keys_equal(a, *b))
                        .is_some_and(|(_, w)| v.same_json(w, false, shared_nan_literal))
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
            (Some(RecordNumber::Int(a)), Some(RecordNumber::Int(b))) => a == b,
            (Some(RecordNumber::Float(a)), Some(RecordNumber::Float(b))) => {
                a == b || (shared_nan_literal && a.is_nan() && b.is_nan())
            }
            (Some(RecordNumber::Int(n)), Some(RecordNumber::Float(f)))
            | (Some(RecordNumber::Float(f)), Some(RecordNumber::Int(n))) => {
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
        }
    }

    pub(crate) fn text_is(self, expected: &str) -> bool {
        match self {
            Self::Native(value) => value.as_str() == Some(expected),
            Self::Open(value) => value.text().and_then(Text::as_str) == Some(expected),
        }
    }

    pub(crate) fn display_text(self) -> String {
        match self {
            Self::Native(value) => crate::report_support::display_json(value),
            Self::Open(value) => value
                .text()
                .map_or_else(|| value.repr(), ToString::to_string),
        }
    }

    pub(crate) fn repr(self) -> String {
        match self {
            Self::Native(Value::String(text)) => exact::repr_str(text),
            Self::Native(value) => crate::report_support::display_json(value),
            Self::Open(value) => value.repr(),
        }
    }

    /// The exact integer or float used by the legacy arithmetic contracts.
    pub(crate) fn number(self) -> Option<RecordNumber> {
        match self {
            Self::Native(Value::Bool(value)) => Some(RecordNumber::Int(u8::from(*value).into())),
            Self::Native(Value::Number(value)) => {
                if let Some(value) = value.as_i64() {
                    Some(RecordNumber::Int(value.into()))
                } else if let Some(value) = value.as_u64() {
                    Some(RecordNumber::Int(value.into()))
                } else {
                    value.as_f64().map(RecordNumber::Float)
                }
            }
            Self::Native(_) => None,
            Self::Open(Record::Bool(flag)) => Some(RecordNumber::Int(u8::from(*flag).into())),
            Self::Open(Record::Integer(number)) => number.parse().ok().map(RecordNumber::Int),
            Self::Open(Record::Float(number)) => Some(RecordNumber::Float(*number)),
            Self::Open(_) => None,
        }
    }

    pub(crate) fn coerce_float(self) -> Result<f64, NumberError> {
        match self {
            Self::Native(Value::String(text)) => float_from_text(text),
            Self::Open(Record::String(text)) => float_from_code_points(text.code_points()),
            _ => match self.number() {
                Some(RecordNumber::Int(number)) => float_from_int(&number),
                Some(RecordNumber::Float(number)) => Ok(number),
                None => Err(NumberError::new(
                    "TypeError",
                    format!(
                        "float() argument must be a string or a real number, not '{}'",
                        self.type_name(),
                    ),
                )),
            },
        }
    }

    pub(crate) fn coerce_integer(self) -> Result<BigInt, NumberError> {
        match self {

            Self::Native(Value::String(text)) => int_from_text(text),
            Self::Open(Record::String(text)) => int_from_code_points(text.code_points()),
            _ => match self.number() {
                Some(RecordNumber::Int(number)) => Ok(number),
                Some(RecordNumber::Float(number)) => int_from_float(number),
                None => Err(NumberError::new(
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

            _ => None,
        }
    }

    pub(crate) fn to_record(self) -> CampaignRecord {
        match self {
            Self::Native(value) => CampaignRecord::Native(value.clone()),
            Self::Open(value) => CampaignRecord::Open(value.clone()).into_native_if_lossless(),
        }
    }

    pub(crate) fn text(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Native(value) => value.as_str().map(Cow::Borrowed),
            Self::Open(value) => value.text()?.as_str().map(Cow::Borrowed),
        }
    }

    /// Decode a path field at the open JSON boundary, preserving filesystem bytes.
    pub(crate) fn path(self) -> Result<std::path::PathBuf, Failure> {
        use std::os::unix::ffi::OsStringExt;
        match self {
            Self::Native(Value::String(text)) => Ok(text.into()),
            Self::Open(Record::String(text)) => text
                .to_os_bytes()
                .map(|bytes| std::ffi::OsString::from_vec(bytes.into_owned()).into())
                .map_err(|error| {
                    Failure::Builtin(ErrorKind::UnicodeEncodeError, error.to_string())
                }),
            other => Err(type_error(&format!(
                "expected str, bytes or os.PathLike object, not {}",
                other.type_name()
            ))),
        }
    }

    pub(crate) fn text_points(self) -> Option<WireText> {
        match self {
            Self::Native(value) => value.as_str().map(wire_text),
            Self::Open(value) => value.text().cloned(),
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
        }
    }

    pub(crate) fn integer(self) -> Option<i64> {
        match self {
            Self::Native(value) => value.as_i64(),
            Self::Open(Record::Integer(number)) => number.parse().ok(),
            Self::Open(_) => None,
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
        }
    }

    pub(crate) fn is_null(self) -> bool {
        match self {
            Self::Native(value) => value.is_null(),
            Self::Open(value) => matches!(value, Record::Null),
        }
    }

    pub(crate) fn items(self) -> impl DoubleEndedIterator<Item = Self> {
        let (native, open) = match self {
            Self::Native(value) => (
                value.as_array().map(Vec::as_slice).unwrap_or_default(),
                &[][..],
            ),
            Self::Open(value) => (&[][..], value.items().unwrap_or_default()),
        };
        native
            .iter()
            .map(Self::Native)
            .chain(open.iter().map(Self::Open))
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
            Self::Open(value) => Err(Failure::builtin(
                ErrorKind::TypeError,
                &format!("'{}' object is not iterable", value.type_name()),
            )),
        }
    }

    pub(crate) fn join_text(self, separator: &str) -> Result<WireText, Failure> {
        match self {
            Self::Native(value @ (Value::Array(_) | Value::Object(_) | Value::String(_))) => {
                let items = value.items()?;
                let mut joined = String::new();
                for (index, item) in items.iter().enumerate() {
                    let text = item.as_str().ok_or_else(|| {
                        type_error(&format!(
                            "sequence item {index}: expected str instance, {} found",
                            item.type_name()
                        ))
                    })?;
                    if index > 0 {
                        joined.push_str(separator);
                    }
                    joined.push_str(text);
                }
                Ok(wire_text(&joined))
            }
            Self::Native(_) => Err(type_error("can only join an iterable")),
            Self::Open(value) => {
                if !matches!(
                    value,
                    Record::Array(_) | Record::Object(_) | Record::String(_)
                ) {
                    return Err(type_error("can only join an iterable"));
                }
                let mut joined = wire_text("");
                let mut index = 0;
                self.visit_items(|item| {
                    let text = item.text_points().ok_or_else(|| {
                        type_error(&format!(
                            "sequence item {index}: expected str instance, {} found",
                            item.type_name()
                        ))
                    })?;
                    if index > 0 {
                        joined.push_str(separator);
                    }
                    joined.push_text(&text);
                    index += 1;
                    Ok(())
                })?;
                Ok(joined)
            }
        }
    }

    pub(crate) fn members(self) -> impl Iterator<Item = (Cow<'a, str>, Self)> {
        let (native, open) = match self {
            Self::Native(value) => (value.as_object(), &[][..]),
            Self::Open(value) => (None, value.members()),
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
    }

    pub(crate) fn display(self) -> String {
        match self {
            Self::Native(value) => Some(crate::report_support::display_json(value)),
            Self::Open(value) => value
                .text()
                .map_or_else(|| Some(value.repr()), |t| t.as_str().map(str::to_owned)),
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

/// A native text field retaining the original code points.
pub fn record_points(text: WireText) -> Record {
    Record::String(text)
}

/// A native text field from a Rust string.
pub fn record_text(text: &str) -> Record {
    Record::String(text.to_owned().into())
}

/// A filesystem path carried through an open JSON record.
pub fn record_path(path: &std::path::Path) -> Record {
    Record::String(Text::from_os_bytes(path.as_os_str().as_encoded_bytes()).into_owned())
}

/// Decode argv from the JSON API, leaving path bytes to the OS parser.
pub(crate) fn record_argv(value: &Record) -> Result<Vec<std::ffi::OsString>, Failure> {
    use std::os::unix::ffi::OsStringExt;
    match value {
        Record::Null => Ok(Vec::new()),
        Record::Array(items) => items
            .iter()
            .map(|item| match item {
                Record::String(text) => text
                    .to_os_bytes()
                    .map(|bytes| std::ffi::OsString::from_vec(bytes.into_owned()))
                    .map_err(|_| {
                        Failure::builtin(
                            ErrorKind::ArgumentError,
                            "argument is not valid UTF-8 or a filesystem path",
                        )
                    }),
                other => Err(type_error(&format!(
                    "argument of type '{}' is not iterable",
                    other.type_name()
                ))),
            })
            .collect(),
        other => Err(type_error(&format!(
            "'{}' object is not iterable",
            other.type_name()
        ))),
    }
}

/// A native integer field with its exact decimal spelling.
pub fn record_int(number: impl ToString) -> Record {
    Record::Integer(number.to_string())
}

pub(crate) fn field_mut<'a>(record: &'a mut Record, key: &str) -> Option<&'a mut Record> {
    let Record::Object(fields) = record else {
        return None;
    };
    fields
        .iter_mut()
        .find(|(name, _)| name.as_str() == Some(key))
        .map(|(_, value)| value)
}

pub(crate) fn set_field(record: &mut Record, key: Text<'static>, value: Record) {
    let Record::Object(fields) = record else {
        unreachable!("field assignment requires an object")
    };
    if let Some((_, current)) = fields
        .iter_mut()
        .find(|(name, _)| name.code_points().eq(key.code_points()))
    {
        *current = value;
    } else {
        fields.push((key, value));
    }
}
