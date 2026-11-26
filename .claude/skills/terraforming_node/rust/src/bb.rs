//! Shared pieces of the node blackbox ports (`blackbox_eta`, `blackbox_session`, `blackbox_collect`, `blackbox_events`,
//! `blackbox_thermal`, `regen_envelope`, `agent_guard`, `publish_install_request`): how a program ends (`SystemExit`,
//! `parser.error`, an uncaught exception), numeric text, sorted JSON records, the
//! owner-inheriting directory maker of `blackbox_eta.makedirs_as_ancestor_owner` and the atomic file replace.

use crate::argp::{self, Spec};
use crate::raise::Raised;
use agent_runtime_support::pyjson;
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{float_repr, PyValue};
use agent_runtime_support::serde_json::{self, Value};
use std::borrow::Cow;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// How a command ends without returning a status.
#[derive(Debug)]
pub enum Fail {
    /// `raise SystemExit("message")`: the message on standard error, status 1.
    Exit(String),
    /// A status already decided (e.g. `parser.error` printed usage and returned 2).
    Code(i32),
    /// An exception the original does not catch (traceback, status 1).
    Raise(Raised),
}

impl From<Raised> for Fail {
    fn from(r: Raised) -> Self {
        Fail::Raise(r)
    }
}

pub type R<T> = Result<T, Fail>;

/// The exit status of a finished command, printing what Python prints for each way of ending.
pub fn finish(r: R<i32>) -> i32 {
    match r {
        Ok(c) => c,
        Err(Fail::Exit(m)) => {
            let mut e = std::io::stderr().lock();
            let _ = writeln!(e, "{m}");
            1
        }
        Err(Fail::Code(c)) => c,
        Err(Fail::Raise(r)) => crate::raise::exit(&r),
    }
}

/// `parser.error(message)` as a `Fail`.
pub fn ap_error(spec: &Spec, message: &str) -> Fail {
    let _ = std::io::stdout().flush();
    Fail::Code(argp::error(spec, message))
}

/// Existing error and template text uses the original Unicode printability table.
pub fn repr(s: &str) -> String {
    PyStr::new(s).repr()
}

/// `repr(float)` / `str(float)`.
pub fn fr(x: f64) -> String {
    float_repr(x)
}

/// Six significant digits for the historical CSV and CLI `%g` columns.
pub fn significant(x: f64) -> String {
    if !x.is_finite() {
        return fr(x);
    }
    let scientific = format!("{x:.5e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let exponent: i32 = exponent.parse().unwrap();
    let trim_fraction = |s: String| {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            s
        }
    };
    if (-4..6).contains(&exponent) {
        let places = (5 - exponent) as usize;
        trim_fraction(format!("{x:.places$}"))
    } else {
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        format!("{mantissa}e{exponent:+03}")
    }
}

pub fn fixed(x: f64, places: usize) -> String {
    if x.is_nan() {
        "nan".into()
    } else {
        format!("{x:.places$}")
    }
}

/// Round the represented binary float to decimal places, preserving signed zero.
pub fn round_decimal(x: f64, places: usize) -> f64 {
    if x.is_finite() {
        format!("{x:.places$}").parse().unwrap()
    } else {
        x
    }
}

/// Normalize digits and separators accepted by the existing host, CSV and CLI inputs.
fn numeric_text(text: &str) -> Option<Cow<'_, str>> {
    let text = text.trim_matches(char::is_whitespace);
    if text.is_ascii() && !text.contains('_') {
        return Some(Cow::Borrowed(text));
    }
    let mut normalized = String::with_capacity(text.len());
    for c in text.chars() {
        normalized.push(decimal_digit(c).map_or(c, |digit| char::from(b'0' + digit as u8)));
    }
    let bytes = normalized.as_bytes();
    for (i, _) in normalized.match_indices('_') {
        if i == 0
            || !bytes[i - 1].is_ascii_digit()
            || !bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
        {
            return None;
        }
    }
    normalized.retain(|c| c != '_');
    Some(Cow::Owned(normalized))
}

