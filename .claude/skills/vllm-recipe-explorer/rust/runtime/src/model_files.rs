//! The file-system and text-file behaviour of Python that the two model scripts rely on: `os.path` joins and tests, the files of a
//! directory by name tail in directory order, `open(...)` for text and bytes, universal newlines, the `OSError` hierarchy by errno, `json.loads(bytes)`
//! with its encoding detection, and `str.splitlines`. Every function returns the exception (class and message) CPython raises.
//! Nothing here decides a rule of the model scripts.

use crate::error::{Error, ErrorKind};
use agent_runtime_support::json::wire::{self, Record, Text};
use agent_runtime_support::repr_text::exact::repr_value;
use crate::pyexpr::Res;
use agent_runtime_support::json;
use agent_runtime_support::serde_json::{self, Map, Value};
use num_bigint::BigInt;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The class of an `OSError` by errno, as Python's `OSError.__new__` maps it.
fn os_error_kind(errno: Option<i32>) -> ErrorKind {
    match errno {
        Some(1 | 13) => ErrorKind::PermissionDenied,
        Some(2) => ErrorKind::FileNotFound,
        Some(3) => ErrorKind::ProcessLookup,
        Some(4) => ErrorKind::Interrupted,
        Some(10) => ErrorKind::ChildProcess,
        Some(11 | 114 | 115) => ErrorKind::WouldBlock,
        Some(17) => ErrorKind::FileExists,
        Some(20) => ErrorKind::NotDirectory,
        Some(21) => ErrorKind::IsDirectory,
        Some(32 | 108) => ErrorKind::BrokenPipe,
        Some(103) => ErrorKind::ConnectionAborted,
        Some(104) => ErrorKind::ConnectionReset,
        Some(110) => ErrorKind::Timeout,
        Some(111) => ErrorKind::ConnectionRefused,
        _ => ErrorKind::Io,
    }
}

/// `str(OSError)` for an operating-system failure, with the file name when there is one: `[Errno 2] No such file or
/// directory: 'path'`.
pub fn os_failure(error: &std::io::Error, path: Option<&Text<'_>>) -> Error {
    let class = os_error_kind(error.raw_os_error());
    let detail = error.to_string();
    let strerror = detail
        .split(" (os error")
        .next()
        .unwrap_or(&detail)
        .to_string();
    let mut message = match error.raw_os_error() {
        Some(errno) => format!("[Errno {errno}] {strerror}"),
        None => strerror,
    };
    if let Some(path) = path {
        message.push_str(": ");
        message.push_str(&path.repr());
    }
    Error::new(class, &message)
}

pub(crate) fn path_text(path: &Path) -> Text<'static> {
    Text::from_os_bytes(path.as_os_str().as_bytes()).into_owned()
}

/// The bytes Python hands to the operating system for a `str` path (`os.fsencode`: UTF-8 with `surrogateescape`).
pub fn path_bytes(path: &Text<'_>) -> Res<Vec<u8>> {
    path.to_os_bytes()
        .map(std::borrow::Cow::into_owned)
        .map_err(|error| Error::new(ErrorKind::TextEncode, error.to_string()))
}

/// The path as the operating system sees it. An embedded NUL is the `ValueError` of the system call wrappers.
pub(crate) fn os_path(path: &Text<'_>) -> Res<PathBuf> {
    let bytes = path_bytes(path)?;
    if bytes.contains(&0) {
        return Err(Error::new(ErrorKind::Value, "embedded null byte"));
    }
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(&bytes)))
}

/// `os.fspath(value)` for the places that take a path: only `str` is a path here (JSON has no `bytes` or path objects).
pub fn record_path(value: &Record, joining: bool) -> Res<Text<'static>> {
    match value {
        Record::String(text) => Ok(wire_text(text)),
        other => Err(path_type_failure(other.type_name(), joining)),
    }
}

fn path_type_failure(kind: &str, joining: bool) -> Error {
    let message = if joining {
        format!("join() argument must be str, bytes, or os.PathLike object, not '{kind}'")
    } else {
        format!("expected str, bytes or os.PathLike object, not {kind}")
    };
    Error::new(ErrorKind::Type, &message)
}

pub(crate) fn model_path(value: ModelValue<'_>, joining: bool) -> Res<Text<'static>> {
    value
        .text()
        .map(ModelText::to_wire_text)
        .ok_or_else(|| path_type_failure(value.type_name(), joining))
}

fn point(c: char) -> u32 {
    u32::from(c)
}

/// `posixpath.join(a, b)`.
pub fn join(first: &Text<'static>, second: &Text<'static>) -> Text<'static> {
    let slash = point('/');
    let mut path = first.clone();
    if second.code_points().next() == Some(slash) {
        return second.clone();
    }
    if path.is_empty()
        || path.as_str().map_or_else(
            || path.code_points().last() == Some(slash),
            |path| path.ends_with('/'),
        )
    {
        path.push_text(second);
    } else {
        path.push_str("/");
        path.push_text(second);
    }
    path
}

