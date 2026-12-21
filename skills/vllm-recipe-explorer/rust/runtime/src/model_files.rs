//! The file-system and text-file behaviour of Python that the two model scripts rely on: `os.path` joins and tests, the files of a
//! directory by name tail in directory order, `open(...)` for text and bytes, universal newlines, the `OSError` hierarchy by errno, `json.loads(bytes)`
//! with its encoding detection, and `str.splitlines`. Every function returns the exception (class and message) CPython raises.
//! Nothing here decides a rule of the model scripts.

use crate::error::{Error, ErrorKind};
use crate::pyexpr::Res;
use agent_runtime_support::json;
use agent_runtime_support::json::wire::{self, Record};
use agent_runtime_support::repr_text::exact::repr_value;
use agent_runtime_support::serde_json::{self, Map, Value};
use num_bigint::BigInt;
use std::borrow::Cow;
use std::ffi::OsStr;
use std::fmt::Write as _;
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
pub fn os_failure(error: &std::io::Error, path: Option<&Path>) -> Error {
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
        message.push_str(&path_repr(path));
    }
    Error::new(class, &message)
}

/// Check the path passed to a system call before Rust translates the OS error.
pub(crate) fn checked_path(path: &Path) -> Res<&Path> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(Error::new(ErrorKind::Value, "embedded null byte"));
    }
    Ok(path)
}

fn path_repr(path: &Path) -> String {
    let points = agent_runtime_support::encoding::surrogateescaped(path.as_os_str().as_bytes());
    agent_runtime_support::repr_text::exact::repr_code_points(points, path.as_os_str().len())
}

/// Display a path in a diagnostic, escaping only the bytes that are outside UTF-8.
pub(crate) fn os_display(value: &OsStr) -> Cow<'_, str> {
    if let Some(text) = value.to_str() {
        return Cow::Borrowed(text);
    }
    let mut text = String::new();
    for point in agent_runtime_support::encoding::surrogateescaped(value.as_bytes()) {
        if let Some(ch) = char::from_u32(point) {
            text.push(ch);
        } else {
            write!(text, "\\u{point:04x}").expect("writing to a string cannot fail");
        }
    }
    Cow::Owned(text)
}

/// Decode an open JSON path operand to an OS path.
pub fn record_path(value: &Record, joining: bool) -> Res<PathBuf> {
    crate::operation_record::os_operand(value)?
        .map(PathBuf::from)
        .ok_or_else(|| path_type_failure(value.type_name(), joining))
}

fn path_type_failure(kind: &str, joining: bool) -> Error {
    let message = if joining {
        format!("join() argument must be str, bytes, or os.PathLike object, not '{kind}'")
    } else {
        format!("expected str, bytes or os.PathLike object, not {kind}")
    };
    Error::new(ErrorKind::Type, message)
}

pub(crate) fn model_path(value: ModelValue<'_>, joining: bool) -> Res<PathBuf> {
    if let Some(text) = value.text().and_then(ModelString::as_str) {
        return Ok(PathBuf::from(text));
    }
    record_path(&value.to_record(), joining)
}

/// `posixpath.join(a, b)`, including the trailing separator for an empty second operand.
pub fn join(first: &Path, second: impl AsRef<Path>) -> PathBuf {
    let second = second.as_ref();
    if !second.as_os_str().is_empty() || first.as_os_str().is_empty() {
        return first.join(second);
    }
    let mut path = first.as_os_str().to_owned();
    if !path.as_bytes().ends_with(b"/") {
        path.push("/");
    }
    PathBuf::from(path)
}

/// `os.path.join(a, b)` for open JSON values.
pub fn join_values(first: &Record, second: &Record) -> Res<PathBuf> {
    let a = record_path(first, true)?;
    let b = record_path(second, true)?;
    Ok(join(&a, &b))
}

/// `os.path.basename(path)`: the bytes after the last separator.
pub fn basename(path: &Path) -> &std::ffi::OsStr {
    let bytes = path.as_os_str().as_bytes();
    std::ffi::OsStr::from_bytes(
        bytes
            .rsplit(|&byte| byte == b'/')
            .next()
            .unwrap_or_default(),
    )
}

pub fn is_file(path: &Path) -> bool {
    path.is_file()
}

pub fn is_dir(path: &Path) -> bool {
    path.is_dir()
}

pub fn exists(path: &Path) -> bool {
    path.exists()
}

pub fn file_size(path: &Path) -> Res<u64> {
    std::fs::metadata(checked_path(path)?)
        .map(|metadata| metadata.len())
        .map_err(|error| os_failure(&error, Some(path)))
}

/// The whole file as bytes (`open(path, "rb").read()`).
pub fn read_bytes(path: &Path) -> Res<Vec<u8>> {
    std::fs::read(checked_path(path)?).map_err(|error| os_failure(&error, Some(path)))
}

/// `open(path, "r", encoding="utf-8").read()`: strict UTF-8 and universal newlines.
pub fn read_text(path: &Path) -> Res<String> {
    let bytes = read_bytes(path)?;
    decode_file_text(&bytes)
}

pub(crate) fn decode_file_text(bytes: &[u8]) -> Res<String> {
    agent_runtime_support::encoding::decode_file_utf8(bytes)
        .map(std::borrow::Cow::into_owned)
        .map_err(|error| Error::new(ErrorKind::TextDecode, error.to_string()))
}

/// `open(path, encoding="utf-8", errors="replace").read()`: undecodable bytes become U+FFFD, then universal newlines.
pub fn read_text_replacing(path: &Path) -> Res<String> {
    let bytes = read_bytes(path)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(if bytes.contains(&b'\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.into_owned()
    })
}