/// Retain the existing CPython Unicode decimal table for host inputs and timestamps.
pub fn decimal_digit(c: char) -> Option<u32> {
    agent_runtime_support::pystr::decimal_digit_value(u32::from(c))
}

pub fn parse_float(text: &str) -> Result<f64, Raised> {
    numeric_text(text)
        .and_then(|text| text.parse::<f64>().ok())
        .map(|x| if x.is_nan() { f64::NAN } else { x })
        .ok_or_else(|| {
            Raised::new(
                "ValueError",
                &format!("could not convert string to float: {}", repr(text)),
            )
        })
}

/// Normalize an integer spelling without imposing a machine integer range.
pub fn parse_integer(text: &str) -> Result<String, Raised> {
    let invalid = || {
        Raised::new(
            "ValueError",
            &format!(
                "invalid literal for int() with base 10: {}",
                repr(text).chars().take(200).collect::<String>()
            ),
        )
    };
    let normalized = numeric_text(text).ok_or_else(invalid)?;
    let digits = normalized.strip_prefix(['-', '+']).unwrap_or(&normalized);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    if digits.len() > 4300 {
        return Err(Raised::new(
            "ValueError",
            &format!(
                "Exceeds the limit (4300 digits) for integer string conversion: value has {} digits; use sys.set_int_max_str_digits() to increase the limit",
                digits.len()
            ),
        ));
    }
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        Ok("0".into())
    } else if normalized.starts_with('-') {
        Ok(format!("-{significant}"))
    } else {
        Ok(significant.to_owned())
    }
}

/// Convert an open historical numeric parameter for a textual or bounded integer consumer.
pub fn integer_text(value: &PyValue) -> Result<String, Raised> {
    match value.peel() {
        PyValue::Int(n) => Ok(n.to_string()),
        PyValue::Bool(b) => Ok(if *b { "1" } else { "0" }.into()),
        PyValue::Str(s) => parse_integer(&crate::py::text(s)).map_err(|error| {
            if s.to_utf8().is_none() {
                Raised::new(
                    "ValueError",
                    &format!(
                        "invalid literal for int() with base 10: {}",
                        s.repr().chars().take(200).collect::<String>()
                    ),
                )
            } else {
                error
            }
        }),
        PyValue::Bytes(bytes) => {
            let text: String = bytes.iter().copied().map(char::from).collect();
            parse_integer(&text).map_err(|error| {
                if error.0.starts_with("ValueError: Exceeds the limit") {
                    error
                } else {
                    let repr = agent_runtime_support::pyvalue::bytes_repr(bytes);
                    let head: String = repr.chars().take(200).collect();
                    Raised::new(
                        "ValueError",
                        &format!("invalid literal for int() with base 10: {head}"),
                    )
                }
            })
        }
        PyValue::Float(x) => {
            let truncated = trunc_float(*x)?;
            Ok(if truncated == 0.0 {
                "0".into()
            } else {
                format!("{truncated:.0}")
            })
        }
        other => Err(Raised::new(
            "TypeError",
            &format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                other.type_name()
            ),
        )),
    }
}

pub fn trunc_float(x: f64) -> Result<f64, Raised> {
    if x.is_nan() {
        Err(Raised::new(
            "ValueError",
            "cannot convert float NaN to integer",
        ))
    } else if x.is_infinite() {
        Err(Raised::new(
            "OverflowError",
            "cannot convert float infinity to integer",
        ))
    } else {
        Ok(x.trunc())
    }
}

/// `"%-Ns" % text` (left-justified to N code points).
pub fn ljust(text: &str, n: usize) -> String {
    let len = text.chars().count();
    if len >= n {
        text.to_string()
    } else {
        format!("{text}{}", " ".repeat(n - len))
    }
}