/// `os.path.join(a, b)` for values of any type (the `TypeError` is raised for the first one that is not a path).
pub fn join_values(first: &Record, second: &Record) -> Res<Text<'static>> {
    let a = record_path(first, true)?;
    let b = record_path(second, true)?;
    Ok(join(&a, &b))
}

/// `os.path.basename(path)`: the text after the last `/`.
pub fn basename(path: &Text<'_>) -> Text<'static> {
    if let Some(path) = path.as_str() {
        return path.rsplit('/').next().unwrap_or(path).to_owned().into();
    }
    let points = path.code_points().collect::<Vec<_>>();
    let start = points
        .iter()
        .rposition(|&c| c == point('/'))
        .map_or(0, |at| at + 1);
    Text::from_code_points(points[start..].to_vec())
}

/// `os.path.isfile(path)`: follows links, false on any error.
pub fn is_file(path: &Text<'static>) -> bool {
    os_path(path)
        .ok()
        .and_then(|path| std::fs::metadata(path).ok())
        .is_some_and(|metadata| metadata.is_file())
}

/// `os.path.isdir(path)`.
pub fn is_dir(path: &Text<'static>) -> bool {
    os_path(path)
        .ok()
        .and_then(|path| std::fs::metadata(path).ok())
        .is_some_and(|metadata| metadata.is_dir())
}

/// `os.path.exists(path)` (follows links).
pub fn exists(path: &Text<'static>) -> bool {
    os_path(path)
        .ok()
        .is_some_and(|path| std::fs::metadata(path).is_ok())
}

/// `os.path.getsize(path)`.
pub fn file_size(path: &Text<'static>) -> Res<u64> {
    let native = os_path(path)?;
    std::fs::metadata(native)
        .map(|metadata| metadata.len())
        .map_err(|error| os_failure(&error, Some(path)))
}

/// The whole file as bytes (`open(path, "rb").read()`).
pub fn read_bytes(path: &Text<'_>) -> Res<Vec<u8>> {
    let native = os_path(path)?;
    std::fs::read(native).map_err(|error| os_failure(&error, Some(path)))
}

/// `open(path, "r", encoding="utf-8").read()`: strict UTF-8 and universal newlines.
pub fn read_text(path: &Text<'_>) -> Res<String> {
    let bytes = read_bytes(path)?;
    decode_file_text(&bytes)
}

pub(crate) fn decode_file_text(bytes: &[u8]) -> Res<String> {
    agent_runtime_support::encoding::decode_file_utf8(bytes)
        .map(std::borrow::Cow::into_owned)
        .map_err(|error| Error::new(ErrorKind::TextDecode, error.to_string()))
}

/// `open(path, encoding="utf-8", errors="replace").read()`: undecodable bytes become U+FFFD, then universal newlines.
pub fn read_text_replacing(path: &Text<'_>) -> Res<String> {
    let bytes = read_bytes(path)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(if bytes.contains(&b'\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.into_owned()
    })
}

/// `json.load(open(path, encoding="utf-8"))`.
pub fn load_json_file(path: &Text<'static>) -> Res<Record> {
    crate::operation_record::parse_str(&read_text(path)?)
}

/// Locksets accept the original ordered JSON values, with nonfinite tokens
/// refused before the trial can create files.
pub(crate) fn load_lockset_json(path: &Text<'static>) -> Res<ModelJson> {
    let bytes = read_bytes(path)?;
    let text = utf8_text(&bytes)?;
    let native = serde_json::from_str(text);
    if native.is_ok() && native_numbers_are_exact(text) {
        return native.map(ModelJson::Native).map_err(json_syntax_failure);
    }

    let exact = ModelJsonKind::Open.read(utf8_text(&bytes)?)?;
    // Inspect tokens as well as the settled object. A duplicate can overwrite
    // a forbidden value, and serde may stop at an earlier surrogate escape.
    if json_value_tokens(text).any(is_nonfinite_token) {
        return Err(native.err().map_or_else(
            || Error::new(ErrorKind::JsonDecode, "nonfinite number in candidate"),
            json_syntax_failure,
        ));
    }
    Ok(exact)
}

pub(crate) fn json_syntax_failure(error: serde_json::Error) -> Error {
    Error::new(ErrorKind::JsonDecode, error.to_string())
}

/// Model documents use ordered native JSON where it represents the
/// original values exactly. Some old checkpoint/config inputs require the
/// model protocol's numbers, code points or decoder diagnostics.
#[derive(Clone)]
pub(crate) enum ModelJson {
    Native(Value),
    Wire(Record),
}

impl ModelJson {
    pub(crate) fn value(&self) -> ModelValue<'_> {
        match self {
            Self::Native(value) => ModelValue::Native(value),
            Self::Wire(value) => ModelValue::Wire(value),
        }
    }

    pub(crate) fn into_field(self, key: &str) -> Option<Self> {
        match self {
            Self::Native(mut value) => value
                .get_mut(key)
                .map(|field| Self::Native(std::mem::take(field))),
            Self::Wire(Record::Object(fields)) => fields
                .into_iter()
                .find(|(name, _)| name.as_str() == Some(key))
                .map(|(_, field)| Self::Wire(field)),
            Self::Wire(_) => None,
        }
    }

    pub(crate) fn set_field(&mut self, key: &str, value: Value) {
        match self {
            Self::Native(Value::Object(fields)) => {
                fields.insert(key.into(), value);
            }
            Self::Wire(Record::Object(fields)) => set_record_field(fields, key, Record::from(value)),
            _ => unreachable!("field updates require a JSON object"),
        }
    }

    pub(crate) fn from_integer(number: BigInt) -> Self {
        match crate::model_dyn::json_int(&number) {
            Ok(value) => Self::Native(value),
            Err(_) => Self::Wire(Record::Integer(number.to_string())),
        }
    }

    pub(crate) fn into_record(self) -> Record {
        match self {
            Self::Native(value) => value.into(),
            Self::Wire(value) => value,
        }
    }


}

