//! The command line of `functional_smoke.py` (`_main`):
//!
//! `functional_smoke [--base-url URL] --model NAME [--candidate FILE] [--timeout SECONDS] [--mock FILE]`
//!
//! The arguments are parsed as `argparse` does (abbreviations, the last of a repeated option, `--help`, the required `--model`, the float
//! `--timeout`), `--candidate` (when it is a non-empty text) is read as UTF-8 and loaded as JSON (any failure is uncaught: the traceback
//! of the exception, status 1), then `--mock` the same way. The JSON of the mock file is the original's public mock path: a file holding
//! `null` is live HTTP, anything else is a mock. The result is printed as `json.dumps(result, ensure_ascii=False, indent=2)` and the
//! status is 0 whatever `passed` says.

use crate::cliparse::{Kind, Opt, Spec, Value};
use crate::error::ErrorKind;
use crate::escalation::Raised;
use crate::functional_smoke::{smoke_model, Observe, SmokeInputs};
use crate::memory::open_text_file;
use crate::model_files::decode_file_text;
use crate::model_files::{model_json_from_text, os_failure, ModelJson, ModelValue};
use crate::operation_record::{self, text as record_text, Layout};
use crate::operation_record::{string, Members, ObjectFields};
use crate::transform_cli::{finish, parse_command, Console, Exit, ProcessConsole};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::serde_json::{Map, Value as Json};
use std::io::Read;

fn opt(
    flags: &'static [&'static str],
    dest: &'static str,
    kind: Kind,
    help: Option<&'static str>,
    required: bool,
) -> Opt {
    Opt {
        flags,
        dest,
        kind,
        help,
        required,
        group: None,
    }
}

/// The parser of `_main`.
pub fn spec() -> Spec {
    Spec {
        prog: "functional_smoke.sh",
        description: "기능 스모크 검사기 (vllm-recipe-explorer Phase 2).",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help, None, false),
            opt(
                &["--base-url"],
                "base_url",
                Kind::Text,
                Some("서빙 base_url (예: http://127.0.0.1:8903)"),
                false,
            ),
            opt(
                &["--model"],
                "model",
                Kind::Text,
                Some("served_model_name"),
                true,
            ),
            opt(
                &["--candidate"],
                "candidate",
                Kind::Text,
                Some("candidate(lock-set) JSON 경로 — model_capabilities 게이팅에 사용"),
                false,
            ),
            opt(
                &["--timeout"],
                "timeout",
                Kind::Float,
                Some("HTTP 타임아웃(초)"),
                false,
            ),
            opt(
                &["--mock"],
                "mock",
                Kind::Text,
                Some("실제 HTTP 대신 사용할 mock 응답 JSON 경로 ({completion,reasoning,tool_call: <resp>})."),
                false,
            ),
        ],
        group_required: false,
        positional: None,
    }
}

/// Tells the console about the HTTP steps (its control record, in a check; nothing in production).
struct ConsoleObserver<'a> {
    console: &'a mut dyn Console,
}

impl Observe for ConsoleObserver<'_> {
    fn enabled(&self) -> bool {
        true
    }

    fn record_wire(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        self.console.observe_wire(name, fields);
    }
}

/// `open(path, "r", encoding="utf-8")` and `.read()` as the collector observes them: the open (`file_open`, and `file_open_error` with the path), the read
/// (`file_read`, then `file_read_return` with the text or `file_read_error`).
fn read_file(console: &mut dyn Console, path: &Text<'static>) -> Result<Text<'static>, Raised> {
    let mut keywords = Members::new();
    keywords.set("encoding", string("utf-8"));
    console.observe_wire(
        "file_open",
        vec![
            ("path", Record::String(record_text(&path))),
            ("args", Record::Array(vec![string("r")])),
            ("kwargs", Record::Object(keywords)),
        ],
    );
    let mut file = match crate::model_files::os_path(path).and_then(|path| open_text_file(&path)) {
        Ok(file) => file,
        Err(failure) => {
            let raised = Raised::from(failure);
            console.observe_wire(
                "file_open_error",
                vec![
                    ("path", Record::String(record_text(&path))),
                    ("type", string(raised.class())),
                    ("message", Record::String(record_text(&raised.message))),
                ],
            );
            return Err(raised);
        }
    };
    console.observe_wire(
        "file_read",
        vec![
            ("args", Record::Array(Vec::new())),
            ("kwargs", Record::Object(Members::new())),
            ("path", Record::String(record_text(&path))),
        ],
    );
    let mut bytes = Vec::new();
    let decoded = file
        .read_to_end(&mut bytes)
        .map_err(|error| os_failure(&error, None))
        .and_then(|_| decode_file_text(&bytes));
    match decoded {
        Ok(text) => {
            console.observe_wire("file_read_return", vec![("text", string(&text))]);
            Ok(text.into())
        }
        Err(failure) => {
            let raised = Raised::from(failure);
            console.observe_wire(
                "file_read_error",
                vec![
                    ("type", string(raised.class())),
                    ("message", Record::String(record_text(&raised.message))),
                ],
            );
            Err(raised)
        }
    }
}

/// `json.load(open(path, "r", encoding="utf-8"))`: a decoding failure is the exception of the load (`Expecting value` is raised `from None`).
fn json_error(failure: crate::error::Error) -> Raised {
    let mut raised = Raised::from(failure);
    if raised.kind() == Some(ErrorKind::JsonDecode)
        && raised
            .message
            .as_str()
            .map(str::to_owned)
            .is_some_and(|message| message.starts_with("Expecting value"))
    {
        raised.suppress_context = true;
    }
    raised
}

fn text_option(values: &crate::transform_cli::Values, dest: &str) -> Option<Text<'static>> {
    match values.get(dest) {
        Some(Value::Text(text)) => Some(crate::cliparse::argument_text(text)),
        _ => None,
    }
}

