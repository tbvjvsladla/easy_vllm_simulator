//! `fetch_json` and `main` of `resolve_wheel.py` as a JSON-lines service (the ABI is `ABI.md` of the R38 work): one request per line, one record per
//! request, in the typed-value conventions of the earlier owner services (the collision-free DTO of [`crate::dto`]).
//!
//! **Request** `{schema?, id, operation, args_dto?, kwargs_dto?, globals?}`: `operation` is `resolve_wheel.fetch_json` or `resolve_wheel.main`; the
//! arguments are bound as CPython binds them (so a wrong count or keyword is the interpreter's `TypeError`, raised by the call); `globals` may declare
//! `argv` (the list `main` parses; it defaults to `["resolve_wheel.py"]`) and `API`, which must equal the source's constant (it is never replaced).
//!
//! **Record** `{schema, id, kind, ...}` where `kind` is `value` (`value` DTO, `return_aliases` always empty: neither function returns an object it
//! was given), `exception` (`exception`: the typed exception graph below), `out_of_scope` (a named boundary of this component), `transport_failure`
//! (a socket failure whose Python spelling was not captured) or `request_error` (the call was not made). Every record carries `phase`,
//! `owner_call_attempted`, `args_after`, `kwargs_after`, `globals_after` and the business `stdout` / `stderr` (what `main` wrote; empty for `fetch_json`).
//!
//! **Exception graph** (the schema of the saved originals): `{type, module, message, args, suppress_context, relation, attributes, frames, constructor?,
//! http_headers?, next?}`. `args` and attribute values are DTOs, or `["exception", row]` for a wrapped exception; `attributes` lists the captured
//! names in the original order; `relation` is `cause`, `context` or null and `next` carries the linked exception; `http_headers` is the ordered header
//! list of an `HTTPError`. `frames` is always empty: interpreter stack frames inside the original's collector are auxiliary, not business values.

use crate::protocol_record::read_line;
use crate::tagged::{Argument, ArgumentMap};
use agent_runtime_support::json::wire::Text;

use recipe_runtime::error::Error as OperationError;
use recipe_runtime::error::ErrorKind;

use crate::dto::{encode_record, wire_tag};
use crate::dto_decode::{bind_required, decode_optional_record_call};
use crate::http_direct::failure::ErrorValue;
use crate::http_direct::{Link, PyException};
use crate::ngc_cli::machine_name;
use crate::runtime_patch::StdioProfile;
use crate::thrown::Done;
use crate::wheel_fetch::{fetch_json_process, url_text, FetchError};
use crate::wheel_main::{main, Stop, WheelWorld, PROGRAM};

use agent_runtime_support::json::call::{required, Param, Signature};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::exact::repr_code_points;
use recipe_runtime::operation_record::{object, string};

pub const SCHEMA: &str = "resolve_wheel-api/1";
pub const MODULE: &str = "resolve_wheel";
/// The module constant as the original spells it (a `str.format` template).
pub const API_TEMPLATE: &str = "https://api.github.com/repos/vllm-project/vllm/releases/tags/v{v}";

/// The attributes an exception row lists, in the order the original's observer reads them.
const ATTRIBUTE_ORDER: [&str; 34] = [
    "name",
    "obj",
    "path",
    "errno",
    "strerror",
    "filename",
    "filename2",
    "code",
    "message",
    "field",
    "url",
    "reason",
    "line",
    "partial",
    "expected",
    "encoding",
    "object",
    "start",
    "end",
    "msg",
    "doc",
    "pattern",
    "pos",
    "lineno",
    "colno",
    "verify_code",
    "verify_message",
    "library",
    "content",
    "context",
    "context_mark",
    "problem",
    "problem_mark",
    "note",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    FetchJson,
    Main,
}

impl Operation {
    fn named(name: &str) -> Option<Operation> {
        match name {
            "fetch_json" => Some(Operation::FetchJson),
            "main" => Some(Operation::Main),
            _ => None,
        }
    }