/// `json.load(open(path, encoding="utf-8"))`.
pub fn load_json_file(path: &Path) -> Res<Record> {
    crate::operation_record::parse_str(&read_text(path)?)
}

/// Locksets accept the original ordered JSON values, with nonfinite tokens
/// refused before the trial can create files.
pub(crate) fn load_lockset_json(path: &Path) -> Res<ModelJson> {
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
            Self::Wire(Record::Object(fields)) => {
                set_record_field(fields, key, Record::from(value))
            }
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
    fields: &mut crate::operation_record::Members,
    key: &str,
    value: Record,
) {
    if let Some((_, field)) = fields
        .iter_mut()
        .find(|(name, _)| name.as_str() == Some(key))
    {
        *field = value;
    } else {
        fields.push((key.to_owned().into(), value));
    }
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
        Some((0..native.len() + wire.len()).map(move |index| {
            if let Some(item) = native.get(index) {
                Self::Native(item)
            } else {
                Self::Wire(&wire[index])
            }
        }))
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

    pub(crate) fn text(self) -> Option<ModelString<'a>> {
        match self {
            Self::Native(value) => value.as_str().map(ModelString::Native),
            Self::Wire(value) => value.text().map(ModelString::Wire),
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
            return int_from_points(&text.points()).map_err(Into::into);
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
                    return float_from_points(&text.points()).map_err(Into::into);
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

    pub(crate) fn display_text(self) -> String {
        if let Some(text) = self.text() {
            return text.to_string();
        }
        match self {
            Self::Native(value) => repr_value(value),
            Self::Wire(value) => value.repr(),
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

pub(crate) use crate::operation_record::ModelString;

#[derive(Clone, Copy)]
pub(crate) enum ModelObject<'a> {
    Native(&'a Map<String, Value>),
    Wire(&'a crate::operation_record::Members),
}

impl<'a> ModelObject<'a> {
    pub(crate) fn field(self, key: &str) -> ModelValue<'a> {
        self.get(key).unwrap_or(ModelValue::NULL)
    }

    pub(crate) fn get(self, key: &str) -> Option<ModelValue<'a>> {
        match self {
            Self::Native(map) => map.get(key).map(ModelValue::Native),
            Self::Wire(fields) => fields
                .iter()
                .find(|(name, _)| name.as_str() == Some(key))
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

    pub(crate) fn iter(self) -> impl Iterator<Item = (ModelString<'a>, ModelValue<'a>)> {
        let (native, wire) = match self {
            Self::Native(map) => (Some(map), &[][..]),
            Self::Wire(fields) => (None, fields.as_slice()),
        };
        native
            .into_iter()
            .flat_map(Map::iter)
            .map(|(key, value)| (ModelString::Native(key), ModelValue::Native(value)))
            .chain(
                wire.iter()
                    .map(|(key, value)| (ModelString::Wire(key), ModelValue::Wire(value))),
            )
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
        }
        .map_err(wire_failure)?;
        Ok(ModelJson::Wire(Record::decode(document.root())))
    }
}

pub(crate) fn read_model_json(path: &Path) -> Res<ModelJson> {
    read_model_json_file(path, ModelJsonKind::Open)
}

pub(crate) fn read_unique_model_json(path: &Path) -> Res<ModelJson> {
    read_model_json_file(path, ModelJsonKind::Unique)
}

fn read_model_json_file(path: &Path, kind: ModelJsonKind) -> Res<ModelJson> {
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
pub(crate) fn model_json_from_text(text: &str) -> Res<ModelJson> {
    ModelJsonKind::Open.read(text)
}

fn model_json_from_header(bytes: &[u8], kind: ModelJsonKind) -> Res<ModelJson> {
    crate::operation_record::decode_json_document(
        bytes,
        matches!(kind, ModelJsonKind::Unique),
        |text| kind.read(text),
    )
}

/// The card and mmap readers accept the original unbounded header format.
/// The config shape reader separately checks the length against the file.
pub(crate) fn read_unbounded_header(path: &Path) -> Res<ModelJson> {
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

pub(crate) use crate::operation_record::wire_failure;
pub use crate::operation_record::{loads_bytes, DUPLICATE_KEY_PREFIX};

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

/// The size of the file behind an open handle (`os.fstat(f.fileno()).st_size`).
pub fn handle_size(file: &std::fs::File) -> Res<u64> {
    file.metadata()
        .map(|metadata| metadata.len())
        .map_err(|error| os_failure(&error, None))
}

/// `open(path, "rb")`.
pub fn open_binary(path: &Path) -> Res<std::fs::File> {
    let native = checked_path(path)?;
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

/// The entries of `directory` whose names end with `suffix` and do not start with a dot,
/// in directory order. A missing or unreadable directory has no entries.
pub fn entries_ending_with(directory: &Path, suffix: &str) -> Vec<PathBuf> {
    let path = if directory.as_os_str().is_empty() {
        Path::new(".")
    } else {
        directory
    };
    let Ok(entries) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let bytes = name.as_bytes();
            (!bytes.starts_with(b".") && bytes.ends_with(suffix.as_bytes()))
                .then(|| join(directory, Path::new(&name)))
        })
        .collect()
}

/// `str.splitlines()`, including Unicode line separators and CRLF.
pub fn splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let is_break = |c| {
        matches!(
            c,
            '\n' | '\x0b' | '\x0c' | '\r' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    };
    for (index, character) in text.char_indices().filter(|&(_, c)| is_break(c)) {
        if index < start {
            continue;
        }
        lines.push(&text[start..index]);
        start = index + character.len_utf8();
        if character == '\r' && text[start..].starts_with('\n') {
            start += 1;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}