/// `_main(argv)`: how it ends, or the exception it ends with.
pub fn execute(
    console: &mut dyn Console,
    args: &[std::ffi::OsString],
    columns: Option<&str>,
) -> Result<Exit, Raised> {
    let parse = |text: &Text<'static>| model_json_from_text(text).map_err(json_error);
    execute_with(
        console,
        args,
        columns,
        parse,
        |observer, base, model, timeout, candidate, mock| {
            let candidate =
                candidate.unwrap_or_else(|| ModelJson::Native(Json::Object(Map::new())));
            let mock = mock.as_ref().map_or(ModelValue::NULL, ModelJson::value);
            let model = match model.as_str().map(str::to_owned) {
                Some(text) => ModelJson::Native(Json::String(text)),
                None => ModelJson::Wire(Record::String(record_text(model))),
            };
            smoke_model(
                observer,
                SmokeInputs {
                    base_url: base,
                    model: model.value(),
                    candidate: candidate.value(),
                    mocks: mock,
                    timeout,
                },
            )
            .map(ModelJson::into_record)
        },
    )
}

fn execute_with<V>(
    console: &mut dyn Console,
    args: &[std::ffi::OsString],
    columns: Option<&str>,
    parse: impl Fn(&Text<'static>) -> Result<V, Raised>,
    smoke_report: impl FnOnce(
        &mut dyn Observe,
        &Text<'static>,
        &Text<'static>,
        f64,
        Option<V>,
        Option<V>,
    ) -> Result<Record, Raised>,
) -> Result<Exit, Raised> {
    let values = match parse_command(console, &spec(), args, columns) {
        Ok(values) => values,
        Err(exit) => return Ok(exit),
    };
    let base_url =
        text_option(&values, "base_url").unwrap_or_else(|| Text::from("http://127.0.0.1:8903"));
    let model = text_option(&values, "model").unwrap_or_default();
    let timeout = match values.get("timeout") {
        Some(Value::Float(seconds)) => *seconds,
        _ => 60.0,
    };
    let mut load = |key| {
        text_option(&values, key)
            .filter(|path| !path.is_empty())
            .map(|path| read_file(console, &path).and_then(|text| parse(&text)))
            .transpose()
    };
    let candidate = load("candidate")?;
    let mock = load("mock")?;
    let result = smoke_report(
        &mut ConsoleObserver {
            console: &mut *console,
        },
        &base_url,
        &model,
        timeout,
        candidate,
        mock,
    )?;
    let shown = operation_record::render(&result, false, Layout::Pretty(2)).map_err(|error| {
        let class = error.class();
        let text = error
            .wire_message()
            .into_utf8()
            .expect("JSON encoder diagnostics are UTF-8");
        Raised::plain(
            class,
            text.strip_prefix(&format!("{class}: ")).unwrap_or(&text),
        )
    })?;
    console.print_stdout(&shown);
    Ok(Exit {
        status: 0,
        context: None,
    })
}

/// The program as a process.
pub fn run_process(args: &[std::ffi::OsString], columns: Option<&str>) -> i32 {
    let mut console = ProcessConsole::new();
    let outcome = execute(&mut console, args, columns);
    let status = finish(&mut console, outcome);
    console.conclude(status)
}
