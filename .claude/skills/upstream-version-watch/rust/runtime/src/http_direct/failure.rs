//! What can end a direct-HTTP fetch, kept apart by what is claimed about it.
//!
//! * [`PyException`]: an exception the original `fetch` raises (class, module, `str()`, `args`, the captured public attributes, the
//!   headers of an `HTTPError`, and the `__cause__`/`__context__` chain). Built from the CPython `http.client` / `urllib` sources.
//! * [`ScopeRefusal`]: an input or situation this component does not implement. Nothing is claimed about what the original would do.
//! * [`TransportFailure`]: a real socket-level failure. Its Python spelling (`URLError`, `TimeoutError`, ...) was never captured, so it is
//!   reported as what ureq saw and not as a Python exception.
//!
//! The HTTPS fetch (`crate::fetch_https`) shares these types; the constructors at the end of the exceptions ([`url_error`], [`os_error`],
//! [`ssl_cert_verification_error`]) are the ones it needs for the TLS and CONNECT failures it models.

use crate::wire_text;
use crate::WireText;
use agent_runtime_support::encoding::DecodeError;
use recipe_runtime::error::ErrorKind;

use crate::tagged::Argument;
use agent_runtime_support::json::wire::Record;
use num_bigint::BigInt;
use recipe_runtime::operation_record::string;

pub const HTTP_CLIENT_MODULE: &str = "http.client";

/// How an exception links to the next exception of its chain.
#[derive(Clone, Debug)]
pub enum Link {
    /// `__context__` (raised while the other was being handled).
    Context(Box<PyException>),
    /// `__cause__` (`raise ... from other`; it also sets `__suppress_context__`).
    Cause(Box<PyException>),
}

/// An element of an exception's `args` or the value of a captured attribute: a plain value, or another exception (`URLError.args[0]` and
/// `URLError.reason` hold the exception that was wrapped).
#[derive(Clone, Debug)]
pub enum ErrorValue {
    /// An opaque value carried through from a tagged request.
    Plain(Argument),
    Scalar(ErrorScalar),
    /// An open JSON payload forwarded by a resolver.
    Json(Record),
    Exception(Box<PyException>),
    /// An `http.client.HTTPMessage`: the ordered raw header items (duplicates and spelling kept), as the public value
    /// `["http_message", {type, module, raw_items}]`.
    HttpMessage(Vec<(String, String)>),
    /// A tuple of public values (`ContentTooShortError.content` is `(path, HTTPMessage)`).
    Tuple(Vec<ErrorValue>),
}

/// The constructor argument types produced by the HTTP and TLS implementation.
#[derive(Clone, Debug, PartialEq)]
pub enum ErrorScalar {
    Null,
    Text(WireText),
    Integer(BigInt),
    Bytes(Vec<u8>),
}

impl ErrorScalar {
    pub(crate) fn dto(&self) -> Record {
        use crate::dto::{encode_hex, wire_tag};
        match self {
            Self::Null => Record::Array(vec![string("none")]),
            Self::Text(text) => wire_tag("str", Record::String(text.clone())),
            Self::Integer(value) => wire_tag("int", string(&value.to_string())),
            Self::Bytes(bytes) => wire_tag("bytes", string(&encode_hex(bytes))),
        }
    }
}

impl From<ErrorScalar> for ErrorValue {
    fn from(value: ErrorScalar) -> Self {
        Self::Scalar(value)
    }
}

impl ErrorValue {
    pub(crate) fn null() -> Self {
        ErrorScalar::Null.into()
    }

    pub(crate) fn points(value: WireText) -> Self {
        ErrorScalar::Text(value).into()
    }

    pub(crate) fn bytes(value: Vec<u8>) -> Self {
        ErrorScalar::Bytes(value).into()
    }

    pub(crate) fn text(value: &str) -> Self {
        ErrorScalar::Text(wire_text(value)).into()
    }

    pub(crate) fn integer(value: impl Into<BigInt>) -> Self {
        ErrorScalar::Integer(value.into()).into()
    }
}

impl From<Argument> for ErrorValue {
    fn from(value: Argument) -> ErrorValue {
        ErrorValue::Plain(value)
    }
}

