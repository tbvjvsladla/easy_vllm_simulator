//! The controlled run of the two transform owners for the checks: the same library over an owned root, with the original collector's
//! control record. Only with the `fixture` feature; no production program has it.
//!
//! A case is `{id, owner, function?, args, kwargs, context, files?}` with `owner` one of `rope_scaling_translate` and `parse_vllm_log`.
//! `context` may replace the rope module's `ROPE_CONTAINERS` / `EXTENDABLE_ROPE_TYPES` before the call (the log owner takes none).
//! `@CASE@` in a text is the root; the files a case reads are plain files of the root that the caller wrote, and standard input is the
//! process's own. The control record records, in order, every file open and read, every standard-input read and every complete line
//! written to standard error. Nothing here is a transformation: every call is the existing owners'.

use crate::cli::{emit, Run};
use crate::error::{Error, ErrorKind};
use crate::escalation::Raised;
use crate::memory_cli::{print_to_stream, write_real_stderr};
use crate::memory_system::{startup_stdio, StdioAtStart};
use crate::model_cli::Streams;
use crate::operation_record::{self, exception_fields, integer, string, Members, ObjectFields};
use crate::pyexpr::Res;
use crate::rope_translate::{Profile, MODULE as ROPE_MODULE};
use crate::transform_api::{call, constants, Function};
use crate::transform_cli::{finish, log_execute, rope_execute, Console, Exit, LogConsole};
use crate::vllm_log::MODULE as LOG_MODULE;
use agent_runtime_support::json::wire::Record;
use std::ffi::OsString;
use std::path::Path;

fn rebase(value: &Record, root: &Path) -> Record {
    crate::operation_record::rebase_records(value, &[("@CASE@", root.as_os_str())])
}

fn spec_error(message: &str) -> Error {
    Error::new(ErrorKind::FixtureSpec, message)
}

/// A case read from its JSON text.
pub struct Case {
    pub id: Record,
    owner: String,
    function: String,
    args: Vec<Record>,
    kwargs: Members,
    context: Members,
}