pub(crate) fn set_record_field(
    fields: &mut Vec<(Text<'static>, Record)>,
    key: &str,
    value: Record,
) {
    if let Some((_, field)) = fields.iter_mut().find(|(name, _)| name.as_str() == Some(key)) {
        *field = value;
    } else {
        fields.push((key.to_owned().into(), value));
    }
}

pub(crate) fn wire_text(text: &Text<'_>) -> Text<'static> {
    Text::from_code_points(text.code_points().collect())
}

fn is_nonfinite_token(token: &str) -> bool {
    match token {
        "NaN" | "Infinity" | "-Infinity" => true,
        _ => {
            is_number_token(token)
                && token.contains(['.', 'e', 'E'])
                && token.parse::<f64>().is_ok_and(|number| !number.is_finite())
        }
    }
}

fn is_number_token(token: &str) -> bool {
    matches!(token.as_bytes().first(), Some(b'-' | b'0'..=b'9'))
}

#[derive(Clone, Copy)]
pub(crate) enum ModelValue<'a> {
    Native(&'a Value),
    Wire(&'a Record),
}

impl<'a> ModelValue<'a> {
    pub(crate) const NULL: Self = Self::Native(&Value::Null);

    pub(crate) fn get(self, key: &str) -> Res<Self> {
        Ok(self.mapping("get")?.get(key).unwrap_or(Self::NULL))
    }

    pub(crate) fn object(self) -> Option<ModelObject<'a>> {
        match self {
            Self::Native(value) => value.as_object().map(ModelObject::Native),
            Self::Wire(Record::Object(fields)) => Some(ModelObject::Wire(fields)),
            Self::Wire(_) => None,
        }
    }

    pub(crate) fn mapping(self, method: &str) -> Res<ModelObject<'a>> {
        self.object().ok_or_else(|| {
            Error::new(
                ErrorKind::Attribute,
                format!("'{}' object has no attribute '{method}'", self.type_name()),
            )
        })
    }

    pub(crate) fn array(self) -> Option<impl ExactSizeIterator<Item = Self> + 'a> {
        let (native, wire): (&[Value], &[Record]) = match self {
            Self::Native(Value::Array(items)) => (items, &[]),
            Self::Wire(Record::Array(items)) => (&[], items),
            _ => return None,
        };
        // Only one of the slices has elements.
        Some(
            (0..native.len() + wire.len()).map(move |index| {
                if let Some(item) = native.get(index) {
                    Self::Native(item)
                } else {
                    Self::Wire(&wire[index])
                }
            }),
        )
    }

    pub(crate) fn is_null(self) -> bool {
        match self {
            Self::Native(value) => value.is_null(),
            Self::Wire(value) => matches!(value, Record::Null),
        }
    }

    pub(crate) fn is_truthy(self) -> bool {
        match self {
            Self::Native(value) => crate::model_dyn::json_truthy(value),
            Self::Wire(value) => match value {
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

    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::Native(value) => crate::model_dyn::json_type_name(value),
            Self::Wire(value) => value.type_name(),
        }
    }

    pub(crate) fn text(self) -> Option<ModelText<'a>> {
        match self {
            Self::Native(value) => value.as_str().map(ModelText::Native),
            Self::Wire(value) => value.text().map(ModelText::Wire),
        }
    }

    pub(crate) fn integer(self) -> Option<BigInt> {
        match self {
            Self::Native(Value::Bool(flag)) => Some(BigInt::from(u8::from(*flag))),
            Self::Native(value) => crate::model_dyn::json_integer(value),
            Self::Wire(Record::Bool(flag)) => Some(BigInt::from(u8::from(*flag))),
            Self::Wire(_) => self.strict_integer(),
        }
    }

    pub(crate) fn strict_integer(self) -> Option<BigInt> {
        match self {
            Self::Native(value) => crate::model_dyn::json_integer(value),
            Self::Wire(Record::Integer(number)) => Some(number.parse().expect("validated integer")),
            Self::Wire(_) => None,
        }
    }

    pub(crate) fn floating(self) -> Option<f64> {
        match self {
            Self::Native(Value::Number(number)) if number.is_f64() => number.as_f64(),
            Self::Wire(Record::Float(number)) => Some(*number),
            _ => None,
        }
    }

    pub(crate) fn int(self) -> Res<BigInt> {
        use agent_runtime_support::decimal::{int_from_float, int_from_points};
        if let Some(integer) = self.integer() {
            return Ok(integer);
        }
        if let Some(number) = self.floating() {
            return int_from_float(number).map_err(Into::into);
        }
        if let Some(text) = self.text() {
            return int_from_points(&text.to_wire_text().code_points().collect::<Vec<_>>())
                .map_err(Into::into);
        }
        Err(Error::new(
            ErrorKind::Type,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                self.type_name()
            ),
        ))
    }

    pub(crate) fn float(self) -> Res<f64> {
        use agent_runtime_support::decimal::{float_from_int, float_from_points};
        match self {
            Self::Native(value) => crate::model_dyn::json_to_float(value),
            Self::Wire(_) => {
                if let Some(number) = self.floating() {
                    return Ok(number);
                }
                if let Some(integer) = self.integer() {
                    return float_from_int(&integer).map_err(Into::into);
                }
                if let Some(text) = self.text() {
                    return float_from_points(
                        &text.to_wire_text().code_points().collect::<Vec<_>>(),
                    )
                    .map_err(Into::into);
                }
                Err(Error::new(
                    ErrorKind::Type,
                    format!(
                        "float() argument must be a string or a real number, not '{}'",
                        self.type_name()
                    ),
                ))
            }
        }
    }

    pub(crate) fn display_text(self) -> Text<'static> {
        if let Some(text) = self.text() {
            return text.to_wire_text();
        }
        match self {
            Self::Native(value) => Text::from(repr_value(value).to_string()),
            Self::Wire(value) => Text::from(value.repr()),
        }
    }

    pub(crate) fn to_owned(self) -> ModelJson {
        match self {
            Self::Native(value) => ModelJson::Native(value.clone()),
            Self::Wire(value) => ModelJson::Wire(value.clone()),
        }
    }

    pub(crate) fn to_record(self) -> Record {
        match self {
            Self::Native(value) => Record::from(value.clone()),
            Self::Wire(value) => value.clone(),
        }
    }


}

