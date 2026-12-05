//! Python's dynamic-typing operations that the model scripts apply to JSON they do not control, beyond what [`crate::pyexpr`]
//! already provides: floor division across `bool`/`int`/`float`, the value of an `or` chain, `dict` keys of any hashable type
//! with Python's equality, a warnings list that may not be a list, and `round()`/true division of integers.

use crate::error::{Error, ErrorKind};
use crate::model_files::ModelValue;
use crate::pyexpr::{exception, Res};
use agent_runtime_support::decimal::{float_from_int, int_from_float};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::serde_json::{Map, Value};
use num_bigint::BigInt;
use num_traits::{Signed, Zero};
use std::sync::{Arc, OnceLock};

pub(crate) fn json_integer(value: &Value) -> Option<BigInt> {
    value
        .as_u64()
        .map(BigInt::from)
        .or_else(|| value.as_i64().map(BigInt::from))
}

pub(crate) fn json_int(number: &BigInt) -> Res<Value> {
    if let Ok(signed) = i64::try_from(number) {
        return Ok(Value::from(signed));
    }
    if let Ok(unsigned) = u64::try_from(number) {
        return Ok(Value::from(unsigned));
    }
    Err(Error::new(
        ErrorKind::Overflow,
        "integer outside native JSON range",
    ))
}

pub(crate) fn json_float(number: f64) -> Res<Value> {
    agent_runtime_support::serde_json::Number::from_f64(number)
        .map(Value::Number)
        .ok_or_else(|| Error::new(ErrorKind::Value, "nonfinite JSON number"))
}

pub(crate) fn json_member<'a>(value: &'a Value, key: &str) -> Res<&'a Value> {
    Ok(json_mapping(value)?.get(key).unwrap_or(&Value::Null))
}

pub(crate) fn json_to_float(value: &Value) -> Res<f64> {
    match value {
        Value::Number(number) => Ok(number.as_f64().expect("a JSON number")),
        Value::Bool(flag) => Ok(f64::from(u8::from(*flag))),
        Value::String(text) => agent_runtime_support::decimal::float_from_points(
            &Text::from(text.to_string())
                .code_points()
                .collect::<Vec<_>>(),
        )
        .map_err(exception),
        other => Err(Error::new(
            ErrorKind::Type,
            format!(
                "float() argument must be a string or a real number, not '{}'",
                json_type_name(other),
            ),
        )),
    }
}

pub(crate) fn json_text(text: &Text<'static>) -> Res<String> {
    text.as_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::new(ErrorKind::TextEncode, "JSON text contains a lone surrogate"))
}

pub(crate) fn json_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

pub(crate) fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(number) if number.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

pub(crate) fn json_mapping(value: &Value) -> Res<&Map<String, Value>> {
    value.as_object().ok_or_else(|| {
        Error::new(
            ErrorKind::Attribute,
            format!("'{}' object has no attribute 'get'", json_type_name(value)),
        )
    })
}

/// `Text<'static>` from text.
pub fn s(text: &str) -> Text<'static> {
    Text::from(text.to_string())
}

/// The text of a message assembled from parts (`%s` of a value is its `str()`).
pub struct Message(Text<'static>);

impl Message {
    pub fn new() -> Self {
        Message(Text::default())
    }

    pub fn lit(mut self, text: &str) -> Self {
        self.0.push_str(text);
        self
    }

    /// `%s` / `{value}`.
    pub(crate) fn record(self, value: &Record) -> Self {
        self.text(&crate::operation_record::display(value))
    }

    pub(crate) fn field(self, value: crate::model_files::ModelValue<'_>) -> Self {
        self.text(&value.display_text())
    }

    pub fn text(mut self, text: &Text<'static>) -> Self {
        self.0.push_text(text);
        self
    }

    /// `%d` of an integer.
    pub fn int(mut self, number: &BigInt) -> Self {
        self.0.push_str(&number.to_string());
        self
    }

    pub fn count(self, number: usize) -> Self {
        self.int(&BigInt::from(number))
    }

    /// `%s` of a float.
    pub fn float(mut self, number: f64) -> Self {
        self.0
            .push_str(&agent_runtime_support::repr_text::exact::float_repr(number));
        self
    }

    pub fn done(self) -> Text<'static> {
        self.0
    }
}

