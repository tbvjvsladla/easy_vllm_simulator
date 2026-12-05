//! The controlled run of `functional_smoke` for the checks: the same library, with the original collector's control record. Only with
//! the `fixture` feature; no production program has it.
//!
//! A case is `{id, owner: "functional_smoke", function?, args, kwargs, context}`; `@CASE@` and `@BASE@` in any text of `args`/`kwargs`
//! become the case root and the owned peer's base URL. `context.python_script_path` is the Python import routing and does not exist
//! here (the record has no `python_routing`); it is accepted and ignored. The HTTP is real (the base URL is the caller's own peer); the
//! record's `trace` lists the HTTP steps and, for the command line, the file reads and the standard-error lines in order.

use crate::error::{Error, ErrorKind};
use crate::cli::{emit, Run};
use crate::escalation::Raised;
use crate::functional_cli::execute;
use crate::functional_smoke::{call, Constants, Function, Observe, MODULE};
use crate::memory_cli::{print_to_stream, write_real_stderr};
use crate::memory_system::{startup_stdio, StdioAtStart};
use crate::model_files::wire_text;
use crate::operation_record::{self, exception_fields, integer, string, text as record_text, Members, ObjectFields};
use crate::model_cli::Streams;
use crate::pyexpr::Res;
use crate::transform_cli::{finish, Console, Exit};
use agent_runtime_support::json::wire::{Record, Text};

fn rebase(value: &Record, root: &Text<'static>, base: &Text<'static>) -> Record {
    match value {
        Record::String(text) => {
            let replace = |points: &[u32], marker: &str, with: &Text<'static>| -> Vec<u32> {
                let marker: Vec<u32> = marker.chars().map(u32::from).collect();
                let mut out = Vec::with_capacity(points.len());
                let mut at = 0;
                while at < points.len() {
                    if points[at..].starts_with(&marker) {
                        out.extend(with.code_points());
                        at += marker.len();
                    } else {
                        out.push(points[at]);
                        at += 1;
                    }
                }
                out
            };
            let points: Vec<_> = text.code_points().collect();
            let first = replace(&points, "@CASE@", root);
            Record::String(Text::from_code_points(replace(&first, "@BASE@", base)))
        }
        Record::Array(items) => {
            Record::Array(items.iter().map(|item| rebase(item, root, base)).collect())
        }
        Record::Object(map) => {
            let mut copy = Members::new();
            for (key, item) in map.iter() {
                copy.push((key.clone(), rebase(item, root, base)));
            }
            Record::Object(copy)
        }
        other => other.clone(),
    }
}

fn spec_error(message: &str) -> Error {
    Error::new(ErrorKind::FixtureSpec, message)
}

/// A case read from its JSON text.
pub struct Case {
    pub id: Record,
    function: Option<Text<'static>>,
    args: Vec<Record>,
    kwargs: Members,
}

impl Case {
    pub fn parse(text: &Text<'static>) -> Res<Case> {
        let Record::Object(members) = operation_record::parse(text).map_err(|error| {
            spec_error(&format!(
                "the spec is not JSON: {}",
                error.wire_message().into_utf8().unwrap_or_default()
            ))
        })?
        else {
            return Err(spec_error("the spec is not an object"));
        };
        if !matches!(members.field("owner"), Some(Record::String(owner)) if owner.as_str() == Some(MODULE)) {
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
            Some(Record::String(name)) => Some(wire_text(name)),
            _ => None,
        };
        Ok(Case {
            id: members.field("id").cloned().unwrap_or(Record::Null),
            function,
            args: list("args"),
            kwargs,
        })
    }

