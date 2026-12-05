//! The controlled machine of the RAM-gate checks: provider injection for the fixture entry points, never for a production program.
//!
//! This module exists only when the crate is built with the `fixture` feature, which no production build enables. It lets a check
//! drive the same library code the production programs run (the five functions, the command line, the gate session) against a
//! machine a case describes instead of the real one, and records what the original recorded about such a run: the ordered trace of
//! provider, log and standard-error events, the provider counters, the streams, the arguments after the call and the exit.
//!
//! A case is a JSON object `{id, function?, args, kwargs, context}`. `context` declares the machine, with the original collector's
//! members: `mem` (the figures `gate` and the command line read, one per read), `drop` (what the one cache-drop attempt answers),
//! `callback` (`"default"`, `"collect"`, or `{raise_on, type, message}` for a callable log that raises on its n-th call),
//! `kind: "drop-provider"` with `helper_exists` and `run_outcome` (for `try_drop_caches` itself), and for `mem_available_mib` the
//! file `<root>/meminfo` that stands in for `/proc/meminfo`. Text containing `@CASE@` is rebased onto the case root. A provider
//! that the case did not describe, or that ran out of figures, is never answered from the real machine: it is a boundary
//! violation, the call is recorded as a collector error, and the program ends with status 77.

use crate::cli::{emit, Run};
use crate::error::{Error, ErrorKind};
use crate::memory::{
    DropSystem, HelperRequest, HelperRun, Host, LogChoice, MeminfoSource, Provider, DROP_HELPER,
    DROP_REQUEST, MEMINFO_PATH,
};
use crate::memory_api::{Environment, Function};
use crate::memory_cli::{execute, print_to_stream, uncaught_block, write_real_stderr, CliHost};
use crate::memory_system::{startup_stdio, FileMeminfo, StdioAtStart};
use crate::model_cli::Streams;
use crate::operation_record::{self, integer, string, text as record_text, Members, ObjectFields};
use crate::pyexpr::Res;
use agent_runtime_support::json::wire::{Record, Text};
use std::io::Read;

/// The exit status of a run that ended in a boundary violation.
pub const BOUNDARY_STATUS: i32 = 77;

/// Exception classes a callable log may be told to raise.
const CALLBACK_CLASSES: [&str; 7] = [
    "RuntimeError",
    "ValueError",
    "TypeError",
    "OSError",
    "KeyError",
    "AssertionError",
    "Exception",
];

/// How the case's log behaves.
#[derive(Clone)]
enum Callback {
    /// No callable: the caller's `log` argument (if any) is data.
    Default,
    /// A callable that records each message; the original value of `callback` is kept for the arguments-after projection.
    Callable {
        shown: Record,
        raise_on: Option<(u64, &'static str, Text<'static>)>,
    },
}

/// The machine of one case, and everything it observed.
pub struct Controlled {
    context: Members,
    meminfo: FileMeminfo,
    callback: Callback,
    trace: Vec<Record>,
    mem_consumed: u64,
    drop_calls: u64,
    callback_calls: u64,
    boundary: Option<String>,
    /// Text of the current standard-error line that is not complete yet (no event is recorded for it).
    pending: Text<'static>,
    /// Everything written to standard error through the program's own streams.
    stderr: Text<'static>,
    live_stderr: bool,
    start: StdioAtStart,
    streams: Streams,
}

fn event(name: &str, fields: Vec<(&str, Record)>) -> Record {
    let mut row = Members::new();
    row.set("event", string(name));
    for (key, value) in fields {
        row.set(key, value);
    }
    Record::Object(row)
}

fn boundary_failure(message: &str) -> Error {
    Error::new(ErrorKind::Boundary, message)
}