impl Default for Message {
    fn default() -> Self {
        Self::new()
    }
}

/// `warnings.append(text)` on something that was given as the warnings list. A value that is not a list has no `append`,
/// and that is only found out when the first warning is written.
pub enum Warnings<'a> {
    RecordList(&'a mut Vec<Record>),
    NotAList(&'static str),
}

impl<'a> Warnings<'a> {
    /// The sink for a supplied argument (a list is written to in place, anything else fails when written to).
    pub(crate) fn from_record(value: &'a mut Record) -> Self {
        match value {
            Record::Array(items) => Self::RecordList(items),
            other => Self::NotAList(other.type_name()),
        }
    }

    pub fn push(&mut self, text: Text<'static>) -> Res<()> {
        match self {
            Warnings::RecordList(items) => {
                items.push(Record::String(crate::operation_record::text(&text)));
                Ok(())
            }
            Warnings::NotAList(type_name) => Err(Error::new(
                ErrorKind::Attribute,
                format!("'{type_name}' object has no attribute 'append'"),
            )),
        }
    }
}

/// Whether the exception is an `OSError` (any subclass) or a `ValueError` (any subclass: `UnicodeDecodeError`,
/// `JSONDecodeError`) or a `struct.error`: what the model scripts' handlers name.
pub fn is_os_value_or_struct_error(kind: ErrorKind) -> bool {
    is_os_error(kind) || is_value_error(kind) || kind == ErrorKind::BinaryLayout
}

pub fn is_os_error(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::Io
            | ErrorKind::FileNotFound
            | ErrorKind::PermissionDenied
            | ErrorKind::IsDirectory
            | ErrorKind::NotDirectory
            | ErrorKind::FileExists
            | ErrorKind::Interrupted
            | ErrorKind::ChildProcess
            | ErrorKind::ProcessLookup
            | ErrorKind::BrokenPipe
            | ErrorKind::WouldBlock
            | ErrorKind::ConnectionAborted
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionRefused
            | ErrorKind::Timeout
    )
}

pub fn is_value_error(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::Value | ErrorKind::TextDecode | ErrorKind::TextEncode | ErrorKind::JsonDecode
    )
}

/// `except (TypeError, ValueError)`.
pub fn is_type_or_value_error(kind: ErrorKind) -> bool {
    kind == ErrorKind::Type || is_value_error(kind)
}

/// CPython's `float_floor_div` of two doubles.
fn float_floor_div(numerator: f64, denominator: f64) -> Res<f64> {
    if denominator == 0.0 {
        return Err(Error::new(
            ErrorKind::DivisionByZero,
            "float floor division by zero",
        ));
    }
    let modulus = numerator % denominator;
    let mut quotient = (numerator - modulus) / denominator;
    if modulus != 0.0 && (denominator < 0.0) != (modulus < 0.0) {
        quotient -= 1.0;
    }
    let floored = if quotient != 0.0 {
        let floor = quotient.floor();
        if quotient - floor > 0.5 {
            floor + 1.0
        } else {
            floor
        }
    } else {
        (0.0f64).copysign(numerator / denominator)
    };
    Ok(floored)
}

pub(crate) fn floor_div_fields(
    left: crate::model_files::ModelValue<'_>,
    right: crate::model_files::ModelValue<'_>,
) -> Res<crate::model_files::ModelJson> {
    use crate::model_files::ModelJson;
    use agent_runtime_support::json::wire::Record;

    if let (Some(a), Some(b)) = (left.integer(), right.integer()) {
        return int_floor_div(&a, &b).map(ModelJson::from_integer);
    }
    if (left.floating().is_some() || left.integer().is_some())
        && (right.floating().is_some() || right.integer().is_some())
    {
        let number = float_floor_div(left.float()?, right.float()?)?;
        return Ok(
            match agent_runtime_support::serde_json::Number::from_f64(number) {
                Some(number) => ModelJson::Native(Value::Number(number)),
                None => ModelJson::Wire(Record::Float(number)),
            },
        );
    }
    Err(Error::new(
        ErrorKind::Type,
        format!(
            "unsupported operand type(s) for //: '{}' and '{}'",
            left.type_name(),
            right.type_name()
        ),
    ))
}