#[derive(Clone, Copy)]
pub(crate) enum ModelText<'a> {
    Native(&'a str),
    Wire(&'a Text<'static>),
}

impl<'a> ModelText<'a> {
    pub(crate) fn as_str(self) -> Option<&'a str> {
        match self {
            Self::Native(text) => Some(text),
            Self::Wire(text) => text.as_str(),
        }
    }

    pub(crate) fn to_wire_text(self) -> Text<'static> {
        match self {
            Self::Native(text) => Text::from(text.to_string()),
            Self::Wire(text) => wire_text(text),
        }
    }

    pub(crate) fn contains_lower(self, needle: &str) -> bool {
        match self {
            Self::Native(text) if text.is_ascii() => text.to_ascii_lowercase().contains(needle),
            _ => crate::model_dyn::contains(&lower(&self.to_wire_text()), needle),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ModelObject<'a> {
    Native(&'a Map<String, Value>),
    Wire(&'a [(Text<'static>, Record)]),
}

impl<'a> ModelObject<'a> {
    pub(crate) fn field(self, key: &str) -> ModelValue<'a> {
        self.get(key).unwrap_or(ModelValue::NULL)
    }

    pub(crate) fn get(self, key: &str) -> Option<ModelValue<'a>> {
        match self {
            Self::Native(map) => map.get(key).map(ModelValue::Native),
            Self::Wire(fields) => fields.iter()
                .find(|(name, _)| name.as_str() == Some(key))
                .map(|(_, field)| ModelValue::Wire(field)),
        }
    }

    pub(crate) fn get_text(self, key: &Text<'static>) -> Option<ModelValue<'a>> {
        match self {
            Self::Native(map) => map
                .get(&key.as_str().map(str::to_owned)?)
                .map(ModelValue::Native),
            Self::Wire(fields) => fields
                .iter()
                .find(|(name, _)| name.code_points().eq(key.code_points()))
                .map(|(_, field)| ModelValue::Wire(field)),
        }
    }

    pub(crate) fn is_empty(self) -> bool {
        self.len() == 0
    }

    pub(crate) fn len(self) -> usize {
        match self {
            Self::Native(map) => map.len(),
            Self::Wire(fields) => fields.len(),
        }
    }

    pub(crate) fn iter(self) -> impl Iterator<Item = (ModelText<'a>, ModelValue<'a>)> {
        let (native, wire) = match self {
            Self::Native(map) => (Some(map), &[][..]),
            Self::Wire(fields) => (None, fields),
        };
        native
            .into_iter()
            .flat_map(Map::iter)
            .map(|(key, value)| (ModelText::Native(key), ModelValue::Native(value)))
            .chain(wire.iter().map(|(key, value)| (ModelText::Wire(key), ModelValue::Wire(value))))
    }
}