impl Controlled {
    /// `root` is the case root (`@CASE@`); `live_stderr` passes standard error through as it is written (the command line).
    pub fn new(context: Members, root: &Text<'static>, live_stderr: bool) -> Res<Controlled> {
        let callback = match context.field("callback") {
            None => Callback::Default,
            Some(Record::String(name)) if name.as_str() == Some("default") => Callback::Default,
            Some(shown @ Record::String(_)) => Callback::Callable {
                shown: shown.clone(),
                raise_on: None,
            },
            Some(shown @ Record::Object(behavior)) => {
                let (
                    Some(Record::Integer(at)),
                    Some(Record::String(class)),
                    Some(Record::String(message)),
                ) = (
                    behavior.field("raise_on"),
                    behavior.field("type"),
                    behavior.field("message"),
                )
                else {
                    return Err(boundary_failure("invalid callback behaviour"));
                };
                let class = CALLBACK_CLASSES
                    .iter()
                    .find(|known| class.as_str() == Some(*known))
                    .ok_or_else(|| boundary_failure("unknown callback exception type"))?;
                let at = at
                    .parse::<u64>()
                    .map_err(|_| boundary_failure("invalid callback behaviour"))?;
                Callback::Callable {
                    shown: shown.clone(),
                    raise_on: Some((at, class, (message).clone().into_owned())),
                }
            }
            Some(_) => return Err(boundary_failure("invalid callback behaviour")),
        };
        let mut meminfo_path = root.clone();
        meminfo_path.push_str("/meminfo");
        Ok(Controlled {
            context,
            meminfo: FileMeminfo::new(crate::model_files::os_path(&meminfo_path)?),
            callback,
            trace: Vec::new(),
            mem_consumed: 0,
            drop_calls: 0,
            callback_calls: 0,
            boundary: None,
            pending: Text::default(),
            stderr: Text::default(),
            live_stderr,
            start: if live_stderr {
                startup_stdio()
            } else {
                StdioAtStart::OPEN
            },
            streams: Streams::default(),
        })
    }

    /// The first boundary violation of the run, if any.
    pub fn boundary(&self) -> Option<&str> {
        self.boundary.as_deref()
    }

    fn violate(&mut self, message: &str) -> Error {
        if self.boundary.is_none() {
            self.boundary = Some(message.to_string());
        }
        boundary_failure(message)
    }

    /// The caller's `log` is a recording callable.
    pub fn log_choice(&self) -> Option<LogChoice> {
        matches!(self.callback, Callback::Callable { .. }).then_some(LogChoice::Callback)
    }

    /// What the arguments hold in place of the recording callable.
    pub fn callback_reference(&self) -> Option<Record> {
        match &self.callback {
            Callback::Default => None,
            Callback::Callable { shown, .. } => {
                let mut reference = Members::new();
                reference.set("callback_ref", shown.clone());
                Some(Record::Object(reference))
            }
        }
    }

    /// `trace`, `context_after`: the observations of the run.
    pub fn observations(&self) -> (Record, Record) {
        let mut state = Members::new();
        state.set("mem_consumed", integer(self.mem_consumed));
        state.set("drop_calls", integer(self.drop_calls));
        state.set("callback_calls", integer(self.callback_calls));
        (Record::Array(self.trace.clone()), Record::Object(state))
    }

    pub fn captured_stderr(&self) -> Text<'static> {
        self.stderr.clone()
    }

    fn flag(&self, name: &str) -> Option<bool> {
        match self.context.field(name) {
            Some(Record::Bool(value)) => Some(*value),
            _ => None,
        }
    }

    fn is_drop_provider(&self) -> bool {
        matches!(self.context.field("kind"), Some(Record::String(kind)) if kind.as_str() == Some("drop-provider"))
    }
}

impl Provider for Controlled {
    fn mem_available_mib(&mut self) -> Res<Record> {
        let Some(Record::Array(figures)) = self.context.field("mem") else {
            return Err(self.violate("unspecified mem provider access"));
        };
        let Some(value) = figures.get(self.mem_consumed as usize).cloned() else {
            return Err(self.violate("mem provider sequence exhausted"));
        };
        self.mem_consumed += 1;
        self.trace
            .push(event("mem", vec![("value", value.clone())]));
        Ok(value)
    }

    fn try_drop_caches(&mut self) -> Res<bool> {
        let Some(value) = self.flag("drop") else {
            return Err(self.violate("unspecified or invalid drop provider access"));
        };
        self.drop_calls += 1;
        self.trace
            .push(event("drop", vec![("value", Record::Bool(value))]));
        Ok(value)
    }
}