/// `"%Ns" % text` (right-justified to N code points).
pub fn rjust(text: &str, n: usize) -> String {
    let len = text.chars().count();
    if len >= n {
        text.to_string()
    } else {
        format!("{}{text}", " ".repeat(n - len))
    }
}

/// Python `str(v)`.
pub fn s(v: &PyValue) -> String {
    crate::py::display(v)
}

pub use crate::py::sorted_legacy as sorted;

/// `json.dumps(v, ensure_ascii=False, sort_keys=True)`.
pub fn dumps_sorted(v: &PyValue) -> String {
    crate::py::dumps_unicode(&sorted(v))
}

/// `json.dumps(v, ensure_ascii=False, indent=2, sort_keys=True)`.
pub fn dumps_sorted_pretty(v: &PyValue) -> String {
    crate::py::dumps_pretty(&sorted(v))
}

/// Compatibility at open JSON boundaries. Native records preserve insertion
/// order. Old records can also contain arbitrary integers, nonfinite floats
/// and escaped surrogates.
#[derive(Clone, Debug)]
pub(crate) enum OpenJson {
    Native(Value),
    Historical(PyValue),
}

impl PartialEq for OpenJson {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Native(left), Self::Native(right)) => left == right,
            (Self::Historical(left), Self::Historical(right)) => left == right,
            (Self::Native(native), Self::Historical(exact))
            | (Self::Historical(exact), Self::Native(native)) => &PyValue::from(native) == exact,
        }
    }
}

impl OpenJson {
    pub(crate) fn object(fields: impl IntoIterator<Item = (impl Into<String>, Self)>) -> Self {
        let mut native = serde_json::Map::new();
        let mut fields = fields.into_iter();
        for (key, field) in fields.by_ref() {
            match field {
                Self::Native(value) => {
                    native.insert(key.into(), value);
                }
                Self::Historical(value) => {
                    let PyValue::Dict(mut exact) = PyValue::from(Value::Object(native)) else {
                        unreachable!()
                    };
                    exact.set(&key.into(), value);
                    for (key, field) in fields {
                        exact.set(&key.into(), field.into_legacy());
                    }
                    return Self::Historical(PyValue::Dict(exact));
                }
            }
        }
        Self::Native(Value::Object(native))
    }

    pub(crate) fn array(items: impl IntoIterator<Item = Self>) -> Self {
        let mut native = Vec::new();
        let mut items = items.into_iter();
        for item in items.by_ref() {
            match item {
                Self::Native(value) => native.push(value),
                Self::Historical(value) => {
                    let mut exact: Vec<_> = native.into_iter().map(PyValue::from).collect();
                    exact.push(value);
                    exact.extend(items.map(Self::into_legacy));
                    return Self::Historical(PyValue::List(exact));
                }
            }
        }
        Self::Native(Value::Array(native))
    }

    pub(crate) fn float(number: f64) -> Self {
        match serde_json::Number::from_f64(number) {
            Some(number) => Self::Native(Value::Number(number)),
            None => Self::Historical(PyValue::Float(number)),
        }
    }

    pub(crate) fn set(&mut self, key: &str, value: Self) {
        match (self, value) {
            (Self::Native(Value::Object(fields)), Self::Native(value)) => {
                fields.insert(key.to_owned(), value);
            }
            (Self::Historical(PyValue::Dict(fields)), value) => {
                fields.set(key, value.into_legacy());
            }
            (record @ Self::Native(Value::Object(_)), Self::Historical(value)) => {
                let Self::Native(native) = std::mem::replace(record, Self::Native(Value::Null))
                else {
                    unreachable!()
                };
                let PyValue::Dict(mut fields) = PyValue::from(native) else {
                    unreachable!()
                };
                fields.set(key, value);
                *record = Self::Historical(PyValue::Dict(fields));
            }
            _ => unreachable!("set requires a JSON object"),
        }
    }