/// Check native JSON numbers against the original decoder. A quoted number has no effect
/// here. The ordinary serde number parser can round a float differently,
/// widen an integer to a float, or read integer -0 as a signed float.
fn native_numbers_are_exact(text: &str) -> bool {
    json_value_tokens(text)
        .filter(|token| is_number_token(token))
        .all(|token| {
            if token.contains(['.', 'e', 'E']) {
                match (token.parse::<f64>(), serde_json::from_str::<f64>(token)) {
                    (Ok(exact), Ok(native)) => exact.to_bits() == native.to_bits(),
                    _ => false,
                }
            } else if token.starts_with('-') {
                token != "-0" && token.parse::<i64>().is_ok()
            } else {
                token.parse::<u64>().is_ok()
            }
        })
}

// The caller has parsed the document. Skip quoted strings (including escaped
// quotes) and yield the raw scalar tokens, even those hidden by duplicate keys.
fn json_value_tokens(text: &str) -> impl Iterator<Item = &str> {
    let bytes = text.as_bytes();
    let mut at = 0;
    let separator = |byte: u8| byte.is_ascii_whitespace() || b"{}[]:,".contains(&byte);
    std::iter::from_fn(move || {
        while let Some(&byte) = bytes.get(at) {
            match byte {
                b'"' => {
                    at += 1;
                    while at < bytes.len() {
                        match bytes[at] {
                            b'"' => break,
                            b'\\' => at += 2,
                            _ => at += 1,
                        }
                    }
                    at += 1;
                }
                byte if separator(byte) => at += 1,
                _ => {
                    let start = at;
                    while at < bytes.len() && !separator(bytes[at]) {
                        at += 1;
                    }
                    return Some(&text[start..at]);
                }
            }
        }
        None
    })
}

#[derive(Clone, Copy)]
enum ModelJsonKind {
    Open,
    Unique,
}

impl ModelJsonKind {
    fn native(self, text: &str) -> Option<ModelJson> {
        let value = match self {
            Self::Open => serde_json::from_str(text).ok()?,
            Self::Unique => json::from_str_unique(text).ok()?,
        };
        native_numbers_are_exact(text).then_some(ModelJson::Native(value))
    }

    fn read(self, text: &str) -> Res<ModelJson> {
        if let Some(value) = self.native(text) {
            return Ok(value);
        }
        self.read_wire(text)
    }

    fn read_wire(self, text: &str) -> Res<ModelJson> {
        let document = match self {
            Self::Open => wire::from_str(text),
            Self::Unique => wire::from_str_unique(text),
        }.map_err(wire_failure)?;
        Ok(ModelJson::Wire(Record::decode(document.root())))
    }

    fn read_points(self, text: &Text<'static>) -> Res<ModelJson> {
        wire::from_code_points(text.code_points(), matches!(self, Self::Unique))
            .map(ModelJson::Wire)
            .map_err(wire_failure)
    }

}

pub(crate) fn read_model_json(path: &Text<'static>) -> Res<ModelJson> {
    read_model_json_file(path, ModelJsonKind::Open)
}

pub(crate) fn read_unique_model_json(path: &Text<'static>) -> Res<ModelJson> {
    read_model_json_file(path, ModelJsonKind::Unique)
}

fn read_model_json_file(path: &Text<'static>, kind: ModelJsonKind) -> Res<ModelJson> {
    let bytes = read_bytes(path)?;
    let text = utf8_text(&bytes)?;
    if let Some(value) = kind.native(text) {
        return Ok(value);
    }
    let normalized =
        agent_runtime_support::encoding::decode_file_utf8(&bytes).expect("validated UTF-8");
    kind.read_wire(&normalized)
}

pub(crate) fn model_json_from_utf8(bytes: &[u8]) -> Res<ModelJson> {
    let text = utf8_text(bytes)?;
    ModelJsonKind::Open.read(text)
}

/// Decode text already read by the caller, preserving its I/O and error ordering.
pub(crate) fn model_json_from_text(text: &Text<'static>) -> Res<ModelJson> {
    let kind = ModelJsonKind::Open;
    text.as_str()
        .map(str::to_owned)
        .map_or_else(|| kind.read_points(text), |text| kind.read(&text))
}

fn model_json_from_header(bytes: &[u8], kind: ModelJsonKind) -> Res<ModelJson> {
    let encoding = detect_encoding(bytes);
    let utf8 = match encoding {
        "utf-8" => Some(bytes),
        "utf-8-sig" => Some(&bytes[3..]),
        _ => None,
    };
    if let Some(text) = utf8.and_then(|bytes| std::str::from_utf8(bytes).ok()) {
        return kind.read(text);
    }
    let text = decode_surrogatepass(bytes, encoding)
        .map_err(|message| Error::new(ErrorKind::TextDecode, &message))?;
    text.as_str()
        .map(str::to_owned)
        .map_or_else(|| kind.read_points(&text), |text| kind.read(&text))
}

