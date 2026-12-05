//! `resolve_guidellm_api`: the Rust-only surface of the release resolver, a separate program so that the
//! `resolve_guidellm` command line keeps answering exactly what the original did.
//!
//! * `evaluate-jsonl` - the functions of the original module as a transport. Each stdin line is
//!   `{id, operation, arguments[, fetch_fixture]}` where `operation` is a Python function name: `version_from_tag`,
//!   `image_ref`, `resolution`, `fetch_latest`, `merge_record`, `main`, `_self_test`. A line yields
//!   `{id, kind: value, value}` or `{id, kind: exception, type, message}`, plus `stderr`/`stdout` when the call wrote to
//!   those streams, and `request` (`{url, method, headers, timeout}`) when the call asked a transport for a release.
//!   Arguments follow the Python signatures (names, defaults and the `TypeError` a wrong call raises). `merge_record`
//!   takes the record path as text (the wire form of a path); an integer file descriptor is not supported. Opt-in:
//!   `arguments_json` (each argument as raw JSON text, decoded separately) and `result_json: true` (the result as
//!   compact ASCII JSON text in `value_json`).
//! * `fetch_fixture` is the injected transport of this program only - it never touches the network: `{response_hex}` is
//!   the body of the answer (hex), `{failure: {type, message}}` the exception the opener raises (an `OSError` class).
//!   The same production `fetch_latest` runs over it. Without a fixture, `fetch_latest` and a `main` that needs the
//!   latest release raise `RuntimeError` - the API never reaches the network. The `opener` argument of the original
//!   (a Python callable) has no wire form and is refused.
//! * `constants` - the module constants as one JSON object, read from this crate.
//! * `native-help` - this list.
use crate::error::ErrorKind;

use crate::cli::{on_large_stack, write_stderr, Streams};
use crate::dataset_prep::Recorder;
use crate::guidellm::Failure;
use crate::guidellm_release::{
    default_record_path, fetch_latest, image_ref, merge_record, os_error_class_named, resolution,
    version_from_tag, ReleaseRequest, ReleaseTransport, API_ORIGIN, DIGEST_SOURCE, IMAGE_HOST,
    RC_ARGS, RC_OK, RC_UNRESOLVED, RECORD_PATH_ENV, REPO_DEFAULT, REQUEST_ACCEPT,
    REQUEST_USER_AGENT,
};
use crate::guidellm_release_cli::main_with;
use crate::guidellm_release_selftest::self_test;
use crate::repeat_api_cli::owner_signature;
use crate::repeat_api_cli::{
    ascii_record, print_failed, record_exception, record_operation_lines, record_result,
    RecordArguments, RequestRow, Signature,
};
use crate::report_support::ReportValue;
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::Record;
use std::cell::RefCell;
use std::io::{Cursor, Read};

const NATIVE_HELP: &str = "resolve_guidellm_api Rust-only commands:\n  resolve_guidellm_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments[, fetch_fixture]} (API differential transport)\n  resolve_guidellm_api constants        the module constants as one JSON object\n  resolve_guidellm_api native-help      this text\n";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[WireText], io: &mut Streams<'_>) -> i32 {
    let status = match args.first().and_then(WireText::to_utf8).as_deref() {
        Some("evaluate-jsonl") if args.len() == 1 => run_jsonl(io),
        Some("constants") if args.len() == 1 => {
            crate::repeat_api_cli::print_text(io, &ascii_record(&constants()).unwrap_or_default())
        }
        Some("native-help") if args.len() == 1 => match io.print_lines(&wire_text(NATIVE_HELP)) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure),
        },
        _ => {
            write_stderr(io, &wire_text(NATIVE_HELP));
            2
        }
    };
    io.finish(status)
}

/// The constants of the original module, from this crate. `RECORD_PATH` is the default record as this process
/// resolves it (the environment variable [`RECORD_PATH_ENV`], else the record beside the crate's folder).
pub fn constants() -> Record {
    let mut map = Record::Object(Vec::new());
    map.set("REPO_DEFAULT", Record::string(REPO_DEFAULT));
    map.set("IMAGE_HOST", Record::string(IMAGE_HOST));
    map.set(
        "LATEST_API",
        Record::string(&format!("{API_ORIGIN}/repos/%s/releases/latest")),
    );
    map.set("RECORD_PATH", Record::from_text(default_record_path()));
    map.set("RC_OK", Record::int(RC_OK.into()));
    map.set("RC_ARGS", Record::int(RC_ARGS.into()));
    map.set("RC_UNRESOLVED", Record::int(RC_UNRESOLVED.into()));
    map.set("RECORD_PATH_ENV", Record::string(RECORD_PATH_ENV));
    map.set("DIGEST_SOURCE", Record::string(DIGEST_SOURCE));
    map.set("REQUEST_ACCEPT", Record::string(REQUEST_ACCEPT));
    map.set("REQUEST_USER_AGENT", Record::string(REQUEST_USER_AGENT));
    map
}