/// The public value of an `http.client.HTTPMessage`: `["http_message", {type, module, raw_items}]`, `raw_items` being the ordered
/// `[name, value]` pairs as received.
pub fn http_message_dto(raw_items: &[(String, String)]) -> Record {
    let mut node = Record::Object(Vec::new());
    node.set("type", string("HTTPMessage"));
    node.set("module", string(HTTP_CLIENT_MODULE));
    node.set(
        "raw_items",
        Record::Array(
            raw_items
                .iter()
                .map(|(name, value)| Record::Array(vec![string(name), string(value)]))
                .collect(),
        ),
    );
    Record::Array(vec![string("http_message"), node])
}

/// An exception of the original, with what the selected contract captures of it.
#[derive(Clone, Debug)]
pub struct PyException {
    pub kind: ErrorKind,
    pub module: &'static str,
    pub message: WireText,
    pub args: Vec<ErrorValue>,
    /// Public attributes the contract captures, in any order (the record writes them in the contract's order).
    pub attributes: Vec<(&'static str, ErrorValue)>,
    /// `HTTPError.headers.raw_items()`.
    pub http_headers: Option<Vec<(String, String)>>,
    pub link: Option<Link>,
}

impl PyException {
    fn plain(kind: ErrorKind, module: &'static str, message: &str) -> PyException {
        PyException {
            kind,
            module,
            message: wire_text(message),
            args: vec![ErrorValue::text(message)],
            attributes: Vec::new(),
            http_headers: None,
            link: None,
        }
    }

    /// Raised while `context` was being handled.
    pub fn during(mut self, context: PyException) -> PyException {
        self.link = Some(Link::Context(Box::new(context)));
        self
    }

    /// `raise self from cause`.
    pub fn caused_by(mut self, cause: PyException) -> PyException {
        self.link = Some(Link::Cause(Box::new(cause)));
        self
    }

    pub fn class(&self) -> &'static str {
        self.kind.class()
    }

    /// `isinstance(exception, OSError)` for the classes this component can raise: the ones `urllib`'s `do_open` wraps in `URLError`
    /// (`BadStatusLine` and the other `HTTPException`s are not `OSError`s and pass through unwrapped; `RemoteDisconnected` is both).
    pub fn is_os_error(&self) -> bool {
        matches!(
            self.kind,
            ErrorKind::Io | ErrorKind::RemoteDisconnected | ErrorKind::Certificate
        )
    }

    fn with_attribute(mut self, name: &'static str, value: impl Into<ErrorValue>) -> PyException {
        self.attributes.push((name, value.into()));
        self
    }
}

pub fn http_exception(message: &str) -> PyException {
    PyException::plain(ErrorKind::HttpProtocol, HTTP_CLIENT_MODULE, message)
}

/// `InvalidURL(message)` of `http.client`.
pub fn invalid_url(message: &str) -> PyException {
    PyException::plain(ErrorKind::InvalidUrl, HTTP_CLIENT_MODULE, message)
}

/// `UnicodeEncodeError('ascii', object, start, end, 'ordinal not in range(128)')` as `request.encode('ascii')` raises it in
/// `http.client.HTTPConnection._encode_request`: `object` is the whole text that was encoded (as code points, a lone surrogate included),
/// `start..end` the first run of characters above U+007F. `str()` is built from those fields the way `UnicodeEncodeError.__str__` builds it
/// (one character: its escape and position; a run: the position range) and the constructor arguments and attributes carry the same fields.
pub fn ascii_encode_error(object: &[u32], start: usize, end: usize) -> PyException {
    const REASON: &str = "ordinal not in range(128)";
    let escaped = |point: u32| match point {
        0..=0xFF => format!("\\x{point:02x}"),
        0x100..=0xFFFF => format!("\\u{point:04x}"),
        _ => format!("\\U{point:08x}"),
    };
    let message = if end - start == 1 {
        format!(
            "'ascii' codec can't encode character '{}' in position {start}: {REASON}",
            escaped(object[start])
        )
    } else {
        format!(
            "'ascii' codec can't encode characters in position {start}-{}: {REASON}",
            end - 1
        )
    };
    let text = || ErrorScalar::Text(WireText::from_code_points(object.to_vec()));
    PyException {
        kind: ErrorKind::TextEncode,
        module: "builtins",
        message: wire_text(&message),
        args: vec![
            ErrorValue::text("ascii"),
            text().into(),
            ErrorValue::integer(start),
            ErrorValue::integer(end),
            ErrorValue::text(REASON),
        ],
        attributes: vec![
            ("reason", ErrorValue::text(REASON)),
            ("encoding", ErrorValue::text("ascii")),
            ("object", text().into()),
            ("start", ErrorValue::integer(start)),
            ("end", ErrorValue::integer(end)),
        ],
        http_headers: None,
        link: None,
    }
}

