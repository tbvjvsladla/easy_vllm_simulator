//! The JSON-lines service of the direct-HTTP component (`ABI.md` of the R35 stage-B1 work): one request per line
//! `{id, operation, args_dto?, kwargs_dto?}`, one record per request, in the typed-value conventions of the stage-A service
//! (`crate::version_api`), whose request reader and refusal records are reused.
//!
//! Operation: `resolve_torch_pin.fetch_http_direct` with exactly one argument `url` (positional or keyword). The record states which of four
//! things happened (`kind`): `value` (the text), `exception` (the exception the original raises, nested through `next` as the saved
//! originals write it, without the interpreter's frames, which a native implementation does not have), `out_of_scope` (a named boundary of
//! this component), or `transport_failure` (a socket-level failure whose Python spelling was not captured).
//!
//! The record and request handling is shared with the HTTPS fetch service (`crate::fetch_https::jsonl`): a [`Service`] names the operation,
//! the function of the argument-count message and the scope, and the caller supplies the fetch.

use super::failure::ErrorValue;
use super::wire::Dial;
use super::{
    fetch_http_direct_text_with, FetchFailure, Link, ProxyEnvironment, PyException, UreqDialer,
    SCOPE,
};
use crate::dto::encode;
use crate::dto_decode::bind_required;
use agent_runtime_support::json::call::{required, Param, Signature};
use crate::torch_pin::Raised;
use crate::version_api::{parse_request, record as refusal_record, Request};
use agent_runtime_support::text::Failure;
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};

/// The one operation of this service.
pub const OPERATION: &str = "resolve_torch_pin.fetch_http_direct";

/// The attributes the selected contract captures, in the order the saved originals list them.
const CAPTURED_ATTRIBUTES: [&str; 17] = [
    "errno",
    "strerror",
    "filename",
    "filename2",
    "code",
    "url",
    "reason",
    "verify_code",
    "verify_message",
    "library",
    "line",
    "partial",
    "expected",
    "encoding",
    "object",
    "start",
    "end",
];

/// What one request/response service answers for: its operation, the function its argument message names, and its scope.
pub(crate) struct Service {
    pub operation: &'static str,
    pub function: &'static str,
    pub scope: &'static str,
}

const HTTP_DIRECT: Service = Service {
    operation: OPERATION,
    function: "fetch_http_direct",
    scope: SCOPE,
};

fn dto(value: &PyValue) -> PyValue {
    encode(value).unwrap_or(PyValue::None)
}

/// An argument or attribute value; a wrapped exception is written as the saved originals write it, `["exception", {...}]`.
fn error_value(value: &ErrorValue) -> PyValue {
    match value {
        ErrorValue::Plain(plain) => dto(plain),
        ErrorValue::Scalar(scalar) => scalar.dto(),
        ErrorValue::Exception(error) => {
            PyValue::List(vec![PyValue::str("exception"), exception_value(error)])
        }
        ErrorValue::HttpMessage(items) => super::failure::http_message_dto(items),
        ErrorValue::Tuple(members) => PyValue::List(vec![
            PyValue::str("tuple"),
            PyValue::List(members.iter().map(error_value).collect()),
        ]),
    }
}

/// One exception of a chain as the saved originals write it (`next` carries the cause or context).
fn exception_value(error: &PyException) -> PyValue {
    let mut row = PyDict::new();
    row.set("type", PyValue::str(error.class));
    row.set("module", PyValue::str(error.module));
    row.set("message", PyValue::Str(error.message.clone()));
    row.set(
        "args",
        PyValue::List(error.args.iter().map(error_value).collect()),
    );
    row.set(
        "suppress_context",
        PyValue::Bool(matches!(error.link, Some(Link::Cause(_)))),
    );
    row.set(
        "relation",
        match &error.link {
            Some(Link::Cause(_)) => PyValue::str("cause"),
            Some(Link::Context(_)) => PyValue::str("context"),
            None => PyValue::None,
        },
    );
    if !error.attributes.is_empty() {
        let mut attributes = PyDict::new();
        for name in CAPTURED_ATTRIBUTES {
            if let Some((_, value)) = error.attributes.iter().find(|(known, _)| *known == name) {
                attributes.set(name, error_value(value));
            }
        }
        row.set("attributes", PyValue::Dict(attributes));
    }
    if let Some(headers) = &error.http_headers {
        row.set(
            "http_headers",
            PyValue::List(
                headers
                    .iter()
                    .map(|(name, value)| {
                        PyValue::List(vec![PyValue::str(name), PyValue::str(value)])
                    })
                    .collect(),
            ),
        );
    }
    if let Some(Link::Cause(next) | Link::Context(next)) = &error.link {
        row.set("next", exception_value(next));
    }
    PyValue::Dict(row)
}