/// The card and mmap readers accept the original unbounded header format.
/// The config shape reader separately checks the length against the file.
pub(crate) fn read_unbounded_header(path: &Text<'static>) -> Res<ModelJson> {
    let mut file = open_binary(path)?;
    let length = read_up_to(&mut file, 8)?;
    if length.len() != 8 {
        return Err(Error::new(
            ErrorKind::BinaryLayout,
            "unpack requires a buffer of 8 bytes",
        ));
    }
    let length = u64::from_le_bytes(length.as_slice().try_into().expect("8 bytes"));
    if length > i64::MAX as u64 {
        return Err(Error::new(
            ErrorKind::Overflow,
            "cannot fit 'int' into an index-sized integer",
        ));
    }
    model_json_from_header(&read_up_to(&mut file, length)?, ModelJsonKind::Open)
}

pub(crate) fn wire_failure(error: wire::Error) -> Error {
    match error {
        wire::Error::DuplicateKey(key) => {
            let mut message = Text::from(DUPLICATE_KEY_PREFIX);
            message.push_text(&wire_text(&key));
            Error::from_wire(ErrorKind::Value, message)
        }
        wire::Error::Encoding(error) => Error::new(ErrorKind::TextDecode, error.to_string()),
        wire::Error::IntegerTooLong { .. } => Error::new(ErrorKind::Value, error.to_string()),
        wire::Error::TooDeep { container } => Error::new(
            ErrorKind::RecursionLimit,
            format!("maximum recursion depth exceeded while decoding a JSON {container} from a unicode string"),
        ),
        wire::Error::Syntax { .. } => Error::new(ErrorKind::JsonDecode, error.to_string()),
    }
}

/// The exception a repeated key raises in the model scripts' `unique_keys` hook.
pub const DUPLICATE_KEY_PREFIX: &str = "MXFP4_HEADER_LAYOUT_UNSUPPORTED: JSON 중복 키: ";

/// The text `bytes.decode(encoding, "surrogatepass")` gives, or the `UnicodeDecodeError` message.
fn decode_surrogatepass(bytes: &[u8], encoding: &str) -> Result<Text<'static>, String> {
    match encoding {
        "utf-8" => decode_utf8_surrogatepass(bytes, 0),
        "utf-8-sig" => decode_utf8_surrogatepass(&bytes[3..], 0),
        "utf-16" | "utf-16-le" | "utf-16-be" => decode_utf16(bytes, encoding),
        _ => decode_utf32(bytes, encoding),
    }
}

fn decode_utf8_surrogatepass(bytes: &[u8], _offset: usize) -> Result<Text<'static>, String> {
    let mut points: Vec<u32> = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match std::str::from_utf8(&bytes[at..]) {
            Ok(rest) => {
                points.extend(rest.chars().map(u32::from));
                break;
            }
            Err(error) => {
                let good = at + error.valid_up_to();
                // SAFETY-free: the prefix was validated by `from_utf8`.
                if let Ok(prefix) = std::str::from_utf8(&bytes[at..good]) {
                    points.extend(prefix.chars().map(u32::from));
                }
                let b = &bytes[good..];
                if b.len() >= 3
                    && b[0] == 0xED
                    && (0xA0..=0xBF).contains(&b[1])
                    && (0x80..=0xBF).contains(&b[2])
                {
                    points.push(0xD000 | (u32::from(b[1] & 0x3F) << 6) | u32::from(b[2] & 0x3F));
                    at = good + 3;
                    continue;
                }
                let (length, reason) = match error.error_len() {
                    None => (bytes.len() - good, "unexpected end of data"),
                    Some(length) if (0xC2..=0xF4).contains(&bytes[good]) => {
                        (length, "invalid continuation byte")
                    }
                    Some(length) => (length, "invalid start byte"),
                };
                let subject = if length == 1 {
                    format!("byte 0x{:02x} in position {good}", bytes[good])
                } else {
                    format!("bytes in position {good}-{}", good + length - 1)
                };
                return Err(format!("'utf-8' codec can't decode {subject}: {reason}"));
            }
        }
    }
    Ok(Text::from_code_points(points))
}