impl Case {
    pub fn parse(text: &[u8]) -> Res<Case> {
        let Record::Object(members) = operation_record::parse_bytes(text)
            .map_err(|error| spec_error(&format!("the spec is not JSON: {}", error.message())))?
        else {
            return Err(spec_error("the spec is not an object"));
        };
        let list = |key: &str| match members.field(key) {
            Some(Record::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        let table = |key: &str| match members.field(key) {
            Some(Record::Object(map)) => map.clone(),
            _ => Members::new(),
        };
        let text_member = |key: &str| match members.field(key) {
            Some(Record::String(text)) => (text).clone().into_owned(),
            _ => (String::new()).into(),
        };
        let owner = text_member("owner");
        if !owner.as_str().eq(&Some(ROPE_MODULE)) && !owner.as_str().eq(&Some(LOG_MODULE)) {
            return Err(spec_error(
                "the owner is rope_scaling_translate or parse_vllm_log",
            ));
        }
        Ok(Case {
            id: members.field("id").cloned().unwrap_or(Record::Null),
            owner: owner.to_string(),
            function: (text_member("function")).to_string(),
            args: list("args"),
            kwargs: table("kwargs"),
            context: table("context"),
        })
    }

    fn is_rope(&self) -> bool {
        self.owner == ROPE_MODULE
    }

    /// The globals this case calls with: the module's, plus what the context replaces.
    fn profile(&self) -> Res<Profile> {
        let mut profile = Profile::canonical();
        if self.is_rope() {
            if !self.context.is_empty() {
                profile
                    .replace_from(&Record::Object(self.context.clone()))
                    .map_err(|problem| spec_error(&problem))?;
            }
        } else if !self.context.is_empty() {
            return Err(spec_error("the log owner's globals are not replaceable"));
        }
        Ok(profile)
    }

    /// The module globals as the collector records them.
    fn globals_value(&self, profile: &Profile) -> Record {
        let Record::Object(all) = constants() else {
            unreachable!("the constants are an object")
        };
        if self.is_rope() {
            profile.to_value()
        } else {
            all.field(LOG_MODULE).cloned().unwrap_or(Record::Null)
        }
    }

    pub fn cli_arguments(&self, root: &Path) -> Res<Vec<OsString>> {
        self.args
            .iter()
            .map(|argument| match rebase(argument, root) {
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

/// The recording console of one run.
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

    /// A write to standard error that is an event when it succeeded.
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

impl LogConsole for Controlled {
    fn read_log_stdin(&mut self) -> Result<Vec<u8>, Raised> {
        crate::transform_cli::read_process_stdin_bytes()
    }

    fn print_log_stdout(&mut self, bytes: Vec<u8>) {
        self.streams.print_bytes(bytes);
    }
}

fn finished(
    mut row: Members,
    trace: Vec<Record>,
    globals: &Record,
    streams: Option<(Vec<Record>, Members)>,
) -> Record {
    row.set("trace", Record::Array(trace));
    row.set("globals_before", globals.clone());
    row.set("globals_after", globals.clone());
    if let Some((args, kwargs)) = streams {
        row.set("stdout", string(""));
        row.set("stderr", string(""));
        row.set("args_after", Record::Array(args));
        row.set("kwargs_after", Record::Object(kwargs));
    }
    Record::Object(row)
}

/// Runs one API case in `root`: the control record in the original collector's format.
pub fn run_api_case(case: &Case, root: &Path) -> Record {
    let mut row = Members::new();
    row.set("id", case.id.clone());
    row.set("owner", crate::operation_record::string(&case.owner));
    let profile = match case.profile() {
        Ok(profile) => profile,
        Err(failure) => {
            row.set("kind", string("collector_error"));
            row.set("message", string(&failure.line()));
            return Record::Object(row);
        }
    };
    let Record::Array(args) = rebase(&Record::Array(case.args.clone()), root) else {
        unreachable!("a list stays a list")
    };
    let Record::Object(kwargs) = rebase(&Record::Object(case.kwargs.clone()), root) else {
        unreachable!("a dict stays a dict")
    };
    let function = match (case.is_rope(), Some(case.function.as_str())) {
        (true, Some("translate")) => Ok(Function::Translate),
        (false, Some("parse_log")) => Ok(Function::ParseLog),
        _ => Err(Raised::plain(
            "AttributeError",
            &format!(
                "module '{}' has no attribute {}",
                case.owner,
                agent_runtime_support::repr_text::exact::repr_str(&case.function)
            ),
        )),
    };
    let outcome = function.and_then(|function| call(function, &profile, &args, &kwargs));
    match outcome {
        Ok(value) => {
            row.set("kind", string("value"));
            row.set("value", Record::Object(value));
        }
        Err(raised) => {
            for (name, value) in exception_fields(&raised) {
                row.set(name, value);
            }
        }
    }
    finished(
        row,
        Vec::new(),
        &case.globals_value(&profile),
        Some((args, kwargs)),
    )
}

/// Runs one command-line case in `root` (the standard streams are the real ones): the exit status and the control record.
pub fn run_cli_case(
    case: &Case,
    root: &Path,
    args: &[OsString],
    columns: Option<&str>,
) -> (i32, Record) {
    let mut row = Members::new();
    row.set("id", case.id.clone());
    row.set("owner", crate::operation_record::string(&case.owner));
    let profile = match case.profile() {
        Ok(profile) => profile,
        Err(failure) => {
            row.set("kind", string("collector_error"));
            row.set("message", string(&failure.line()));
            return (2, Record::Object(row));
        }
    };
    let _ = root;
    let mut console = Controlled::new();
    let outcome = if case.is_rope() {
        rope_execute(&mut console, &profile, args, columns)
    } else {
        log_execute(&mut console, args, columns)
    };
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
    (
        status,
        finished(row, trace, &case.globals_value(&profile), None),
    )
}