impl MeminfoSource for Controlled {
    fn open(&mut self) -> Res<Box<dyn Read>> {
        let mut keywords = Members::new();
        keywords.set("encoding", string("ascii"));
        self.trace.push(event(
            "open",
            vec![
                ("path", string(MEMINFO_PATH)),
                ("args", Record::Array(Vec::new())),
                ("kwargs", Record::Object(keywords)),
            ],
        ));
        self.meminfo.open()
    }
}

impl DropSystem for Controlled {
    fn helper_exists(&mut self) -> bool {
        if !self.is_drop_provider() {
            self.violate("unspecified helper exists request");
            return false;
        }
        let Some(value) = self.flag("helper_exists") else {
            self.violate("missing or invalid helper existence result");
            return false;
        };
        self.trace.push(event(
            "exists",
            vec![
                ("path", string(DROP_HELPER)),
                ("value", Record::Bool(value)),
            ],
        ));
        value
    }

    fn run_helper(&mut self, request: &HelperRequest) -> HelperRun {
        if !self.is_drop_provider() || *request != DROP_REQUEST {
            self.violate("unexpected subprocess request");
            return HelperRun::Failed;
        }
        let Some(Record::Object(outcome)) = self.context.field("run_outcome") else {
            self.violate("unspecified run provider outcome");
            return HelperRun::Failed;
        };
        let exception = match (
            outcome.len(),
            outcome.field("exception"),
            outcome.field("returncode"),
        ) {
            (1, Some(Record::String(name)), None)
                if [
                    "FileNotFoundError",
                    "PermissionError",
                    "TimeoutExpired",
                    "OSError",
                ]
                .iter()
                .any(|known| name.as_str() == Some(*known)) =>
            {
                true
            }
            (1, None, Some(Record::Integer(_))) => false,
            _ => {
                self.violate("missing or invalid run provider result");
                return HelperRun::Failed;
            }
        };
        let argv: Vec<Record> = request.argv.iter().map(|part| string(part)).collect();
        self.trace.push(event(
            "run",
            vec![
                ("argv", Record::Array(argv)),
                ("stdout", string("DEVNULL")),
                ("stderr", string("DEVNULL")),
                ("timeout", integer(request.timeout_seconds)),
            ],
        ));
        if exception {
            return HelperRun::Failed;
        }
        match outcome.field("returncode") {
            Some(Record::Integer(code)) => code
                .parse::<i64>()
                .map_or(HelperRun::Failed, HelperRun::Exited),
            _ => HelperRun::Failed,
        }
    }
}

impl Host for Controlled {
    fn write_stderr(&mut self, text: &str) -> Res<()> {
        self.write_wire_stderr(&Text::from(text.to_owned()))
    }

    fn call_log(&mut self, message: &str) -> Res<()> {
        self.callback_calls += 1;
        self.trace
            .push(event("callback", vec![("message", string(message))]));
        if let Callback::Callable {
            raise_on: Some((at, class, text)),
            ..
        } = &self.callback
        {
            if self.callback_calls == *at {
                return Err(Error::from_wire(ErrorKind::External(class), text.clone()));
            }
        }
        Ok(())
    }
}

impl Environment for Controlled {
    fn meminfo(&mut self) -> &mut dyn MeminfoSource {
        self
    }

    fn drops(&mut self) -> &mut dyn DropSystem {
        self
    }
}

impl CliHost for Controlled {
    fn write_wire_stderr(&mut self, text: &Text<'static>) -> Res<()> {
        // A write that fails is not an event: nothing is recorded for it and the failure ends the call where the write was made. With
        // no standard error at start (command line only) the text is printed on the standard output stream, or nowhere: it is not
        // standard error, so it is neither an event nor captured stderr.
        if self.live_stderr {
            if !self.start.stderr_open {
                if self.start.stdout_open {
                    print_to_stream(&mut self.streams, text);
                }
                return Ok(());
            }
            write_real_stderr(text)?;
        }
        self.stderr.push_text(text);
        self.pending.push_text(text);
        let newline = u32::from('\n');
        loop {
            let at = self
                .pending
                .code_points()
                .collect::<Vec<_>>()
                .iter()
                .position(|&point| point == newline);
            let Some(at) = at else { break };
            let points = self.pending.code_points().collect::<Vec<_>>();
            let line = Text::from_code_points(points[..=at].to_vec());
            self.pending = Text::from_code_points(points[at + 1..].to_vec());
            self.trace.push(event(
                "stderr",
                vec![("text", Record::String(record_text(&line)))],
            ));
        }
        Ok(())
    }