fn decode_utf16(bytes: &[u8], encoding: &str) -> Result<Text<'static>, String> {
    // With a byte-order mark the codec picks the order from it (and names itself `utf-16-le` / `utf-16-be`).
    let (little, data) = match encoding {
        "utf-16-le" => (true, bytes),
        "utf-16-be" => (false, bytes),
        _ => (bytes.starts_with(&[0xFF, 0xFE]), &bytes[2..]),
    };
    let name = if little { "utf-16-le" } else { "utf-16-be" };
    let mut points = Vec::with_capacity(data.len() / 2);
    let units: Vec<u32> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            if little {
                u32::from(pair[0]) | (u32::from(pair[1]) << 8)
            } else {
                u32::from(pair[1]) | (u32::from(pair[0]) << 8)
            }
        })
        .collect();
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        if (0xD800..0xDC00).contains(&unit)
            && index + 1 < units.len()
            && (0xDC00..0xE000).contains(&units[index + 1])
        {
            points.push(0x10000 + ((unit - 0xD800) << 10) + (units[index + 1] - 0xDC00));
            index += 2;
        } else {
            points.push(unit);
            index += 1;
        }
    }
    if !data.len().is_multiple_of(2) {
        let position = bytes.len() - 1;
        return Err(format!(
            "'{name}' codec can't decode byte 0x{:02x} in position {position}: truncated data",
            bytes[position]
        ));
    }
    Ok(Text::from_code_points(points))
}

fn decode_utf32(bytes: &[u8], encoding: &str) -> Result<Text<'static>, String> {
    let (little, skip) = match encoding {
        "utf-32-le" => (true, 0),
        "utf-32-be" => (false, 0),
        _ => (bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]), 4),
    };
    let name = if little { "utf-32-le" } else { "utf-32-be" };
    let data = &bytes[skip..];
    let mut points = Vec::with_capacity(data.len() / 4);
    for (index, quad) in data.as_chunks::<4>().0.iter().enumerate() {
        let value = if little {
            u32::from_le_bytes(*quad)
        } else {
            u32::from_be_bytes(*quad)
        };
        if value > 0x10FFFF {
            let start = skip + index * 4;
            return Err(format!(
                "'{name}' codec can't decode bytes in position {start}-{}: code point not in range(0x110000)",
                start + 3
            ));
        }
        points.push(value);
    }
    if !data.len().is_multiple_of(4) {
        let start = skip + data.len() / 4 * 4;
        let end = bytes.len() - 1;
        let subject = if start == end {
            format!("byte 0x{:02x} in position {start}", bytes[start])
        } else {
            format!("bytes in position {start}-{end}")
        };
        return Err(format!(
            "'{name}' codec can't decode {subject}: truncated data"
        ));
    }
    Ok(Text::from_code_points(points))
}

/// `json.detect_encoding(bytes)`.
fn detect_encoding(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) || bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF])
    {
        return "utf-32";
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return "utf-16";
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return "utf-8-sig";
    }
    if bytes.len() >= 4 {
        if bytes[0] == 0 {
            return if bytes[1] != 0 {
                "utf-16-be"
            } else {
                "utf-32-be"
            };
        }
        if bytes[1] == 0 {
            return if bytes[2] != 0 || bytes[3] != 0 {
                "utf-16-le"
            } else {
                "utf-32-le"
            };
        }
    } else if bytes.len() == 2 {
        if bytes[0] == 0 {
            return "utf-16-be";
        }
        if bytes[1] == 0 {
            return "utf-16-le";
        }
    }
    "utf-8"
}

/// `json.loads(bytes)` (encoding detected, decoded with `surrogatepass`).
pub fn loads_bytes(bytes: &[u8]) -> Res<Record> {
    let text = decode_surrogatepass(bytes, detect_encoding(bytes))
        .map_err(|message| Error::new(ErrorKind::TextDecode, &message))?;
    loads_str(&text)
}

/// Closed safetensors metadata. Keep the header's existing BOM and UTF-16/32
/// handling at the byte boundary before the native JSON parser.
pub(crate) fn loads_header_unique(bytes: &[u8]) -> Res<ModelJson> {
    model_json_from_header(bytes, ModelJsonKind::Unique)
}

pub(crate) fn utf8_text(bytes: &[u8]) -> Res<&str> {
    agent_runtime_support::encoding::decode_utf8(bytes)
        .map_err(|error| Error::new(ErrorKind::TextDecode, error.to_string()))
}

/// `bytes.decode("utf-8")`: strict, no `surrogatepass`.
pub fn decode_utf8(bytes: &[u8]) -> Res<&str> {
    utf8_text(bytes)
}

/// `json.loads(text)`.
pub fn loads_str(text: &Text<'static>) -> Res<Record> {
    wire::from_code_points(text.code_points(), false).map_err(wire_failure)
}

/// The size of the file behind an open handle (`os.fstat(f.fileno()).st_size`).
pub fn handle_size(file: &std::fs::File) -> Res<u64> {
    file.metadata()
        .map(|metadata| metadata.len())
        .map_err(|error| os_failure(&error, None))
}

/// `open(path, "rb")`.
pub fn open_binary(path: &Text<'static>) -> Res<std::fs::File> {
    let native = os_path(path)?;
    std::fs::File::open(native).map_err(|error| os_failure(&error, Some(path)))
}

