//! The controlled run of `functional_smoke` for the checks: the same library, with the original collector's control record. Only with
//! the `fixture` feature; no production program has it.
//!
//! A case is `{id, owner: "functional_smoke", function?, args, kwargs, context}`; `@CASE@` and `@BASE@` in any text of `args`/`kwargs`
//! become the case root and the owned peer's base URL. `context.python_script_path` is the Python import routing and does not exist
//! here (the record has no `python_routing`); it is accepted and ignored. The HTTP is real (the base URL is the caller's own peer); the
//! record's `trace` lists the HTTP steps and, for the command line, the file reads and the standard-error lines in order.

use crate::cli::{emit, Run};
use crate::error::{Error, ErrorKind};
use crate::escalation::Raised;
use crate::functional_cli::execute;
use crate::functional_smoke::{call, Constants, Function, Observe, MODULE};
use crate::memory_cli::{print_to_stream, write_real_stderr};
use crate::memory_system::{startup_stdio, StdioAtStart};
use crate::model_cli::Streams;
use crate::operation_record::{self, exception_fields, integer, string, Members, ObjectFields};
use crate::pyexpr::Res;
use crate::transform_cli::{finish, Console, Exit};
use agent_runtime_support::json::wire::Record;
use std::ffi::OsString;
use std::path::Path;

fn rebase(value: &Record, root: &Path, base: &str) -> Record {
    crate::operation_record::rebase_records(
        value,
        &[
            ("@CASE@", root.as_os_str()),
            ("@BASE@", std::ffi::OsStr::new(base)),
        ],
    )
}

fn spec_error(message: &str) -> Error {
    Error::new(ErrorKind::FixtureSpec, message)
}

/// A case read from its JSON text.
pub struct Case {
    pub id: Record,
    function: Option<String>,
    args: Vec<Record>,
    kwargs: Members,
}