struct FetchReport {
    request: Request,
    scope: &'static str,
    outcome: Result<String, FetchFailure>,
}

impl FetchReport {
    /// Project the typed outcome at the JSONL compatibility boundary. IDs, argument
    /// DTOs and exception leaves use the existing codec for Python-shaped values.
    fn into_record(self) -> PyValue {
        let mut row = PyDict::new();
        row.set("id", self.request.id);
        match self.outcome {
            Ok(text) => {
                row.set("kind", PyValue::str("value"));
                row.set("value", dto(&PyValue::Str(PyStr::new(&text))));
            }
            Err(FetchFailure::Raised(error)) => {
                row.set("kind", PyValue::str("exception"));
                row.set("exception", exception_value(&error));
            }
            Err(FetchFailure::OutOfScope(refusal)) => {
                row.set("kind", PyValue::str("out_of_scope"));
                row.set("boundary", PyValue::str(refusal.boundary));
                row.set("detail", PyValue::str(&refusal.detail));
            }
            Err(FetchFailure::Transport(failure)) => {
                row.set("kind", PyValue::str("transport_failure"));
                row.set("phase", PyValue::str(failure.phase));
                row.set("detail", PyValue::str(&failure.detail));
            }
        }
        row.set("scope", PyValue::str(self.scope));
        row.set("stdout", PyValue::str(""));
        row.set("stderr", PyValue::str(""));
        row.set("args_after", dto(&PyValue::List(self.request.args)));
        row.set("kwargs_after", dto(&PyValue::Dict(self.request.kwargs)));
        PyValue::Dict(row)
    }
}

struct FetchRequest {
    url: String,
}

impl FetchRequest {
    /// These services have their own request error wording for one positional or keyword.
    fn bind(request: &Request, function: &'static str) -> Result<Result<Self, FetchFailure>, String> {
        const URL: &[Param] = &[required("url")];
        let signature = Signature {
            name: function,
            params: URL,
            rest: false,
        };
        if !matches!((request.args.len(), request.kwargs.len()), (1, 0) | (0, 1)) {
            return Err(format!("{function} takes exactly one argument: url"));
        }
        let [(url, _)] = bind_required(&signature, &request.args, &request.kwargs)
            .map_err(|_| "the only keyword argument is 'url'".to_string())?;
        Ok(plain_url(url).map(|url| Self { url }))
    }
}

/// Answers one request line of `service` with `fetch` as the one function it serves.
pub(crate) fn answer_request(
    line: &PyStr,
    service: &Service,
    fetch: &dyn Fn(&str) -> Result<String, FetchFailure>,
) -> PyValue {
    let request = match parse_request(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let refuse = |message: &str| {
        refusal_record(
            request.id.clone(),
            Err(Raised::builtin("RequestError", message)),
            &request.args,
            &request.kwargs,
        )
    };
    if request.operation != service.operation {
        return refuse(&format!(
            "operation must be '{}', not {}",
            service.operation,
            PyStr::new(&request.operation).repr()
        ));
    }
    let bound = match FetchRequest::bind(&request, service.function) {
        Ok(bound) => bound,
        Err(message) => return refuse(&message),
    };
    let outcome = bound.and_then(|bound| fetch(&bound.url));
    FetchReport {
        request,
        scope: service.scope,
        outcome,
    }
    .into_record()
}

fn plain_url(argument: &PyValue) -> Result<String, FetchFailure> {
    match argument {
        PyValue::Str(text) => text.to_utf8().ok_or_else(|| {
            super::failure::out_of_scope(
                "non_str_url",
                "a str with lone surrogates cannot be sent as a URL by this component",
            )
        }),
        other => Err(super::failure::out_of_scope(
            "non_str_url",
            format!(
                "the URL must be a plain str (got {}); non-str URLs and Request objects are outside this component",
                other.repr()
            ),
        )),
    }
}

/// Answers one request line with the proxy environment and dialer given.
pub fn answer_with(line: &PyStr, proxies: &ProxyEnvironment, dialer: &dyn Dial) -> PyValue {
    answer_request(line, &HTTP_DIRECT, &|url| {
        fetch_http_direct_text_with(url, proxies, dialer)
    })
}

/// Answers one request line in this process's environment over real connections.
pub fn answer(line: &PyStr) -> PyValue {
    answer_with(line, &ProxyEnvironment::from_process(), &UreqDialer::new())
}

/// Every non-blank line of `input` answered in order by `answer`, one JSON line each.
pub(crate) use crate::jsonl_program::evaluate_lines;

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each.
pub fn evaluate_jsonl(input: &[u8]) -> Result<Vec<u8>, Failure> {
    let dialer = UreqDialer::new();
    let proxies = ProxyEnvironment::from_process();
    evaluate_lines(input, &|line| answer_with(line, &proxies, &dialer))
}