/// `f.read(count)`: up to `count` bytes (fewer at the end of the file).
pub fn read_up_to(file: &mut std::fs::File, count: u64) -> Res<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(count)
        .read_to_end(&mut bytes)
        .map_err(|error| os_failure(&error, None))?;
    Ok(bytes)
}

// ── private temporary directories ───────────────────────────────────────────────────────────────

/// A directory this process created for itself (`tempfile.TemporaryDirectory(prefix=...)`): created exclusively with mode 0700 under
/// a name that did not exist (a name that does exist, as a directory, file or link, is never touched: another is tried), and
/// removed when dropped, together with what was written into it and nothing else.
pub struct PrivateDirectory {
    path: PathBuf,
}

impl PrivateDirectory {
    /// A new directory under the temporary-file directory, `prefix` and eight random characters.
    pub fn create(prefix: &str) -> std::io::Result<PrivateDirectory> {
        use std::hash::{BuildHasher, Hasher};
        let random = std::collections::hash_map::RandomState::new();
        let names = std::iter::from_fn(move || {
            let mut bits = random.build_hasher().finish();
            let alphabet = b"abcdefghijklmnopqrstuvwxyz0123456789_";
            let mut text = String::new();
            for _ in 0..8 {
                text.push(char::from(
                    alphabet[(bits % alphabet.len() as u64) as usize],
                ));
                bits /= alphabet.len() as u64;
            }
            Some(text)
        });
        PrivateDirectory::create_with(&std::env::temp_dir(), prefix, names.take(10_000))
    }

    /// The same under `parent`, trying the given name suffixes in order until one can be created.
    pub fn create_with(
        parent: &Path,
        prefix: &str,
        suffixes: impl IntoIterator<Item = String>,
    ) -> std::io::Result<PrivateDirectory> {
        use std::os::unix::fs::DirBuilderExt;
        for suffix in suffixes {
            let path = parent.join(format!("{prefix}{suffix}"));
            match std::fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(PrivateDirectory { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "No usable temporary directory name found",
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.path) {
            eprintln!("could not remove {}: {error}", self.path.display());
        }
    }
}

// ── directory listing ────────────────────────────────────────────────────────────────────────────

/// The entry names of a directory in the order the operating system lists them, as text; an unreadable directory is empty.
fn list_directory(directory: &Text<'static>) -> Vec<Text<'static>> {
    let path = if directory.is_empty() {
        PathBuf::from(".")
    } else if let Ok(path) = os_path(directory) {
        path
    } else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| Text::from_os_bytes(entry.file_name().as_bytes()).into_owned())
        .collect()
}

fn is_hidden(name: &Text<'static>) -> bool {
    name.code_points().collect::<Vec<_>>().first() == Some(&point('.'))
}

/// The entries of `directory` whose name ends with `suffix` (a file-name tail such as `.safetensors`) and does not start with a
/// dot, each joined to `directory`, in the order the operating system lists them. A missing or unreadable directory has none.
pub fn entries_ending_with(directory: &Text<'static>, suffix: &str) -> Vec<Text<'static>> {
    let tail: Vec<u32> = suffix.chars().map(u32::from).collect();
    list_directory(directory)
        .into_iter()
        .filter(|name| !is_hidden(name) && name.code_points().collect::<Vec<_>>().ends_with(&tail))
        .map(|name| join(directory, &name))
        .collect()
}

// ── str.splitlines ───────────────────────────────────────────────────────────────────────────────

/// `text.splitlines()`: split at `\n`, `\r`, `\r\n`, `\v`, `\f`, `\x1c`-`\x1e`, `\x85`, ` `, ` `.
pub fn splitlines(text: &Text<'_>) -> Vec<Text<'static>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    let is_break = |c: u32| {
        matches!(
            c,
            0x0A | 0x0B | 0x0C | 0x0D | 0x1C | 0x1D | 0x1E | 0x85 | 0x2028 | 0x2029
        )
    };
    if let Some(text) = text.as_str() {
        for (index, character) in text.char_indices().filter(|&(_, c)| is_break(u32::from(c))) {
            if index < start {
                continue;
            }
            lines.push(text[start..index].to_owned().into());
            start = index + character.len_utf8();
            if character == '\r' && text[start..].starts_with('\n') {
                start += 1;
            }
        }
        if start < text.len() {
            lines.push(text[start..].to_owned().into());
        }
        return lines;
    }
    let points = text.code_points().collect::<Vec<_>>();
    while index < points.len() {
        if is_break(points[index]) {
            lines.push(Text::from_code_points(points[start..index].to_vec()));
            if points[index] == 0x0D && points.get(index + 1) == Some(&0x0A) {
                index += 1;
            }
            start = index + 1;
        }
        index += 1;
    }
    if start < points.len() {
        lines.push(Text::from_code_points(points[start..].to_vec()));
    }
    lines
}

/// Lowercase wire text with Rust's Unicode case conversion.
pub fn lower(text: &Text<'_>) -> Text<'static> {
    crate::pyexpr::lower(text)
}