    pub(crate) fn as_ref(&self) -> JsonRef<'_> {
        match self {
            Self::Native(value) => JsonRef::Native(value),
            Self::Historical(value) => JsonRef::Historical(value),
        }
    }

    pub(crate) fn into_legacy(self) -> PyValue {
        match self {
            Self::Native(value) => value.into(),
            Self::Historical(value) => value,
        }
    }

    pub(crate) fn pretty(&self) -> String {
        match self {
            Self::Native(value) => crate::agent_control::pyhelp::dumps_pretty(value),
            Self::Historical(value) => crate::py::dumps_pretty(value),
        }
    }

    pub(crate) fn sorted_pretty(&self) -> String {
        match self {
            Self::Native(value) => crate::agent_control::pyhelp::dumps_sorted_pretty(value),
            Self::Historical(value) => dumps_sorted_pretty(value),
        }
    }

    pub(crate) fn sorted_spaced(&self) -> String {
        match self {
            Self::Native(value) => crate::agent_control::pyhelp::dumps_sorted_unicode(value),
            Self::Historical(value) => dumps_sorted(value),
        }
    }

    pub(crate) fn parse(text: &str) -> Result<Self, pyjson::LoadError> {
        if let Some(native) = native_json(text) {
            return Ok(Self::Native(native));
        }
        let exact = pyjson::loads(text)?;
        Ok(match Value::try_from(&exact) {
            Ok(native) => Self::Native(native),
            Err(_) => Self::Historical(exact),
        })
    }

    pub(crate) fn read(path: &str) -> Result<Self, Raised> {
        Self::parse(&read_json_text(path)?)
            .map_err(|e| Raised::new("json.decoder.JSONDecodeError", &e.to_string()))
    }
}