    fn write_stdout(&mut self, text: &str) {
        self.streams.write(&Text::from(text.to_owned()));
    }

    fn parser_error(&mut self, usage: &Text<'static>, message: &Text<'static>) {
        if self.start.stderr_open {
            // Two suppressed writes: a failed one is not an event and does not stop the other.
            for text in [usage, message].into_iter().filter(|text| !text.is_empty()) {
                let _ = self.write_wire_stderr(text);
            }
        } else if self.start.stdout_open && !usage.is_empty() {
            self.streams.write(usage);
        }
    }

    fn parser_help(&mut self, help: &str) {
        if self.start.stdout_open {
            self.write_stdout(help);
        } else if self.start.stderr_open {
            let _ = self.write_stderr(help);
        }
    }

    fn write_uncaught(&mut self, text: &Text<'static>) {
        // The interpreter's report after the program stopped: a failure to write it is ignored and nothing restarts.
        if self.start.stderr_open {
            let _ = write_real_stderr(text);
        }
    }
}

// ── cases ────────────────────────────────────────────────────────────────────────────────────────

/// `@CASE@` replaced by the case root, in every text of the value.
fn rebase(value: &Record, root: &Text<'static>) -> Record {
    match value {
        Record::String(text) => {
            let marker: Vec<u32> = "@CASE@".chars().map(u32::from).collect();
            let points: Vec<_> = text.code_points().collect();
            let mut out = Vec::with_capacity(points.len());
            let mut at = 0;
            while at < points.len() {
                if points[at..].starts_with(&marker) {
                    out.extend(root.code_points());
                    at += marker.len();
                } else {
                    out.push(points[at]);
                    at += 1;
                }
            }
            Record::String(Text::from_code_points(out))
        }
        Record::Array(items) => {
            Record::Array(items.iter().map(|item| rebase(item, root)).collect())
        }
        Record::Object(map) => {
            let mut copy = Members::new();
            for (key, item) in map.iter() {
                copy.push((key.clone(), rebase(item, root)));
            }
            Record::Object(copy)
        }
        other => other.clone(),
    }
}

/// A case read from its JSON text.
pub struct Case {
    pub id: Record,
    function: Option<String>,
    args: Vec<Record>,
    kwargs: Members,
    context: Members,
}