    fn signature(self) -> Signature {
        const URL: &[Param] = &[required("url")];
        const NOTHING: &[Param] = &[];
        match self {
            Operation::FetchJson => Signature {
                name: "fetch_json",
                params: URL,
                rest: false,
            },
            Operation::Main => Signature {
                name: "main",
                params: NOTHING,
                rest: false,
            },
        }
    }
}

/// `resolve_wheel.function`: the operation, or why the request cannot be answered.
pub fn resolve_operation(operation: &str) -> Result<Operation, String> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    if module != MODULE {
        return Err(format!("No module named '{module}'"));
    }
    Operation::named(name).ok_or_else(|| format!("module '{module}' has no attribute '{name}'"))
}

fn plain_dto(value: &Argument) -> Record {
    encode_record(value).unwrap_or(Record::Null)
}

fn error_value(value: &ErrorValue, from_none: bool) -> Record {
    match value {
        ErrorValue::Plain(plain) => plain_dto(plain),
        ErrorValue::Scalar(scalar) => scalar.dto(),
        ErrorValue::Json(value) => crate::dto::encode_json(value),
        ErrorValue::Exception(error) => {
            Record::Array(vec![string("exception"), exception_row(error, from_none)])
        }
        ErrorValue::HttpMessage(items) => crate::http_direct::failure::http_message_dto(items),
        ErrorValue::Tuple(members) => Record::Array(vec![
            string("tuple"),
            Record::Array(
                members
                    .iter()
                    .map(|member| error_value(member, from_none))
                    .collect(),
            ),
        ]),
    }
}

/// The attributes of `error` the observer lists, with the two an `HTTPError` has through its file-object base (`name`, and `msg` = its reason).
fn captured_attributes(error: &PyException) -> Vec<(&'static str, ErrorValue)> {
    let mut attributes: Vec<(&'static str, ErrorValue)> = error.attributes.clone();
    if error.kind == ErrorKind::HttpStatus {
        attributes.push(("name", ErrorValue::text("<urllib response>")));
        if let Some((_, reason)) = error.attributes.iter().find(|(name, _)| *name == "reason") {
            attributes.push(("msg", reason.clone()));
        }
    }
    attributes
}

fn attribute_of<'a>(error: &'a PyException, name: &str) -> Option<&'a ErrorValue> {
    error
        .attributes
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, value)| value)
}

/// The `constructor` member of the classes whose constructor needs more than the message.
fn constructor_of(error: &PyException) -> Option<Record> {
    let fields = |names: &[&str]| -> Option<Record> {
        let mut row = Record::Object(Vec::new());
        for name in names {
            row.set(name, error_value(attribute_of(error, name)?, false));
        }
        Some(row)
    };
    let kind = string(error.class());
    match error.kind {
        ErrorKind::Exit(_) => Some(object([
            ("kind", kind),
            (
                "args",
                Record::Array(
                    error
                        .args
                        .iter()
                        .map(|value| error_value(value, false))
                        .collect(),
                ),
            ),
            (
                "code",
                attribute_of(error, "code").map_or(Record::Null, |value| error_value(value, false)),
            ),
        ])),
        ErrorKind::TextDecode | ErrorKind::TextEncode => Some(object([
            ("kind", kind),
            (
                "fields",
                fields(&["encoding", "object", "start", "end", "reason"])?,
            ),
        ])),
        ErrorKind::BinaryLayout if error.module == "re" => Some(object([
            ("kind", kind),
            ("module", string("re")),
            ("fields", fields(&["msg", "pattern", "pos"])?),
        ])),
        ErrorKind::ContractViolation => Some(object([
            ("kind", kind),
            ("module", string(error.module)),
            ("fields", fields(&["code", "message", "field"])?),
        ])),
        ErrorKind::YamlScanner
        | ErrorKind::YamlParser
        | ErrorKind::YamlComposer
        | ErrorKind::YamlConstructor => Some(object([
            ("kind", kind),
            ("module", string(error.module)),
            (
                "fields",
                fields(&["context", "context_mark", "problem", "problem_mark", "note"])?,
            ),
        ])),
        ErrorKind::JsonDecode => Some(object([
            ("kind", kind),
            ("fields", fields(&["msg", "doc", "pos"])?),
        ])),
        _ => None,
    }
}