#[derive(Clone, Copy)]
pub(crate) enum JsonRef<'a> {
    Native(&'a Value),
    Historical(&'a PyValue),
}

impl<'a> JsonRef<'a> {
    pub(crate) fn get(self, key: &str) -> Option<Self> {
        match self {
            Self::Native(value) => value.get(key).map(Self::Native),
            Self::Historical(value) => crate::py::get(value, key).map(Self::Historical),
        }
    }

    pub(crate) fn text(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Native(value) => value.as_str().map(Cow::Borrowed),
            Self::Historical(PyValue::Str(value)) => Some(Cow::Owned(crate::py::text(value))),
            _ => None,
        }
    }

    pub(crate) fn truthy(self) -> bool {
        match self {
            Self::Native(value) => crate::agent_control::pyhelp::truthy(value),
            Self::Historical(value) => value.is_truthy(),
        }
    }

    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::Native(value) => crate::agent_control::pyhelp::type_name(value),
            Self::Historical(value) => value.type_name(),
        }
    }

    pub(crate) fn repr(self) -> String {
        match self {
            Self::Native(value) => crate::agent_control::pyhelp::repr(value),
            Self::Historical(value) => value.repr(),
        }
    }

    pub(crate) fn display(self) -> String {
        self.text().map_or_else(|| self.repr(), Cow::into_owned)
    }

    pub(crate) fn is_object(self) -> bool {
        matches!(
            self,
            Self::Native(Value::Object(_)) | Self::Historical(PyValue::Dict(_))
        )
    }

    pub(crate) fn is_null(self) -> bool {
        matches!(
            self,
            Self::Native(Value::Null) | Self::Historical(PyValue::None)
        )
    }

    pub(crate) fn fields(self) -> Vec<(Cow<'a, str>, Self)> {
        match self {
            Self::Native(Value::Object(fields)) => fields
                .iter()
                .map(|(key, value)| (Cow::Borrowed(key.as_str()), Self::Native(value)))
                .collect(),
            Self::Historical(PyValue::Dict(fields)) => fields
                .iter()
                .map(|(key, value)| {
                    (
                        Cow::Owned(crate::py::text(key)),
                        Self::Historical(value.peel()),
                    )
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn items(self) -> Option<Vec<Self>> {
        match self {
            Self::Native(Value::Array(items)) => Some(items.iter().map(Self::Native).collect()),
            Self::Historical(PyValue::List(items)) => Some(
                items
                    .iter()
                    .map(|value| Self::Historical(value.peel()))
                    .collect(),
            ),
            _ => None,
        }
    }

    pub(crate) fn integer_text(self) -> Result<String, Raised> {
        match self {
            Self::Native(Value::Number(n)) if !n.is_f64() => Ok(n.to_string()),
            Self::Native(Value::Number(n)) => {
                let truncated = trunc_float(n.as_f64().expect("finite JSON float"))?;
                Ok(if truncated == 0.0 { "0".into() } else { format!("{truncated:.0}") })
            }
            Self::Native(Value::Bool(v)) => Ok(u8::from(*v).to_string()),
            Self::Native(Value::String(text)) => parse_integer(text),
            Self::Native(_) => Err(Raised::new(
                "TypeError",
                &format!("int() argument must be a string, a bytes-like object or a real number, not '{}'", self.type_name()),
            )),
            Self::Historical(value) => integer_text(value),
        }
    }

    pub(crate) fn to_owned(self) -> OpenJson {
        match self {
            Self::Native(value) => OpenJson::Native(value.clone()),
            Self::Historical(value) => match Value::try_from(value) {
                Ok(native) => OpenJson::Native(native),
                Err(_) => OpenJson::Historical(value.clone()),
            },
        }
    }
}

/// Try the ordinary JSON reader where its numeric decoder preserves the old
/// value. The native parser still validates the syntax, including escapes.
pub(crate) fn native_json(text: &str) -> Option<Value> {
    if native_json_numbers(text) {
        serde_json::from_str(text).ok()
    } else {
        None
    }
}

pub(crate) fn native_json_numbers(text: &str) -> bool {
    let mut bytes = text.as_bytes().iter().copied().peekable();
    let mut offset = 0;
    while let Some(byte) = bytes.next() {
        let start = offset;
        offset += 1;
        match byte {
            b'"' => {
                while let Some(byte) = bytes.next() {
                    offset += 1;
                    if byte == b'"' {
                        break;
                    }
                    if byte == b'\\' && bytes.next().is_some() {
                        offset += 1;
                    }
                }
            }
            b'-' | b'0'..=b'9' => {
                while bytes.next_if(u8::is_ascii_digit).is_some() {
                    offset += 1;
                }
                let integer = &text[start..offset];
                if bytes.next_if_eq(&b'.').is_some() {
                    offset += 1;
                    while bytes.next_if(u8::is_ascii_digit).is_some() {
                        offset += 1;
                    }
                    // The default serde decoder divides the mantissa by a power
                    // of ten. Both operands are exact with at most 15 digits.
                    if offset - start - usize::from(byte == b'-') > 16 {
                        return false;
                    }
                } else if integer == "-0"
                    || (integer.len() >= 19
                        && integer.parse::<i64>().is_err()
                        && integer.parse::<u64>().is_err())
                {
                    return false;
                }
                if matches!(bytes.peek(), Some(b'e' | b'E')) {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

pub(crate) fn read_json_text(path: &str) -> Result<String, Raised> {
    let bytes = std::fs::read(path).map_err(|e| Raised::os(&e, path))?;
    let mut text = String::from_utf8(bytes).map_err(|e| {
        Raised::new(
            "UnicodeDecodeError",
            &pyjson::utf8_error_text(e.as_bytes(), &e.utf8_error()),
        )
    })?;
    if text.contains('\r') {
        text = universal_newlines(&text);
    }
    Ok(text)
}

/// Compatibility for callers which still require the original value API.
pub fn load_open_json(path: &str) -> Result<PyValue, Raised> {
    pyjson::loads(&read_json_text(path)?)
        .map_err(|e| Raised::new("json.decoder.JSONDecodeError", &e.to_string()))
}

/// Text mode read with universal newlines (`open(path, encoding="utf-8").read()`): `\r\n` and `\r` become `\n`.
pub fn read_text(path: &str) -> Result<String, Raised> {
    let bytes = std::fs::read(path).map_err(|e| Raised::os(&e, path))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|e| Raised::new("UnicodeDecodeError", &e.to_string()))?;
    Ok(universal_newlines(text))
}

pub fn universal_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Lines of a text-mode file iteration (`for line in f`): each keeps its `\n` except possibly the last.
pub fn text_lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// `os.path.abspath`.
pub fn abspath(path: &str) -> String {
    let joined = if path.starts_with('/') {
        path.to_string()
    } else {
        format!(
            "{}/{}",
            std::env::current_dir().unwrap_or_default().display(),
            path
        )
    };
    normpath(&joined)
}

/// `os.path.normpath` for an absolute or relative POSIX path.
pub fn normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let initial = if path.starts_with("//") && !path.starts_with("///") {
        2
    } else if path.starts_with('/') {
        1
    } else {
        0
    };
    let mut comps: Vec<&str> = vec![];
    for c in path.split('/') {
        if c.is_empty() || c == "." {
            continue;
        }
        if c != ".."
            || (initial == 0 && comps.is_empty())
            || comps.last().is_some_and(|l| *l == "..")
        {
            comps.push(c);
        } else if !comps.is_empty() {
            comps.pop();
        }
    }
    let body = comps.join("/");
    let out = format!("{}{}", "/".repeat(initial), body);
    if out.is_empty() {
        ".".into()
    } else {
        out
    }
}

/// `os.path.dirname`.
pub fn dirname(path: &str) -> String {
    match path.rfind('/') {
        None => String::new(),
        Some(i) => {
            let head = &path[..=i];
            if head.chars().all(|c| c == '/') {
                head.to_string()
            } else {
                head.trim_end_matches('/').to_string()
            }
        }
    }
}

/// `os.path.basename`.
pub fn basename(path: &str) -> String {
    match path.rfind('/') {
        None => path.to_string(),
        Some(i) => path[i + 1..].to_string(),
    }
}

/// `os.path.join(a, b)`.
pub fn join(a: &str, b: &str) -> String {
    if b.starts_with('/') {
        b.to_string()
    } else if a.is_empty() || a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

pub fn geteuid() -> u32 {
    unsafe { libc::geteuid() }
}

fn exists(p: &str) -> bool {
    std::fs::metadata(p).is_ok()
}

/// `os.makedirs(path, mode=mode, exist_ok=True)`.
pub fn makedirs(path: &str, mode: u32) -> Result<(), Raised> {
    use std::os::unix::fs::DirBuilderExt;
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => return Ok(()),
        Ok(_) => {
            return Err(Raised::new(
                "FileExistsError",
                &format!("[Errno 17] File exists: {}", repr(path)),
            ))
        }
        Err(_) => {}
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(mode)
        .create(path)
        .map_err(|e| Raised::os(&e, path))
}

/// `blackbox_eta.makedirs_as_ancestor_owner(path, mode=0o775)`: the chain is made and, when running as root, every
/// directory this call made gets the owner of the nearest pre-existing ancestor. Returns the directories it made
/// (deepest first).
pub fn makedirs_as_ancestor_owner(path: &str) -> Result<Vec<String>, Raised> {
    let path = abspath(path);
    let mut missing = vec![];
    let mut probe = path.clone();
    while !exists(&probe) {
        missing.push(probe.clone());
        let parent = dirname(&probe);
        if parent == probe {
            break;
        }
        probe = parent;
    }
    makedirs(&path, 0o775)?;
    if missing.is_empty() {
        return Ok(vec![]);
    }
    let Ok(st) = std::fs::metadata(&probe) else {
        return Ok(missing);
    };
    let (uid, gid) = (st.uid(), st.gid());
    if geteuid() != 0 {
        return Ok(missing);
    }
    for d in missing.iter().rev() {
        if let Ok(m) = std::fs::metadata(d) {
            if m.uid() != uid {
                let _ = std::os::unix::fs::chown(d, Some(uid), Some(gid));
            }
        }
    }
    Ok(missing)
}

/// `blackbox_eta.inherit_dir_owner(path, parent)`: as root, give `path` the owner of `parent`. True when it changed.
pub fn inherit_dir_owner(path: &str, parent: &str) -> bool {
    if geteuid() != 0 {
        return false;
    }
    let (Ok(st), Ok(pm)) = (std::fs::metadata(parent), std::fs::metadata(path)) else {
        return false;
    };
    if pm.uid() != st.uid() {
        return std::os::unix::fs::chown(path, Some(st.uid()), Some(st.gid())).is_ok();
    }
    false
}

/// Write `body` to `path + ".tmp"`, fsync, `os.replace` onto `path`.
pub fn write_atomic(path: &str, body: &str) -> Result<(), Raised> {
    let tmp = format!("{path}.tmp");
    {
        let mut f = std::fs::File::create(&tmp).map_err(|e| Raised::os(&e, &tmp))?;
        f.write_all(body.as_bytes())
            .map_err(|e| Raised::os(&e, &tmp))?;
        f.sync_all().map_err(|e| Raised::os(&e, &tmp))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| Raised::os(&e, path))
}

/// `open(path, "a").write(text)`.
pub fn append(path: &str, text: &str) -> Result<(), Raised> {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| Raised::os(&e, path))?;
    f.write_all(text.as_bytes())
        .map_err(|e| Raised::os(&e, path))
}

/// `open(path, "w").write(text)`.
pub fn write(path: &str, text: &str) -> Result<(), Raised> {
    std::fs::write(path, text).map_err(|e| Raised::os(&e, path))
}

pub fn is_file(p: &str) -> bool {
    Path::new(p).is_file()
}
pub fn is_dir(p: &str) -> bool {
    Path::new(p).is_dir()
}

/// `sorted(os.listdir(d))` (names compared by code points, as Python compares `str`).
pub fn listdir_sorted(d: &str) -> Result<Vec<String>, Raised> {
    let rd = std::fs::read_dir(d).map_err(|e| Raised::os(&e, d))?;
    let mut v: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    Ok(v)
}

pub fn int(n: i64) -> PyValue {
    PyValue::int(n)
}
pub fn st(t: &str) -> PyValue {
    PyValue::str(t)
}

/// Python `int(text)` (BigInt-free; values outside i64 are refused).
pub fn py_int_text(text: &str) -> Option<i64> {
    let t: String = text
        .chars()
        .map(|c| {
            decimal_digit(c)
                .map(|d| char::from_digit(d, 10).unwrap())
                .unwrap_or(c)
        })
        .collect();
    argp::py_int(&t)
}

/// Prints the `self-test` check list the way every blackbox self-test does (`  [PASS] name`).
pub fn print_checks(checks: &[(String, bool)]) -> bool {
    let mut o = std::io::stdout().lock();
    let mut ok = true;
    for (name, passed) in checks {
        let _ = writeln!(o, "  [{}] {}", if *passed { "PASS" } else { "FAIL" }, name);
        ok = ok && *passed;
    }
    ok
}

/// A scratch directory under the system temporary directory (`tempfile.TemporaryDirectory()`), removed on drop.
pub struct TempDir(pub String);
impl TempDir {
    pub fn new() -> TempDir {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::var("TMPDIR")
            .ok()
            .filter(|t| !t.is_empty() && is_dir(t))
            .unwrap_or_else(|| "/tmp".into());
        loop {
            let n = N.fetch_add(1, Ordering::SeqCst);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0);
            let p = format!("{base}/tmp{}{:x}{n}", std::process::id(), nanos);
            if std::fs::create_dir(&p).is_ok() {
                return TempDir(p);
            }
        }
    }
    pub fn path(&self) -> &str {
        &self.0
    }
}
impl Default for TempDir {
    fn default() -> Self {
        Self::new()
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