/// `a // b` for two integers (floor division: the quotient rounds toward minus infinity).
pub fn int_floor_div(a: &BigInt, b: &BigInt) -> Res<BigInt> {
    if b.is_zero() {
        return Err(Error::new(
            ErrorKind::DivisionByZero,
            "integer division or modulo by zero",
        ));
    }
    let quotient = a / b;
    let remainder = a % b;
    Ok(
        if !remainder.is_zero() && (remainder.is_negative() != b.is_negative()) {
            quotient - 1
        } else {
            quotient
        },
    )
}

/// `round(number)` of a double: half to even, as an integer (`OverflowError`/`ValueError` for infinity/NaN).
pub fn round_to_int(number: f64) -> Res<BigInt> {
    int_from_float(number.round_ties_even()).map_err(exception)
}

/// `native / divisor` for an integer and a double (`float(native)` first, so a huge integer is an `OverflowError`).
pub fn int_over_float(native: &BigInt, divisor: f64) -> Res<f64> {
    let numerator = float_from_int(native).map_err(exception)?;
    if divisor == 0.0 {
        return Err(Error::new(
            ErrorKind::DivisionByZero,
            "float division by zero",
        ));
    }
    Ok(numerator / divisor)
}

/// `a / b` for two integers: Python's integer true division (one correct rounding of the exact quotient).
pub fn int_over_int(a: &BigInt, b: &BigInt) -> Res<f64> {
    agent_runtime_support::decimal::int_true_divide(a, b).map_err(exception)
}

/// An insertion-ordered mapping keyed by any hashable Python value, with Python's equality (`1`, `1.0` and `True` are one
/// key; the first spelling stays). Lookup is linear: the maps here hold a handful of dtypes.
pub(crate) struct KeyMap<V, K = ModelKey> {
    entries: Vec<(K, V)>,
}

impl<V, K> KeyMap<V, K> {
    pub fn new() -> Self {
        KeyMap {
            entries: Vec::new(),
        }
    }

    fn entry_matching(
        &mut self,
        key: &K,
        same: impl Fn(&K, &K) -> bool,
        make: impl FnOnce() -> V,
    ) -> &mut V
    where
        K: Clone,
    {
        let at = self.entries.iter().position(|(held, _)| same(held, key));
        let at = match at {
            Some(at) => at,
            None => {
                self.entries.push((key.clone(), make()));
                self.entries.len() - 1
            }
        };
        &mut self.entries[at].1
    }

    pub fn iter(&self) -> impl Iterator<Item = &(K, V)> {
        self.entries.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl<V> KeyMap<V, ModelKey> {
    pub(crate) fn entry_model(&mut self, key: &ModelKey, make: impl FnOnce() -> V) -> &mut V {
        self.entry_matching(key, |left, right| left.identity == right.identity, make)
    }
}

impl<V, K> Default for KeyMap<V, K> {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone)]
enum ModelKeyIdentity {
    Text(Text<'static>),
    Null,
    Integer(BigInt),
    Float(u64),
    Nan(Arc<()>),
}

impl PartialEq for ModelKeyIdentity {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(left), Self::Text(right)) => left == right,
            (Self::Null, Self::Null) => true,
            (Self::Integer(left), Self::Integer(right)) => left == right,
            (Self::Float(left), Self::Float(right)) => left == right,
            (Self::Nan(left), Self::Nan(right)) => Arc::ptr_eq(left, right),
            _ => false,
        }
    }
}

/// A key from an open model JSON document, with the first key's spelling
/// retained when equal numeric types share a counter.
#[derive(Clone)]
pub(crate) struct ModelKey {
    identity: ModelKeyIdentity,
    repr: String,
}

impl ModelKey {
    pub(crate) fn from_open_json(value: ModelValue<'_>) -> Res<Self> {
        use ModelKeyIdentity::*;
        let identity = if let Some(text) = value.text() {
            return Ok(Self {
                identity: Text(agent_runtime_support::json::wire::Text::from(text)),
                repr: String::new(),
            });
        } else if value.is_null() {
            Null
        } else if let Some(integer) = value.integer() {
            Integer(integer)
        } else if let Some(number) = value.floating() {
            if number.is_nan() {
                // Open JSON loads share one object for the literal, including
                // across shards. Equality is by allocation, as in tagged wire.
                static JSON_NAN: OnceLock<Arc<()>> = OnceLock::new();
                Nan(Arc::clone(JSON_NAN.get_or_init(|| Arc::new(()))))
            } else if number.is_finite() && number.fract() == 0.0 {
                Integer(
                    int_from_float(number).expect("a finite integral float has an exact integer"),
                )
            } else {
                Float(number.to_bits())
            }
        } else {
            return Err(Error::new(
                ErrorKind::Type,
                format!("unhashable type: '{}'", value.type_name()),
            ));
        };
        let repr = value
            .display_text()
            .as_str()
            .map(str::to_owned)
            .expect("numeric and null keys are ASCII");
        Ok(Self { identity, repr })
    }