/// One exception of the graph; `from_none` marks an exception raised `from None` (its context is suppressed and absent).
pub fn exception_row(error: &PyException, from_none: bool) -> Record {
    let (relation, next) = match &error.link {
        Some(Link::Cause(next)) => (string("cause"), Some(next)),
        Some(Link::Context(next)) => (string("context"), Some(next)),
        None => (Record::Null, None),
    };
    let mut row = Record::Object(Vec::new());
    row.set("type", string(error.class()));
    row.set("module", string(error.module));
    row.set("message", string(&error.message));
    row.set(
        "args",
        Record::Array(
            error
                .args
                .iter()
                .map(|value| error_value(value, false))
                .collect(),
        ),
    );
    row.set(
        "suppress_context",
        Record::Bool(from_none || matches!(error.link, Some(Link::Cause(_)))),
    );
    row.set("relation", relation);
    let captured = captured_attributes(error);
    let mut attributes = Record::Object(Vec::new());
    for name in ATTRIBUTE_ORDER {
        if let Some((_, value)) = captured.iter().find(|(known, _)| *known == name) {
            attributes.set(name, error_value(value, false));
        }
    }
    row.set("attributes", attributes);
    row.set("frames", Record::Array(Vec::new()));
    if let Some(constructor) = constructor_of(error) {
        row.set("constructor", constructor);
    }
    if let Some(headers) = &error.http_headers {
        let pairs = headers
            .iter()
            .map(|(name, value)| Record::Array(vec![string(name), string(value)]))
            .collect();
        row.set("http_headers", Record::Array(pairs));
    }
    if let Some(next) = next {
        row.set("next", exception_row(next, false));
    }
    row
}

/// `SystemExit(code)` as `sys.exit(code)` and argparse raise it.
fn system_exit(code: i32) -> PyException {
    PyException {
        kind: ErrorKind::Exit(code),
        module: "builtins",
        message: code.to_string(),
        args: vec![ErrorValue::integer(code)],
        attributes: vec![("code", ErrorValue::integer(code))],
        http_headers: None,
        link: None,
    }
}

/// How a call ended, before it is written as a record.
enum Ended {
    Value(Record),
    Exception {
        error: Box<PyException>,
        from_none: bool,
    },
    OutOfScope {
        boundary: String,
        detail: String,
    },
    Transport {
        phase: String,
        detail: String,
    },
}

impl From<FetchError> for Ended {
    fn from(error: FetchError) -> Ended {
        match error {
            FetchError::Raised { error, origin } => Ended::Exception {
                error,
                from_none: origin.suppresses_context(),
            },
            FetchError::OutOfScope(refusal) => Ended::OutOfScope {
                boundary: refusal.boundary.to_string(),
                detail: refusal.detail,
            },
            FetchError::Transport(transport) => Ended::Transport {
                phase: transport.phase.to_string(),
                detail: transport.detail,
            },
        }
    }
}

/// What `main` wrote and how it ended.
struct Streams {
    stdout: Vec<u8>,
    stderr: String,
}

/// A console that keeps what `main` writes; no write of it fails.
struct Capture {
    streams: Streams,
}

impl crate::host::Sink for Capture {
    fn out_bytes(&mut self, bytes: &[u8]) -> Done<()> {
        self.streams.stdout.extend_from_slice(bytes);
        Ok(())
    }

    fn err(&mut self, text: &str) -> Done<()> {
        self.streams.stderr.push_str(text);
        Ok(())
    }

    fn parser_help(&mut self, help: &str) {
        self.streams.stdout.extend_from_slice(help.as_bytes());
    }

