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

use agent_runtime_support::json::wire::Record;
use recipe_runtime::operation_record::string;

use super::failure::ErrorValue;
use super::wire::Dial;
use super::{
    fetch_http_direct_text_with, FetchFailure, Link, ProxyEnvironment, PyException, UreqDialer,
    SCOPE,
};
use crate::dto::encode_record;
use crate::dto_decode::bind_required;
use crate::tagged::Argument;
use crate::torch_pin::Raised;
use crate::version_api::{parse_request, record as refusal_record, Request};
use agent_runtime_support::json::call::{required, Param, Signature};
use recipe_runtime::error::Error as OperationError;
use recipe_runtime::error::ErrorKind;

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

fn dto(value: &Argument) -> Record {
    encode_record(value).unwrap_or(Record::Null)
}

/// An argument or attribute value; a wrapped exception is written as the saved originals write it, `["exception", {...}]`.
fn error_value(value: &ErrorValue) -> Record {
    match value {
        ErrorValue::Plain(plain) => dto(plain),
        ErrorValue::Scalar(scalar) => scalar.dto(),
        ErrorValue::Json(value) => crate::dto::encode_json(value),
        ErrorValue::Exception(error) => {
            Record::Array(vec![string("exception"), exception_value(error)])
        }
        ErrorValue::HttpMessage(items) => super::failure::http_message_dto(items),
        ErrorValue::Tuple(members) => Record::Array(vec![
            string("tuple"),
            Record::Array(members.iter().map(error_value).collect()),
        ]),
    }
}

/// One exception of a chain as the saved originals write it (`next` carries the cause or context).
fn exception_value(error: &PyException) -> Record {
    let mut row = Record::Object(Vec::new());
    row.set("type", string(error.class()));
    row.set("module", string(error.module));
    row.set("message", string(&error.message));
    row.set(
        "args",
        Record::Array(error.args.iter().map(error_value).collect()),
    );
    row.set(
        "suppress_context",
        Record::Bool(matches!(error.link, Some(Link::Cause(_)))),
    );
    row.set(
        "relation",
        match &error.link {
            Some(Link::Cause(_)) => string("cause"),
            Some(Link::Context(_)) => string("context"),
            None => Record::Null,
        },
    );
    if !error.attributes.is_empty() {
        let mut attributes = Record::Object(Vec::new());
        for name in CAPTURED_ATTRIBUTES {
            if let Some((_, value)) = error.attributes.iter().find(|(known, _)| *known == name) {
                attributes.set(name, error_value(value));
            }
        }
        row.set("attributes", attributes);
    }
    if let Some(headers) = &error.http_headers {
        row.set(
            "http_headers",
            Record::Array(
                headers
                    .iter()
                    .map(|(name, value)| Record::Array(vec![string(name), string(value)]))
                    .collect(),
            ),
        );
    }
    if let Some(Link::Cause(next) | Link::Context(next)) = &error.link {
        row.set("next", exception_value(next));
    }
    row
}

struct FetchReport {
    request: Request,
    scope: &'static str,
    outcome: Result<String, FetchFailure>,
}

impl FetchReport {
    /// Project the typed outcome at the JSONL compatibility boundary. IDs, argument
    /// DTOs and exception leaves use the existing codec for Python-shaped values.
    fn into_record(self) -> Record {
        let mut row = Record::Object(Vec::new());
        row.set("id", self.request.id);
        match self.outcome {
            Ok(text) => {
                row.set("kind", string("value"));
                row.set("value", crate::dto::wire_tag("str", string(&text)));
            }
            Err(FetchFailure::Raised(error)) => {
                row.set("kind", string("exception"));
                row.set("exception", exception_value(&error));
            }
            Err(FetchFailure::OutOfScope(refusal)) => {
                row.set("kind", string("out_of_scope"));
                row.set("boundary", string(refusal.boundary));
                row.set("detail", string(&refusal.detail));
            }
            Err(FetchFailure::Transport(failure)) => {
                row.set("kind", string("transport_failure"));
                row.set("phase", string(failure.phase));
                row.set("detail", string(&failure.detail));
            }
        }
        row.set("scope", string(self.scope));
        row.set("stdout", string(""));
        row.set("stderr", string(""));
        row.set("args_after", dto(&Argument::List(self.request.args)));
        row.set("kwargs_after", dto(&Argument::Dict(self.request.kwargs)));
        row
    }
}

struct FetchRequest {
    url: String,
}

impl FetchRequest {
    /// These services have their own request error wording for one positional or keyword.
    fn bind(
        request: &Request,
        function: &'static str,
    ) -> Result<Result<Self, FetchFailure>, String> {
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
    line: &[u8],
    service: &Service,
    fetch: &dyn Fn(&str) -> Result<String, FetchFailure>,
) -> Record {
    let request = match parse_request(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let refuse = |message: &str| {
        refusal_record(
            request.id.clone(),
            Err(Raised::builtin(ErrorKind::Request, message)),
            &request.args,
            &request.kwargs,
        )
    };
    if request.operation != service.operation {
        return refuse(&format!(
            "operation must be '{}', not {}",
            service.operation,
            agent_runtime_support::repr_text::exact::repr_str(&request.operation)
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

fn plain_url(argument: &Argument) -> Result<String, FetchFailure> {
    match argument {
        Argument::Str(text) => text.as_str().map(str::to_owned).ok_or_else(|| {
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
pub fn answer_with(line: &[u8], proxies: &ProxyEnvironment, dialer: &dyn Dial) -> Record {
    answer_request(line, &HTTP_DIRECT, &|url| {
        fetch_http_direct_text_with(url, proxies, dialer)
    })
}

/// Answers one request line in this process's environment over real connections.
pub fn answer(line: &[u8]) -> Record {
    answer_with(line, &ProxyEnvironment::from_process(), &UreqDialer::new())
}

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each.
pub fn evaluate_jsonl(input: &[u8]) -> Result<Vec<u8>, OperationError> {
    let dialer = UreqDialer::new();
    let proxies = ProxyEnvironment::from_process();
    recipe_runtime::operation_record::evaluate_jsonl(input, |line| {
        answer_with(line, &proxies, &dialer)
    })
}