const VERSION_FROM_TAG: Signature = owner_signature!("version_from_tag"; ["tag"], []);
const IMAGE_REF: Signature = owner_signature!("image_ref"; ["version", "repo": optional], []);
const RESOLUTION: Signature = owner_signature!("resolution"; ["version", "source", "repo": optional, "published_utc": optional], []);
const FETCH_LATEST: Signature =
    owner_signature!("fetch_latest"; ["repo": optional, "opener": optional], []);
const MERGE_RECORD: Signature =
    owner_signature!("merge_record"; ["path", "res", "digest": optional], []);
const MAIN: Signature = owner_signature!("main"; ["argv": optional], []);
const SELF_TEST: Signature = owner_signature!("_self_test"; [], []);
const CONSTANTS: Signature = owner_signature!("constants"; [], []);

/// The transport of a program that must not reach the network: every request is refused with a `RuntimeError`.
pub struct RefusedTransport;

impl ReleaseTransport for RefusedTransport {
    fn open(&self, _request: &ReleaseRequest) -> Result<Box<dyn Read>, Failure> {
        Err(Failure::builtin(
            ErrorKind::RuntimeError,
            "the API transport has no network: give the row a fetch_fixture",
        ))
    }
}

/// What an injected release answer does when it is asked: a body, or the exception of the opener.
pub struct FixtureTransport {
    answer: Result<Vec<u8>, Failure>,
    asked: RefCell<Vec<ReleaseRequest>>,
}

impl FixtureTransport {
    pub fn new(answer: Result<Vec<u8>, Failure>) -> FixtureTransport {
        FixtureTransport {
            answer,
            asked: RefCell::new(Vec::new()),
        }
    }

    /// The requests the transport was asked for, in order.
    pub fn requests(&self) -> Vec<ReleaseRequest> {
        self.asked.borrow().clone()
    }
}

impl ReleaseTransport for FixtureTransport {
    fn open(&self, request: &ReleaseRequest) -> Result<Box<dyn Read>, Failure> {
        self.asked.borrow_mut().push(request.clone());
        match &self.answer {
            Ok(body) => Ok(Box::new(Cursor::new(body.clone()))),
            Err(failure) => Err(failure.clone()),
        }
    }
}

fn fixture_error(message: &str) -> Failure {
    Failure::builtin(ErrorKind::TypeError, &format!("fetch_fixture: {message}"))
}

fn hex_bytes(text: &WireText) -> Result<Vec<u8>, Failure> {
    let text = text
        .to_utf8()
        .filter(|text| text.len() % 2 == 0 && text.is_ascii())
        .ok_or_else(|| fixture_error("response_hex is not an even-length hex string"))?;
    (0..text.len())
        .step_by(2)
        .map(|at| {
            u8::from_str_radix(&text[at..at + 2], 16)
                .map_err(|_| fixture_error("response_hex is not an even-length hex string"))
        })
        .collect()
}

/// The injected answer of a row's `fetch_fixture`.
pub fn parse_fixture(fixture: &Record) -> Result<FixtureTransport, Failure> {
    if !fixture.is_object() {
        return Err(fixture_error("must be an object"));
    }
    match (fixture.get("response_hex"), fixture.get("failure")) {
        (Some(hex), None) if hex.text().is_some() => Ok(FixtureTransport::new(Ok(hex_bytes(
            &hex.as_text().expect("checked text"),
        )?))),
        (None, Some(failure)) if failure.is_object() => {
            let (Some(class), Some(message)) = (
                failure.get("type").and_then(ReportValue::as_text),
                failure.get("message").and_then(ReportValue::as_text),
            ) else {
                return Err(fixture_error("failure needs string type and message"));
            };
            let class = class
                .to_utf8()
                .and_then(|name| os_error_class_named(&name))
                .ok_or_else(|| {
                    fixture_error(
                        "failure.type must be an OSError class (URLError, TimeoutError, ...)",
                    )
                })?;
            Ok(FixtureTransport::new(Err(Failure::Builtin(
                class,
                message.to_string(),
            ))))
        }
        _ => Err(fixture_error(
            "needs exactly one of response_hex (string) and failure (object)",
        )),
    }
}

/// `main(argv)`'s argument list (absent: the process's own arguments, which a transport has none of).
fn argv_of(value: &Record) -> Result<Vec<WireText>, Failure> {
    match value {
        Record::Null => Ok(Vec::new()),
        Record::Array(items) => items
            .iter()
            .map(|item| {
                item.as_text().ok_or_else(|| {
                    Failure::builtin(
                        ErrorKind::TypeError,
                        &format!("argument of type '{}' is not iterable", item.type_name()),
                    )
                })
            })
            .collect(),
        other => Err(Failure::builtin(
            ErrorKind::TypeError,
            &format!("'{}' object is not iterable", other.type_name()),
        )),
    }
}