impl Case {
    pub fn parse(text: &[u8]) -> Res<Case> {
        let Record::Object(members) = operation_record::parse_bytes(text)
            .map_err(|error| spec_error(&format!("the spec is not JSON: {}", error.message())))?
        else {
            return Err(spec_error("the spec is not an object"));
        };
        if !matches!(members.field("owner"), Some(Record::String(owner)) if owner.as_str() == Some(MODULE))
        {
            return Err(spec_error("the owner is functional_smoke"));
        }
        if let Some(Record::Object(context)) = members.field("context") {
            if context
                .iter()
                .any(|(key, _)| key.as_str() != Some("python_script_path"))
            {
                return Err(spec_error("the context holds python_script_path only"));
            }
        }
        let list = |key: &str| match members.field(key) {
            Some(Record::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        let kwargs = match members.field("kwargs") {
            Some(Record::Object(map)) => map.clone(),
            _ => Members::new(),
        };
        let function = match members.field("function") {
            Some(Record::String(name)) => Some(name.to_string()),
            _ => None,
        };
        Ok(Case {
            id: members.field("id").cloned().unwrap_or(Record::Null),
            function,
            args: list("args"),
            kwargs,
        })
    }

    pub fn cli_arguments(&self, root: &Path, base: &str) -> Res<Vec<OsString>> {
        self.args
            .iter()
            .map(|argument| match rebase(argument, root, base) {
                value @ Record::String(_) => crate::operation_record::os_operand(&value)
                    .map(|operand| operand.expect("string argument")),
                _ => Err(spec_error("a command-line argument is not text")),
            })
            .collect()
    }
}

fn event(name: &str, fields: Vec<(&str, Record)>) -> Record {
    let mut row = Members::new();
    row.set("event", string(name));
    for (key, value) in fields {
        row.set(key, value);
    }
    Record::Object(row)
}

/// The recording observer of an API run.
struct Recorder {
    trace: Vec<Record>,
}

impl Observe for Recorder {
    fn enabled(&self) -> bool {
        true
    }

    fn record_wire(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        self.trace.push(event(name, fields));
    }
}

fn finished(
    mut row: Members,
    trace: Vec<Record>,
    streams: Option<(Vec<Record>, Members)>,
) -> Record {
    let constants = Constants::canonical().to_value();
    row.set("trace", Record::Array(trace));
    row.set("globals_before", constants.clone());
    row.set("globals_after", constants);
    if let Some((args, kwargs)) = streams {
        row.set("stdout", string(""));
        row.set("stderr", string(""));
        row.set("args_after", Record::Array(args));
        row.set("kwargs_after", Record::Object(kwargs));
    }
    Record::Object(row)
}

/// Runs one API case: the control record in the original collector's format (without `python_routing`).
pub fn run_api_case(case: &Case, root: &Path, base: &str) -> Record {
    let mut row = Members::new();
    row.set("id", case.id.clone());
    row.set("owner", string(MODULE));
    let Record::Array(args) = rebase(&Record::Array(case.args.clone()), root, base) else {
        unreachable!("a list stays a list")
    };
    let Record::Object(kwargs) = rebase(&Record::Object(case.kwargs.clone()), root, base) else {
        unreachable!("a dict stays a dict")
    };
    let mut recorder = Recorder { trace: Vec::new() };
    let function = case
        .function
        .as_ref()
        .cloned()
        .as_deref()
        .and_then(Function::named)
        .ok_or_else(|| {
            Raised::plain(
                "AttributeError",
                &format!(
                    "module '{MODULE}' has no attribute {}",
                    case.function.as_ref().map_or_else(
                        || "None".to_string(),
                        |name| agent_runtime_support::repr_text::exact::repr_str(name)
                    )
                ),
            )
        });
    let outcome = function.and_then(|function| {
        call(
            function,
            &mut recorder,
            &Constants::canonical(),
            &args,
            &kwargs,
        )
    });
    match outcome {
        Ok(value) => {
            row.set("kind", string("value"));
            row.set("value", value);
        }
        Err(raised) => {
            for (name, value) in exception_fields(&raised) {
                row.set(name, value);
            }
        }
    }
    finished(row, recorder.trace, Some((args, kwargs)))
}

/// The recording console of a command-line run.
struct Controlled {
    streams: Streams,
    start: StdioAtStart,
    trace: Vec<Record>,
    pending: String,
}

impl Controlled {
    fn new() -> Controlled {
        Controlled {
            streams: Streams::default(),
            start: startup_stdio(),
            trace: Vec::new(),
            pending: String::new(),
        }
    }

    fn stderr_event(&mut self, text: &str) {
        self.pending.push_str(text);
        let newline = u32::from('\n');
        while let Some(at) = self
            .pending
            .chars()
            .map(u32::from)
            .collect::<Vec<_>>()
            .iter()
            .position(|&point| point == newline)
        {
            let points = self.pending.chars().map(u32::from).collect::<Vec<_>>();
            let line = crate::pyexpr::points_to_text(points[..=at].to_vec());
            self.pending = crate::pyexpr::points_to_text(points[at + 1..].to_vec());
            self.trace.push(event(
                "stderr",
                vec![("text", crate::operation_record::string(&line))],
            ));
        }
    }

    fn write_stderr(&mut self, text: &str) -> Res<()> {
        write_real_stderr(text)?;
        self.stderr_event(text);
        Ok(())
    }
}

impl Console for Controlled {
    fn print_stderr(&mut self, text: &str) -> Res<()> {
        if !self.start.stderr_open {
            if self.start.stdout_open {
                print_to_stream(&mut self.streams, text);
            }
            return Ok(());
        }
        self.write_stderr(text)
    }

    fn write_stdout(&mut self, text: &str) {
        self.streams.write(text);
    }

    fn parser_error(&mut self, usage: &str, message: &str) {
        if self.start.stderr_open {
            for text in [usage, message].into_iter().filter(|text| !text.is_empty()) {
                let _ = self.write_stderr(text);
            }
        } else if self.start.stdout_open && !usage.is_empty() {
            self.streams.write(usage);
        }
    }

    fn parser_help(&mut self, help: &str) {
        if self.start.stdout_open {
            self.streams.write(help);
        } else if self.start.stderr_open {
            let _ = self.write_stderr(help);
        }
    }

    fn write_uncaught(&mut self, text: &str) {
        if self.start.stderr_open {
            let _ = write_real_stderr(text);
        }
    }

    fn observe_wire(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        self.trace.push(event(name, fields));
    }

    fn read_stdin(&mut self) -> Result<String, Raised> {
        crate::transform_cli::read_process_stdin()
    }
}

/// Runs one command-line case (the standard streams are the real ones): the exit status and the control record.
pub fn run_cli_case(case: &Case, args: &[OsString], columns: Option<&str>) -> (i32, Record) {
    let mut row = Members::new();
    row.set("id", case.id.clone());
    row.set("owner", string(MODULE));
    let mut console = Controlled::new();
    let outcome = execute(&mut console, args, columns);
    let (status, kind, raised) = match outcome {
        Ok(Exit { status, context }) => {
            let mut exit = Raised::exit(status);
            if let Some(context) = context {
                exit.cause = Some(Box::new(context));
                exit.via_context = true;
            }
            (status, "exit", exit)
        }
        Err(raised) => (1, "exception", raised),
    };
    row.set("kind", string(kind));
    row.set("type", string(raised.class()));
    row.set("message", crate::operation_record::string(&raised.message));
    row.set("exception_chain", raised.chain_record());
    row.set("status", integer(status));
    let uncaught = if kind == "exception" {
        Err(raised)
    } else {
        Ok(Exit {
            status,
            context: None,
        })
    };
    let status = finish(&mut console, uncaught);
    let trace = std::mem::take(&mut console.trace);
    let streams = std::mem::take(&mut console.streams);
    let status = emit(&Run {
        status,
        stdout: streams.stdout,
        stderr: String::new(),
        writes: streams.writes,
    });
    (status, finished(row, trace, None))
}