/// `LineTooLong(line_type)`.
pub fn line_too_long(line_type: &str, limit: usize) -> PyException {
    PyException::plain(
        ErrorKind::LineTooLong,
        HTTP_CLIENT_MODULE,
        &format!("got more than {limit} bytes when reading {line_type}"),
    )
}

/// `UnknownProtocol(version)`.
pub fn unknown_protocol(version: &str) -> PyException {
    PyException::plain(ErrorKind::UnknownProtocol, HTTP_CLIENT_MODULE, version)
}

/// `BadStatusLine(line)`; an empty line is shown as its repr, as `BadStatusLine.__init__` does.
pub fn bad_status_line(line: &str) -> PyException {
    let shown = if line.is_empty() { "''" } else { line };
    PyException::plain(ErrorKind::BadStatusLine, HTTP_CLIENT_MODULE, shown)
        .with_attribute("line", ErrorValue::text(shown))
}

/// `RemoteDisconnected("Remote end closed connection without response")`: a `ConnectionResetError` that is also a `BadStatusLine`.
pub fn remote_disconnected() -> PyException {
    let mut error = PyException::plain(
        ErrorKind::RemoteDisconnected,
        HTTP_CLIENT_MODULE,
        "Remote end closed connection without response",
    );
    error = without_os_error_detail(error);
    error.with_attribute("line", ErrorValue::text("''"))
}

/// The four `OSError` attributes of an exception raised with a message only (`errno`, `strerror`, `filename`, `filename2` are all `None`).
fn without_os_error_detail(error: PyException) -> PyException {
    ["errno", "strerror", "filename", "filename2"]
        .into_iter()
        .fold(error, |error, name| {
            error.with_attribute(name, ErrorScalar::Null)
        })
}

/// `IncompleteRead(partial, expected)`.
pub fn incomplete_read(partial: Vec<u8>, expected: Option<BigInt>) -> PyException {
    let detail = match &expected {
        Some(more) => format!(", {more} more expected"),
        None => String::new(),
    };
    let message = format!("IncompleteRead({} bytes read{detail})", partial.len());
    PyException {
        kind: ErrorKind::IncompleteRead,
        module: HTTP_CLIENT_MODULE,
        message: wire_text(&message),
        args: vec![ErrorScalar::Bytes(partial.clone()).into()],
        attributes: vec![
            ("partial", ErrorScalar::Bytes(partial).into()),
            (
                "expected",
                expected
                    .map_or(ErrorScalar::Null, ErrorScalar::Integer)
                    .into(),
            ),
        ],
        http_headers: None,
        link: None,
    }
}

pub fn value_error(message: &str) -> PyException {
    PyException::plain(ErrorKind::Value, "builtins", message)
}

/// The `UnicodeDecodeError` of `bytes.decode("utf-8")` for the failure `std::str::from_utf8` reported on `object`.
pub fn utf8_decode_error(object: &[u8], failure: &DecodeError) -> PyException {
    let start = failure.range.start;
    let end = failure.range.end;
    let reason = crate::textfile::decode_reason(failure.reason);
    PyException {
        kind: ErrorKind::TextDecode,
        module: "builtins",
        message: wire_text(&failure.to_string()),
        args: vec![
            ErrorValue::text("utf-8"),
            ErrorScalar::Bytes(object.to_vec()).into(),
            ErrorValue::integer(start),
            ErrorValue::integer(end),
            ErrorValue::text(reason),
        ],
        attributes: vec![
            ("reason", ErrorValue::text(reason)),
            ("encoding", ErrorValue::text("utf-8")),
            ("object", ErrorScalar::Bytes(object.to_vec()).into()),
            ("start", ErrorValue::integer(start)),
            ("end", ErrorValue::integer(end)),
        ],
        http_headers: None,
        link: None,
    }
}

/// `urllib.error.HTTPError(url, code, msg, hdrs, fp)` as the selected contract captures it (the live `fp` object is not modelled).
pub fn http_error(url: &str, code: u16, reason: &str, headers: &[(String, String)]) -> PyException {
    let attributes = vec![
        ("errno", ErrorScalar::Null.into()),
        ("strerror", ErrorScalar::Null.into()),
        ("filename", ErrorValue::text(url)),
        ("filename2", ErrorScalar::Null.into()),
        ("code", ErrorValue::integer(code)),
        ("url", ErrorValue::text(url)),
        ("reason", ErrorValue::text(reason)),
    ];
    PyException {
        kind: ErrorKind::HttpStatus,
        module: "urllib.error",
        message: wire_text(&format!("HTTP Error {code}: {reason}")),
        args: Vec::new(),
        attributes,
        http_headers: Some(headers.to_vec()),
        link: None,
    }
}