/// One operation, with what it wrote to the two standard streams kept in `streams`. The transport never forwards the
/// operation's own exit: a `SystemExit` is reported as the exception it is. Releases are asked of `transport`.
pub fn evaluate_operation(
    operation: &str,
    arguments: &Record,
    streams: &mut Recorder,
    transport: &dyn ReleaseTransport,
) -> Result<Record, Failure> {
    dispatch(
        operation,
        RecordArguments::Records(arguments.members()),
        streams,
        transport,
    )
}

fn dispatch(
    operation: &str,
    arguments: RecordArguments<'_>,
    streams: &mut Recorder,
    transport: &dyn ReleaseTransport,
) -> Result<Record, Failure> {
    let default_repo = Record::string(REPO_DEFAULT);
    match operation {
        "version_from_tag" => {
            let call = VERSION_FROM_TAG.bind_records(arguments)?;
            Ok(Record::from_text(version_from_tag(&call.get("tag"))?))
        }
        "image_ref" => {
            let call = IMAGE_REF.bind_records(arguments)?;
            Ok(Record::from_text(image_ref(
                &call.get("version"),
                &call.get_or("repo", default_repo),
            )))
        }
        "resolution" => {
            let call = RESOLUTION.bind_records(arguments)?;
            Ok(resolution(
                &call.get("version"),
                &call.get("source"),
                &call.get_or("repo", default_repo),
                &call.get("published_utc"),
            ))
        }
        "fetch_latest" => {
            let call = FETCH_LATEST.bind_records(arguments)?;
            if !matches!(call.get("opener"), Record::Null) {
                return Err(Failure::builtin(
                    ErrorKind::TypeError,
                    "an opener callable has no wire form: give the row a fetch_fixture",
                ));
            }
            fetch_latest(&call.get_or("repo", default_repo), transport)
        }
        "merge_record" => {
            let call = MERGE_RECORD.bind_records(arguments)?;
            merge_record(&call.get("path"), &call.get("res"), &call.get("digest"))
        }
        "main" => {
            let call = MAIN.bind_records(arguments)?;
            let args = argv_of(&call.get("argv"))?;
            Ok(Record::int(main_with(&args, streams, transport)?.into()))
        }
        "_self_test" => {
            SELF_TEST.bind_records(arguments)?;
            Ok(Record::int(self_test(streams)?.into()))
        }
        "constants" => {
            CONSTANTS.bind_records(arguments)?;
            Ok(constants())
        }
        other => Err(Failure::builtin(
            ErrorKind::ValueError,
            &format!("unknown operation {}", wire_text(other).repr()),
        )),
    }
}

/// The record with the streams the call wrote to and the release request it made, when there were any.
fn with_extras(mut record: Record, streams: &Recorder, requests: &[ReleaseRequest]) -> Record {
    if let Some(first) = requests.first() {
        record.set("request", first.to_value());
    }
    if !streams.stderr.is_empty() {
        record.set("stderr", Record::from_text(streams.stderr.clone()));
    }
    if !streams.stdout.is_empty() {
        record.set("stdout", Record::from_text(streams.stdout.clone()));
    }
    record
}

fn evaluate_row(row: RequestRow<'_>) -> Record {
    let id = row.id_record();
    let wire = row.output();
    let mut streams = Recorder::default();
    let fixture = row
        .record_field("fetch_fixture")
        .as_ref()
        .map(parse_fixture)
        .transpose();
    let mut asked: Vec<ReleaseRequest> = Vec::new();
    let outcome = (|| {
        let fixture = fixture?;
        let operation = row.operation()?;
        let arguments = row.arguments()?;
        let result = match &fixture {
            Some(injected) => dispatch(
                &operation,
                RecordArguments::Wire(&arguments),
                &mut streams,
                injected,
            ),
            None => dispatch(
                &operation,
                RecordArguments::Wire(&arguments),
                &mut streams,
                &RefusedTransport,
            ),
        };
        if let Some(injected) = &fixture {
            asked = injected.requests();
        }
        result
    })();
    let record = match outcome {
        Ok(value) => record_result(id, value, wire),
        Err(failure) => record_exception(id, &failure, wire),
    };
    with_extras(record, &streams, &asked)
}

fn run_jsonl(io: &mut Streams<'_>) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(
            io,
            &wire_text(&format!("[resolve_guidellm_api] ERROR stdin: {error}\n")),
        );
        return 2;
    }
    // The transport is deliberately strict UTF-8 in and ASCII out; it is not the legacy stream behaviour.
    let text = match agent_runtime_support::encoding::decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &wire_text(&format!("[resolve_guidellm_api] ERROR stdin: {error}\n")),
            );
            return 2;
        }
    };
    let output = on_large_stack(|| record_operation_lines(&text, evaluate_row));
    match io.print_lines(&wire_text(&output)) {
        Ok(()) => 0,
        Err(failure) => print_failed(io, &failure),
    }
}