    pub fn cli_arguments(
        &self,
        root: &Text<'static>,
        base: &Text<'static>,
    ) -> Res<Vec<Text<'static>>> {
        self.args
            .iter()
            .map(|argument| match rebase(argument, root, base) {
                Record::String(text) => Ok(wire_text(&text)),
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
pub fn run_api_case(case: &Case, root: &Text<'static>, base: &Text<'static>) -> Record {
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
        .and_then(|name| name.as_str().map(str::to_owned))
        .as_deref()
        .and_then(Function::named)
        .ok_or_else(|| {
            Raised::plain(
                "AttributeError",
                &format!(
                    "module '{MODULE}' has no attribute {}",
                    case.function
                        .as_ref()
                        .map_or_else(|| "None".to_string(), Text::repr)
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
    pending: Text<'static>,
}

impl Controlled {
    fn new() -> Controlled {
        Controlled {
            streams: Streams::default(),
            start: startup_stdio(),
            trace: Vec::new(),
            pending: Text::default(),
        }
    }

    fn stderr_event(&mut self, text: &Text<'static>) {
        self.pending.push_text(text);
        let newline = u32::from('\n');
        while let Some(at) = self
            .pending
            .code_points()
            .collect::<Vec<_>>()
            .iter()
            .position(|&point| point == newline)
        {
            let points = self.pending.code_points().collect::<Vec<_>>();
            let line = Text::from_code_points(points[..=at].to_vec());
            self.pending = Text::from_code_points(points[at + 1..].to_vec());
            self.trace
                .push(event("stderr", vec![("text", Record::String(record_text(&line)))]));
        }
    }

    fn write_stderr(&mut self, text: &Text<'static>) -> Res<()> {
        write_real_stderr(text)?;
        self.stderr_event(text);
        Ok(())
    }
}

impl Console for Controlled {
    fn print_stderr(&mut self, text: &Text<'static>) -> Res<()> {
        if !self.start.stderr_open {
            if self.start.stdout_open {
                print_to_stream(&mut self.streams, text);
            }
            return Ok(());
        }
        self.write_stderr(text)
    }

    fn write_stdout(&mut self, text: &Text<'static>) {
        self.streams.write(text);
    }

    fn parser_error(&mut self, usage: &Text<'static>, message: &Text<'static>) {
        if self.start.stderr_open {
            for text in [usage, message].into_iter().filter(|text| !text.is_empty()) {
                let _ = self.write_stderr(text);
            }
        } else if self.start.stdout_open && !usage.is_empty() {
            self.streams.write(usage);
        }
    }

    fn parser_help(&mut self, help: &Text<'static>) {
        if self.start.stdout_open {
            self.streams.write(help);
        } else if self.start.stderr_open {
            let _ = self.write_stderr(help);
        }
    }

    fn write_uncaught(&mut self, text: &Text<'static>) {
        if self.start.stderr_open {
            let _ = write_real_stderr(text);
        }
    }

    fn observe_wire(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        self.trace.push(event(name, fields));
    }

    fn read_stdin(&mut self) -> Result<Text<'static>, Raised> {
        crate::transform_cli::read_process_stdin()
    }
}

/// Runs one command-line case (the standard streams are the real ones): the exit status and the control record.
pub fn run_cli_case(case: &Case, args: &[Text<'static>], columns: Option<&str>) -> (i32, Record) {
    let mut row = Members::new();
    row.set("id", case.id.clone());
    row.set("owner", string(MODULE));
    let mut console = Controlled::new();
    let args = crate::cliparse::wire_arguments(args).expect("fixture CLI arguments fit OS strings");
    let outcome = execute(&mut console, &args, columns);
    let (status, kind, raised) = match outcome {
        Ok(Exit { status, context }) => {
            let mut exit = Raised::new("SystemExit", "builtins", Text::from(status.to_string()));
            exit.set_exit_status(status);
            if let Some(context) = context {
                exit.cause = Some(Box::new(context));
                exit.via_context = true;
            }
            (status, "exit", exit)
        }
        Err(raised) => (1, "exception", raised),
    };
    row.set("kind", string(kind));
    row.set("type", string(&raised.class));
    row.set("message", Record::String(record_text(&raised.message)));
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
        stderr: Text::default(),
        writes: streams.writes,
    });
    (status, finished(row, trace, None))
}