    pub(crate) fn text(&self) -> Option<&Text<'static>> {
        match &self.identity {
            ModelKeyIdentity::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn same_key(&self, other: &Self) -> bool {
        self.identity == other.identity
    }

    pub(crate) fn repr(&self) -> String {
        self.text().map_or_else(|| self.repr.clone(), Text::repr)
    }

    pub(crate) fn json_key(&self) -> agent_runtime_support::json::wire::Text<'static> {
        if let Some(text) = self.text() {
            return crate::operation_record::text(text);
        }
        match self.repr.as_str() {
            "None" => "null",
            "True" => "true",
            "False" => "false",
            "inf" => "Infinity",
            "-inf" => "-Infinity",
            "nan" => "NaN",
            other => other,
        }
        .to_owned()
        .into()
    }
}

/// `str` sort order of two texts (code point order, as Python compares strings).
pub fn compare_text(a: &Text<'static>, b: &Text<'static>) -> std::cmp::Ordering {
    if let (Some(a), Some(b)) = (a.as_str(), b.as_str()) {
        return a.cmp(b);
    }
    a.code_points().cmp(b.code_points())
}

/// `value[:-n]` / `rstrip` helpers on `Text<'static>`.
pub fn rstrip_slashes(text: &Text<'static>) -> Text<'static> {
    if let Some(text) = text.as_str() {
        return text.trim_end_matches('/').to_owned().into();
    }
    let slash = u32::from('/');
    let mut points = text.code_points().collect::<Vec<_>>();
    while points.last() == Some(&slash) {
        points.pop();
    }
    Text::from_code_points(points)
}

/// `text.lstrip("/")`.
pub fn lstrip_slashes(text: &Text<'static>) -> Text<'static> {
    if let Some(text) = text.as_str() {
        return text.trim_start_matches('/').to_owned().into();
    }
    let slash = u32::from('/');
    let points = text.code_points().collect::<Vec<_>>();
    let start = points
        .iter()
        .position(|&c| c != slash)
        .unwrap_or(points.len());
    Text::from_code_points(points[start..].to_vec())
}

/// `text.startswith(prefix)`.
pub fn starts_with(text: &Text<'static>, prefix: &Text<'static>) -> bool {
    if let (Some(text), Some(prefix)) = (text.as_str(), prefix.as_str()) {
        return text.starts_with(prefix);
    }
    let mut points = text.code_points();
    prefix
        .code_points()
        .all(|point| points.next() == Some(point))
}

/// `text.endswith(suffix)`.
pub fn ends_with(text: &Text<'static>, suffix: &str) -> bool {
    if let Some(text) = text.as_str() {
        return text.ends_with(suffix);
    }
    let suffix: Vec<u32> = suffix.chars().map(u32::from).collect();
    text.code_points().collect::<Vec<_>>().ends_with(&suffix)
}

/// The text from code point `start` on.
pub fn tail_from(text: &Text<'static>, start: usize) -> Text<'static> {
    if let Some(text) = text.as_str() {
        let at = text
            .char_indices()
            .nth(start)
            .map_or(text.len(), |(at, _)| at);
        return text[at..].to_owned().into();
    }
    Text::from_code_points(text.code_points().skip(start).collect())
}

/// Whether `needle` occurs in `text` (`needle in text`).
pub fn contains(text: &Text<'static>, needle: &str) -> bool {
    if let Some(text) = text.as_str() {
        return text.contains(needle);
    }
    let needle: Vec<u32> = needle.chars().map(u32::from).collect();
    if needle.is_empty() {
        return true;
    }
    text.code_points()
        .collect::<Vec<_>>()
        .windows(needle.len())
        .any(|window| window == needle.as_slice())
}