/// The `[SSL: CERTIFICATE_VERIFY_FAILED]` text CPython 3.12.3's `_ssl.c` builds, with the source line number of that interpreter's
/// build (the frozen profile of the saved originals; this port never runs `_ssl.c`).
const SSL_SITE: &str = "(_ssl.c:1000)";

/// `ssl.SSLCertVerificationError` as CPython 3.12.3 reports a failed certificate check: `verify_code` is the X.509 verify result number and
/// `verify_message` its text, which the caller derives from the TLS error and the real host.
pub fn ssl_cert_verification_error(verify_code: i64, verify_message: &str) -> PyException {
    const REASON: &str = "CERTIFICATE_VERIFY_FAILED";
    let text = format!("[SSL: {REASON}] certificate verify failed: {verify_message} {SSL_SITE}");
    PyException {
        kind: ErrorKind::Certificate,
        module: "ssl",
        message: wire_text(&text),
        args: vec![ErrorValue::integer(1), ErrorValue::text(&text)],
        attributes: Vec::new(),
        http_headers: None,
        link: None,
    }
    .with_attribute("errno", ErrorValue::integer(1))
    .with_attribute("strerror", ErrorValue::text(&text))
    .with_attribute("filename", ErrorScalar::Null)
    .with_attribute("filename2", ErrorScalar::Null)
    .with_attribute("reason", ErrorValue::text(REASON))
    .with_attribute("verify_code", ErrorValue::integer(verify_code))
    .with_attribute("verify_message", ErrorValue::text(verify_message))
    .with_attribute("library", ErrorValue::text("SSL"))
}

/// `OSError(message)`: the exception `http.client` raises for a failed CONNECT tunnel.
pub fn os_error(message: &str) -> PyException {
    without_os_error_detail(PyException::plain(ErrorKind::Io, "builtins", message))
}

/// `urllib.error.URLError(reason)` raised inside the `except OSError` of `do_open`: its only argument and its `reason` are the wrapped
/// exception, which is also its `__context__`.
pub fn url_error(reason: PyException) -> PyException {
    let shown = reason
        .message
        .as_str()
        .map(str::to_owned)
        .expect("the messages this component builds are valid UTF-8");
    let message = format!("<urlopen error {shown}>");
    let mut error = PyException {
        kind: ErrorKind::Url,
        module: "urllib.error",
        message: wire_text(&message),
        args: vec![ErrorValue::Exception(Box::new(reason.clone()))],
        attributes: Vec::new(),
        http_headers: None,
        link: None,
    };
    for name in ["errno", "strerror", "filename", "filename2"] {
        error = error.with_attribute(name, ErrorScalar::Null);
    }
    error
        .with_attribute("reason", ErrorValue::Exception(Box::new(reason.clone())))
        .during(reason)
}

/// An input form or situation outside the implemented direct-HTTP scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeRefusal {
    /// Stable machine name of the boundary.
    pub boundary: &'static str,
    pub detail: String,
}

/// A real I/O failure of the transport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportFailure {
    /// `connect`, `send` or `receive`.
    pub phase: &'static str,
    pub detail: String,
}

/// The ways a fetch ends without a text.
#[derive(Clone, Debug)]
pub enum FetchFailure {
    /// Boxed: an exception with its chain is large next to the other two variants.
    Raised(Box<PyException>),
    OutOfScope(ScopeRefusal),
    Transport(TransportFailure),
}

pub type Fetched<T> = Result<T, FetchFailure>;

impl From<PyException> for FetchFailure {
    fn from(error: PyException) -> FetchFailure {
        FetchFailure::Raised(Box::new(error))
    }
}

impl From<TransportFailure> for FetchFailure {
    fn from(failure: TransportFailure) -> FetchFailure {
        FetchFailure::Transport(failure)
    }
}

/// A refusal of the scope boundary `boundary`.
pub fn out_of_scope(boundary: &'static str, detail: impl Into<String>) -> FetchFailure {
    FetchFailure::OutOfScope(ScopeRefusal {
        boundary,
        detail: detail.into(),
    })
}