fn spec_error(message: &str) -> Error {
    Error::new(ErrorKind::FixtureSpec, message)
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
        let id = members.field("id").cloned().unwrap_or(Record::Null);
        let function = match members.field("function") {
            Some(Record::String(name)) => name.as_str().map(str::to_owned),
            _ => None,
        };
        let args = match members.field("args") {
            Some(Record::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        let kwargs = match members.field("kwargs") {
            Some(Record::Object(map)) => map.clone(),
            _ => Members::new(),
        };
        let context = match members.field("context") {
            Some(Record::Object(map)) => map.clone(),
            _ => return Err(spec_error("the spec has no context object")),
        };
        Ok(Case {
            id,
            function,
            args,
            kwargs,
            context,
        })
    }

    /// The machine this case describes.
    pub fn machine(&self, root: &Text<'static>, live_stderr: bool) -> Res<Controlled> {
        Controlled::new(self.context.clone(), root, live_stderr)
    }

    pub fn function(&self) -> Option<&str> {
        self.function.as_deref()
    }

    /// The command-line arguments of a command-line case, rebased onto `root`.
    pub fn cli_arguments(&self, root: &Text<'static>) -> Res<Vec<Text<'static>>> {
        self.args
            .iter()
            .map(|argument| match rebase(argument, root) {
                Record::String(text) => Ok(text.clone().into_owned()),
                _ => Err(spec_error("a command-line argument is not text")),
            })
            .collect()
    }
}

fn function_named(name: &str) -> Result<&'static Function, Error> {
    crate::memory_api::resolve(&format!("{}.{name}", crate::memory_api::MODULE))
}

fn finish_record(
    mut row: Members,
    machine: &Controlled,
    streams: Option<(Record, Record, Record, Record)>,
) -> Record {
    let (trace, context_after) = machine.observations();
    row.set("trace", trace);
    row.set("context_after", context_after);
    if let Some((stdout, stderr, args_after, kwargs_after)) = streams {
        row.set("stdout", stdout);
        row.set("stderr", stderr);
        row.set("args_after", args_after);
        row.set("kwargs_after", kwargs_after);
    }
    Record::Object(row)
}

/// Runs one API case in `root`: the control record (the original collector's, without the Python routing) and whether a boundary
/// was violated.
pub fn run_api_case(case: &Case, root: &Text<'static>) -> Res<(Record, bool)> {
    let mut machine = case.machine(root, false)?;
    let Record::Array(mut args) = rebase(&Record::Array(case.args.clone()), root) else {
        unreachable!("a list stays a list")
    };
    let Record::Object(mut kwargs) = rebase(&Record::Object(case.kwargs.clone()), root) else {
        unreachable!("a dict stays a dict")
    };
    let function = function_named(case.function().unwrap_or(""));
    let log = match &function {
        Ok(function) if function.name == "gate" => machine.log_choice(),
        _ => None,
    };
    if machine.log_choice().is_some() {
        kwargs.set("log", Record::Null);
    }
    let outcome =
        function.and_then(|function| function.call(&mut args, &mut kwargs, &mut machine, log));
    let mut row = Members::new();
    row.set("id", case.id.clone());
    if let Some(message) = machine.boundary() {
        row.set("collector_error", string(message));
        let streams = (
            string(""),
            Record::String(record_text(&machine.captured_stderr())),
            Record::Array(Vec::new()),
            Record::Object(Members::new()),
        );
        return Ok((finish_record(row, &machine, Some(streams)), true));
    }
    match &outcome {
        Ok(value) => {
            row.set("kind", string("value"));
            row.set("value", value.clone());
        }
        Err(failure) => {
            row.set("kind", string("exception"));
            row.set("type", string(failure.class()));
            row.set("message", Record::String(failure.wire_message()));
        }
    }
    if let Some(reference) = machine.callback_reference() {
        if kwargs.field("log").is_some() {
            kwargs.set("log", reference);
        }
    }
    let streams = (
        string(""),
        Record::String(record_text(&machine.captured_stderr())),
        Record::Array(args),
        Record::Object(kwargs),
    );
    Ok((finish_record(row, &machine, Some(streams)), false))
}

/// Runs one command-line case in `root` (standard streams are the real ones): the exit status and the control record.
pub fn run_cli_case(
    case: &Case,
    root: &Text<'static>,
    args: &[Text<'static>],
    skill_root: &std::path::Path,
    columns: Option<&str>,
) -> Res<(i32, Record)> {
    let mut machine = case.machine(root, true)?;
    let outcome = execute(
        &mut machine,
        skill_root,
        &crate::cliparse::wire_arguments(args)?,
        columns,
    );
    let mut row = Members::new();
    row.set("id", case.id.clone());
    let status = match &outcome {
        Ok(status) => {
            row.set("kind", string("exit"));
            row.set("type", string("SystemExit"));
            row.set("message", string(&status.to_string()));
            row.set("status", integer(*status));
            *status
        }
        Err(failure) => {
            machine.write_uncaught(&uncaught_block(failure));
            row.set("kind", string("exception"));
            row.set("type", string(failure.class()));
            row.set("message", Record::String(failure.wire_message()));
            row.set("status", integer(1));
            1
        }
    };
    let streams = std::mem::take(&mut machine.streams);
    let status = emit(&Run {
        status,
        stdout: streams.stdout,
        stderr: Text::default(),
        writes: streams.writes,
    });
    if let Some(message) = machine.boundary() {
        let mut collector = Members::new();
        collector.set("id", case.id.clone());
        collector.set("collector_error", string(message));
        return Ok((BOUNDARY_STATUS, finish_record(collector, &machine, None)));
    }
    Ok((status, finish_record(row, &machine, None)))
}