    fn parser_error(&mut self, usage: &str, message: &str) {
        self.streams.stderr.push_str(usage);
        self.streams.stderr.push_str(message);
    }
}

/// `sys.argv` as a request declares it.
struct Globals {
    argv: Vec<std::ffi::OsString>,
}

fn read_globals(given: Option<&Record>) -> Result<Globals, String> {
    let mut globals = Globals {
        argv: vec![PROGRAM.into()],
    };
    let Some(given) = given else {
        return Ok(globals);
    };
    let Record::Object(members) = given else {
        return Err("globals must be an object".to_string());
    };
    for (key, value) in members {
        if key.as_str() == Some("argv") {
            let Record::Array(items) = value else {
                return Err("argv must be an array of strings".to_string());
            };
            globals.argv = items
                .iter()
                .map(|item| match item {
                    Record::String(text) => crate::gate_cli::record_arg(text),
                    _ => Err("argv must be an array of strings".to_string()),
                })
                .collect::<Result<_, _>>()?;
        } else if key.as_str() == Some("API") {
            let canonical = wire_tag("str", string(API_TEMPLATE));
            if *value != canonical {
                return Err(
                    "API is the source's constant (a str DTO): no other value is modelled"
                        .to_string(),
                );
            }
        } else {
            return Err(format!(
                "globals holds argv and API only: {}",
                repr_code_points(key.code_points(), 0)
            ));
        }
    }
    Ok(globals)
}

fn request_error(id: Record, message: &str) -> Record {
    let mut row = Record::Object(Vec::new());
    row.set("schema", string(SCHEMA));
    row.set("id", id);
    row.set("kind", string("request_error"));
    row.set("message", string(message));
    row.set("phase", string("request"));
    row.set("owner_call_attempted", Record::Bool(false));
    row.set("stdout", string(""));
    row.set("stderr", string(""));
    row
}

fn finish_record(
    id: Record,
    ended: Ended,
    streams: Streams,
    args: &[Argument],
    kwargs: &ArgumentMap,
    globals: &Globals,
) -> Record {
    let mut row = Record::Object(Vec::new());
    row.set("schema", string(SCHEMA));
    row.set("id", id);
    match ended {
        Ended::Value(value) => {
            row.set("kind", string("value"));
            row.set("value", crate::dto::encode_json(&value));
            row.set("return_aliases", Record::Array(Vec::new()));
        }
        Ended::Exception { error, from_none } => {
            row.set("kind", string("exception"));
            row.set("exception", exception_row(&error, from_none));
        }
        Ended::OutOfScope { boundary, detail } => {
            row.set("kind", string("out_of_scope"));
            row.set("boundary", string(&boundary));
            row.set("detail", string(&detail));
        }
        Ended::Transport { phase, detail } => {
            row.set("kind", string("transport_failure"));
            row.set("phase", string(&phase));
            row.set("detail", string(&detail));
        }
    }
    if row.get("phase").is_none() {
        row.set("phase", string("direct_call_attempt"));
    }
    row.set("owner_call_attempted", Record::Bool(true));
    row.set("args_after", plain_dto(&Argument::List(args.to_vec())));
    row.set("kwargs_after", plain_dto(&Argument::Dict(kwargs.clone())));
    row.set(
        "globals_after",
        object([
            (
                "argv",
                Record::Array(
                    globals
                        .argv
                        .iter()
                        .map(|value| crate::gate_cli::path_record(std::path::Path::new(value)))
                        .collect(),
                ),
            ),
            ("API", wire_tag("str", string(API_TEMPLATE))),
        ]),
    );
    row.set(
        "stdout",
        Record::String(
            agent_runtime_support::json::wire::Text::from_os_bytes(&streams.stdout).into_owned(),
        ),
    );
    row.set("stderr", string(&streams.stderr));
    row
}

type ApiFetcher<'a> = &'a dyn Fn(&Text<'static>) -> Result<Record, FetchError>;

fn run_main(globals: &Globals, columns: Option<&str>, fetch: ApiFetcher<'_>) -> (Ended, Streams) {
    let mut capture = Capture {
        streams: Streams {
            stdout: Vec::new(),
            stderr: String::new(),
        },
    };
    let ended = {
        let mut world = WheelWorld {
            host: &mut capture,
            argv: crate::gate_cli::Argv(&globals.argv),
            columns,
            profile: StdioProfile::Default,
            machine: machine_name(),
            fetch: &|url| fetch(&url.to_owned().into()),
        };
        match main(&mut world) {
            Ok(()) => Ended::Value(Record::Null),
            Err(Stop::Exit(code)) => Ended::Exception {
                error: Box::new(system_exit(code)),
                from_none: false,
            },
            Err(Stop::Raised { error, trace }) => Ended::Exception {
                error,
                from_none: trace.suppresses_context(),
            },
            Err(Stop::Rendered(text)) => Ended::OutOfScope {
                boundary: "rendered_report".to_string(),
                detail: text.to_owned(),
            },
            Err(Stop::Refused(refusal)) => Ended::OutOfScope {
                boundary: refusal.boundary.to_string(),
                detail: refusal.detail,
            },
        }
    };
    (ended, capture.streams)
}

/// A request line that passed the shape checks.
struct Request {
    id: Record,
    members: Record,
    args: Vec<Argument>,
    kwargs: ArgumentMap,
}

const REQUEST_MEMBERS: [&str; 6] = [
    "schema",
    "id",
    "operation",
    "args_dto",
    "kwargs_dto",
    "globals",
];

/// Reads one request line; `Err` is the finished record to answer with (the call is not made).
fn parse_line(line: &[u8]) -> Result<Request, Record> {
    let parsed = read_line(line)
        .map_err(|error| request_error(Record::Null, &format!("not JSON: {error}")))?;
    let members @ Record::Object(_) = parsed else {
        return Err(request_error(Record::Null, "the request is not an object"));
    };
    let Some(id) = members.get("id").cloned() else {
        return Err(request_error(Record::Null, "the request has no id"));
    };
    if let Some((key, _)) = members.members().iter().find(|(key, _)| {
        !REQUEST_MEMBERS
            .iter()
            .any(|known| key.as_str() == Some(*known))
    }) {
        return Err(request_error(
            id,
            &format!(
                "the request has a member this service does not take: {}",
                repr_code_points(key.code_points(), 0)
            ),
        ));
    }
    let (args, kwargs) = decode_optional_record_call(&members)
        .map_err(|problem| request_error(id.clone(), &problem))?;
    Ok(Request {
        id,
        members,
        args,
        kwargs,
    })
}

enum BoundOperation {
    FetchJson(Text<'static>),
    Main,
}

/// Answers one request line with `fetch` as the release lookup.
pub fn answer_with(line: &[u8], columns: Option<&str>, fetch: ApiFetcher<'_>) -> Record {
    let request = match parse_line(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    if let Some(schema) = request.members.get("schema") {
        if *schema != string(SCHEMA) {
            return request_error(request.id, &format!("schema must be '{SCHEMA}'"));
        }
    }
    let Some(Record::String(operation)) = request.members.get("operation") else {
        return request_error(request.id, "operation must be a string 'module.function'");
    };
    let operation = match resolve_operation(operation.as_str().unwrap_or_default()) {
        Ok(operation) => operation,
        Err(message) => return request_error(request.id, &message),
    };
    let globals = match read_globals(request.members.get("globals")) {
        Ok(globals) => globals,
        Err(message) => return request_error(request.id, &message),
    };
    let signature = operation.signature();
    let bound = match operation {
        Operation::FetchJson => bind_required(&signature, &request.args, &request.kwargs)
            .map(|[(url, _)]| BoundOperation::FetchJson(url_text(url))),
        Operation::Main => {
            bind_required(&signature, &request.args, &request.kwargs).map(|[]| BoundOperation::Main)
        }
    };
    let (ended, streams) = match bound {
        Err(failure) => (
            Ended::Exception {
                error: Box::new(crate::py_errors::builtin_failure(failure)),
                from_none: false,
            },
            Streams {
                stdout: Vec::new(),
                stderr: String::new(),
            },
        ),
        Ok(operation) => match operation {
            BoundOperation::FetchJson(url) => {
                let ended = match fetch(&url) {
                    Ok(value) => Ended::Value(value),
                    Err(error) => Ended::from(error),
                };
                (
                    ended,
                    Streams {
                        stdout: Vec::new(),
                        stderr: String::new(),
                    },
                )
            }
            BoundOperation::Main => run_main(&globals, columns, fetch),
        },
    };
    finish_record(
        request.id,
        ended,
        streams,
        &request.args,
        &request.kwargs,
        &globals,
    )
}

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each, over real connections.
pub fn evaluate_jsonl(input: &[u8], columns: Option<&str>) -> Result<Vec<u8>, OperationError> {
    evaluate_with(input, columns, &fetch_json_process)
}

/// [`evaluate_jsonl`] over any release lookup (the checks' stand-in, or the real one).
pub fn evaluate_with(
    input: &[u8],
    columns: Option<&str>,
    fetch: ApiFetcher<'_>,
) -> Result<Vec<u8>, OperationError> {
    recipe_runtime::operation_record::evaluate_jsonl(input, |line| {
        answer_with(line, columns, fetch)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wheel_fetch::FetchError;

    fn answer_record(request: &str, fetch: ApiFetcher<'_>) -> Record {
        match answer_with(request.as_bytes(), Some("80"), fetch) {
            record @ Record::Object(_) => record,
            other => panic!("a record object, not {other:?}"),
        }
    }

    fn kind(record: &Record) -> String {
        match record.get("kind") {
            Some(Record::String(text)) => text.as_str().unwrap().to_owned(),
            other => panic!("no kind: {other:?}"),
        }
    }

    fn exception_of(record: &Record) -> &Record {
        match record.get("exception") {
            Some(row @ Record::Object(_)) => row,
            other => panic!("no exception: {other:?}"),
        }
    }

    fn message_of(row: &Record) -> String {
        match row.get("message") {
            Some(Record::String(text)) => text.as_str().unwrap().to_owned(),
            other => panic!("no message: {other:?}"),
        }
    }

    fn unreachable_fetch(_: &Text<'static>) -> Result<Record, FetchError> {
        panic!("no fetch expected")
    }

    #[test]
    fn a_binding_error_is_the_interpreters_type_error_of_the_call() {
        let line = r#"{"id":"a","operation":"resolve_wheel.fetch_json","args_dto":["list",[["str","u"],["none"]]]}"#;
        let record = answer_record(line, &unreachable_fetch);
        assert_eq!(kind(&record), "exception");
        assert_eq!(
            message_of(exception_of(&record)),
            "fetch_json() takes 1 positional argument but 2 were given"
        );
        let line = r#"{"id":"b","operation":"resolve_wheel.fetch_json","args_dto":["list",[["str","u"]]],"kwargs_dto":["dict",[[["str","unexpected"],["none"]]]]}"#;
        let record = answer_record(line, &unreachable_fetch);
        assert_eq!(
            message_of(exception_of(&record)),
            "fetch_json() got an unexpected keyword argument 'unexpected'"
        );
        let record = answer_record(
            r#"{"id":"c","operation":"resolve_wheel.fetch_json"}"#,
            &unreachable_fetch,
        );
        assert_eq!(
            message_of(exception_of(&record)),
            "fetch_json() missing 1 required positional argument: 'url'"
        );
    }

    #[test]
    fn a_keyword_url_reaches_the_fetch_and_the_value_comes_back_typed() {
        let seen = std::cell::RefCell::new(None);
        let fetch = |url: &Text<'static>| -> Result<Record, FetchError> {
            *seen.borrow_mut() = Some(url.clone());
            Ok(Record::Object(vec![(
                "x".to_owned().into(),
                Record::Integer("1".to_owned()),
            )]))
        };
        let record = answer_record(
            r#"{"id":7,"operation":"resolve_wheel.fetch_json","kwargs_dto":["dict",[[["str","url"],["str","u"]]]]}"#,
            &fetch,
        );
        assert_eq!(kind(&record), "value");
        assert_eq!(seen.borrow().clone(), Some(Text::from("u")));
        assert_eq!(
            record.get("value"),
            Some(&plain_dto(&{
                let mut object = ArgumentMap::new();
                object.set("x", Argument::int(1));
                Argument::Dict(object)
            }))
        );
        assert_eq!(record.get("stdout"), Some(&string("")));
    }

    #[test]
    fn main_runs_over_the_declared_argv_and_keeps_its_streams_apart() {
        let release = |_: &Text<'static>| -> Result<Record, FetchError> {
            let name = "vllm-0.32.0+cu129-cp38-abi3-manylinux_2_34_aarch64.whl";
            let asset = Record::Object(vec![(
                "name".to_owned().into(),
                Record::String(name.to_owned().into()),
            )]);
            Ok(Record::Object(vec![(
                "assets".to_owned().into(),
                Record::Array(vec![asset]),
            )]))
        };
        let line = r#"{"id":1,"operation":"resolve_wheel.main","globals":{"argv":["resolve_wheel.sh","0.32.0","--arch","aarch64"]}}"#;
        let record = answer_record(line, &release);
        assert_eq!(kind(&record), "value");
        assert_eq!(
            record.get("value"),
            Some(&Record::Array(vec![string("none")]))
        );
        let Some(Record::String(stdout)) = record.get("stdout") else {
            panic!("stdout")
        };
        assert!(stdout.as_str().unwrap().contains(
            "\"asset_name\": \"vllm-0.32.0+cu129-cp38-abi3-manylinux_2_34_aarch64.whl\""
        ));
        assert_eq!(record.get("stderr"), Some(&string("")));
    }

    #[test]
    fn sys_exit_is_a_system_exit_with_its_constructor_and_a_changed_api_constant_is_refused() {
        let empty =
            |_: &Text<'static>| -> Result<Record, FetchError> { Ok(Record::Object(Vec::new())) };
        let line = r#"{"id":1,"operation":"resolve_wheel.main","globals":{"argv":["resolve_wheel.sh","0.32.0","--arch","aarch64"]}}"#;
        let record = answer_record(line, &empty);
        let row = exception_of(&record);
        assert_eq!(row.get("type"), Some(&string("SystemExit")));
        let Some(constructor @ Record::Object(_)) = row.get("constructor") else {
            panic!("constructor")
        };
        assert_eq!(constructor.get("kind"), Some(&string("SystemExit")));
        assert_eq!(constructor.get("code"), Some(&plain_dto(&Argument::int(4))));
        let Some(Record::String(stderr)) = record.get("stderr") else {
            panic!("stderr")
        };
        assert!(stderr.as_str().unwrap().contains("\"assets\": []"));
        let altered = r#"{"id":2,"operation":"resolve_wheel.main","globals":{"API":["str","https://elsewhere/{v}"]}}"#;
        assert_eq!(
            kind(&answer_record(altered, &unreachable_fetch)),
            "request_error"
        );
        let unknown = r#"{"id":3,"operation":"resolve_wheel.other"}"#;
        assert_eq!(
            kind(&answer_record(unknown, &unreachable_fetch)),
            "request_error"
        );
    }

    #[test]
    fn a_json_error_raised_from_none_is_marked_suppressed_with_its_constructor_fields() {
        let doc = Text::from("{\"x\":[");
        let error = crate::wheel_json::json_decode_error("Expecting value", &doc, 6, 1, 7);
        let row = exception_row(&error, true);
        assert_eq!(row.get("suppress_context"), Some(&Record::Bool(true)));
        assert_eq!(row.get("relation"), Some(&Record::Null));
        assert!(row.get("next").is_none());
        let Some(constructor @ Record::Object(_)) = row.get("constructor") else {
            panic!("constructor")
        };
        assert!(constructor.get("fields").is_some());
        let Some(attributes @ Record::Object(_)) = row.get("attributes") else {
            panic!("attributes")
        };
        let order: Vec<String> = attributes
            .members()
            .iter()
            .map(|(name, _)| name.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(order, ["msg", "doc", "pos", "lineno", "colno"]);
    }

    /// The release lookup of a run whose response body is `body`: the real byte decoding and scanning of `fetch_json`, failure mapping included.
    fn lookup_of_body(
        body: &'static [u8],
    ) -> impl Fn(&Text<'static>) -> Result<Record, FetchError> {
        move |_| crate::wheel_json::loads_bytes(body).map_err(FetchError::from)
    }

    const MAIN_REQUEST: &str = r#"{"id":1,"operation":"resolve_wheel.main","globals":{"argv":["resolve_wheel.sh","0.32.0","--arch","aarch64"]}}"#;
    const FETCH_REQUEST: &str =
        r#"{"id":1,"operation":"resolve_wheel.fetch_json","args_dto":["list",[["str","u"]]]}"#;

    fn suppress_context_of(record: &Record) -> Record {
        exception_of(record)
            .get("suppress_context")
            .cloned()
            .expect("suppress_context")
    }

    #[test]
    fn main_reports_the_context_suppression_of_a_json_error_exactly_as_fetch_json_does() {
        // `raise JSONDecodeError("Expecting value", ...) from None` (every "Expecting value"): context suppressed, no linked exception
        let lookup = lookup_of_body(b"{\"assets\":[");
        let through_main = answer_record(MAIN_REQUEST, &lookup);
        let through_fetch = answer_record(FETCH_REQUEST, &lookup);
        let row = exception_of(&through_main);
        assert_eq!(row.get("type"), Some(&string("JSONDecodeError")));
        assert_eq!(suppress_context_of(&through_main), Record::Bool(true));
        assert_eq!(row.get("relation"), Some(&Record::Null));
        assert!(row.get("next").is_none());
        // the same owner failure reaches the same public graph through both public functions
        assert_eq!(row, exception_of(&through_fetch));
    }

    #[test]
    fn main_does_not_suppress_the_context_of_json_errors_the_interpreter_raises_without_from_none()
    {
        for body in [&b"{\"a\" 1}"[..], b"{} x"] {
            let lookup = lookup_of_body(body.to_vec().leak());
            let through_main = answer_record(MAIN_REQUEST, &lookup);
            assert_eq!(suppress_context_of(&through_main), Record::Bool(false));
            assert_eq!(
                exception_of(&through_main),
                exception_of(&answer_record(FETCH_REQUEST, &lookup))
            );
        }
    }

    #[test]
    fn main_exceptions_of_the_scripts_own_code_and_exits_do_not_suppress_the_context() {
        // `rel.get` on a list: raised by the script itself, not by `fetch_json`
        let list_document = lookup_of_body(b"[]");
        let record = answer_record(MAIN_REQUEST, &list_document);
        assert_eq!(
            exception_of(&record).get("type"),
            Some(&string("AttributeError"))
        );
        assert_eq!(suppress_context_of(&record), Record::Bool(false));
        // `sys.exit(4)`
        let no_assets = lookup_of_body(b"{}");
        let record = answer_record(MAIN_REQUEST, &no_assets);
        assert_eq!(
            exception_of(&record).get("type"),
            Some(&string("SystemExit"))
        );
        assert_eq!(suppress_context_of(&record), Record::Bool(false));
    }
}
