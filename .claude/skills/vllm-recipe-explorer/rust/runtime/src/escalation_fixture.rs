//! The controlled run of the escalation owner for the checks: the same library over an owned root, with the original collector's
//! control record. Only with the `fixture` feature; no production program has it.
//!
//! The root is `<root>/node/.claude/skills/{vllm-recipe-explorer,adversarial-benchmark}` (the layout the original's fixture builds):
//! the classifier asset, its launcher and the event files are plain files of that tree, and the launcher's environment choices are the
//! caller's environment, as in the original. A case is `{id, function?, args, kwargs, context}`; `context` may add to the globals
//! (`model_add`, `host_add`) or replace `refuted` before the call. `@CASE@` in a text is the root. Nothing here is a classifier: every
//! launcher call is the existing owner's.

use agent_runtime_support::json::wire::Text;
use crate::error::{Error, ErrorKind};
use crate::cli::{emit, Run};
use crate::escalation::{Dependency, Loaded, Raised, Vocabulary};
use crate::escalation_api::call_judge;
use crate::escalation_bridge::Bridge;
use crate::escalation_cli::{execute, CliHost};
use crate::memory_cli::{print_to_stream, write_real_stderr};
use crate::memory_system::{startup_stdio, StdioAtStart};
use crate::model_cli::Streams;
use crate::pyexpr::Res;
use agent_runtime_support::json::wire::Record;
use crate::operation_record::{self, integer, string, Members, ObjectFields};
use crate::model_files::wire_text;
use crate::operation_record::text;
use num_bigint::BigInt;

fn rebase(value: &Record, root: &Text<'static>) -> Record {
    match value {
        Record::String(text) => {
            let marker: Vec<u32> = "@CASE@".chars().map(u32::from).collect();
            let decoded = wire_text(text);
            let points = decoded.code_points().collect::<Vec<_>>();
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
            Record::String(agent_runtime_support::json::wire::Text::from_code_points(out))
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

fn spec_error(message: &str) -> Error {
    Error::new(ErrorKind::FixtureSpec, message)
}

/// A case read from its JSON text.
pub struct Case {
    pub id: Record,
    args: Vec<Record>,
    kwargs: Members,
    context: Members,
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
        let list = |key: &str| match members.field(key) {
            Some(Record::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        let kwargs = match members.field("kwargs") {
            Some(Record::Object(map)) => map.clone(),
            _ => Members::new(),
        };
        let context = match members.field("context") {
            Some(Record::Object(map)) => map.clone(),
            _ => Members::new(),
        };
        Ok(Case {
            id: members.field("id").cloned().unwrap_or(Record::Null),
            args: list("args"),
            kwargs,
            context,
        })
    }

    /// The globals this case calls with: the module's, plus what the context adds.
    pub fn vocabulary(&self) -> Vocabulary {
        let mut vocabulary = Vocabulary::canonical();
        for (name, target) in [("model_add", true), ("host_add", false)] {
            if let Some(Record::Object(added)) = self.context.field(name) {
                let table = if target {
                    &mut vocabulary.model
                } else {
                    &mut vocabulary.host
                };
                for (key, value) in added.iter() {
                    if let Some((_, previous)) = table.iter_mut().find(|(name, _)| name == key) {
                        *previous = value.clone();
                    } else {
                        table.push((key.clone(), value.clone()));
                    }
                }
            }
        }
        if let Some(Record::Array(items)) = self.context.field("refuted") {
            vocabulary.refuted = items.clone();
        }
        vocabulary
    }

    pub fn cli_arguments(&self, root: &Text<'static>) -> Res<Vec<Text<'static>>> {
        self.args
            .iter()
            .map(|argument| match rebase(argument, root) {
                Record::String(text) => Ok(wire_text(&text)),
                _ => Err(spec_error("a command-line argument is not text")),
            })
            .collect()
    }
}

/// `<root>/node/.claude/skills/vllm-recipe-explorer`.
pub fn skill_root(root: &Text<'static>) -> Text<'static> {
    let mut path = root.clone();
    path.push_str("/node/.claude/skills/vllm-recipe-explorer");
    path
}

/// The recording host of one run.
pub struct Controlled {
    bridge: Bridge,
    streams: Streams,
    start: StdioAtStart,
    live: bool,
    captured: Text<'static>,
    pending: Text<'static>,
}

impl Controlled {
    pub fn new(root: &Text<'static>, live: bool) -> Controlled {
        Controlled {
            bridge: Bridge::original_layout(&skill_root(root)).recording(),
            streams: Streams::default(),
            start: if live {
                startup_stdio()
            } else {
                StdioAtStart::OPEN
            },
            live,
            captured: Text::default(),
            pending: Text::default(),
        }
    }

    fn stderr_event(&mut self, text: &Text<'static>) {
        self.captured.push_text(text);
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
            self.bridge
                .note("stderr", vec![("text", Record::String(operation_record::text(&line)))]);
        }
    }

    fn observations(&self) -> (Record, Record) {
        (
            Record::Array(self.bridge.trace().to_vec()),
            Record::Array(self.bridge.rpc().to_vec()),
        )
    }
}

impl Dependency for Controlled {
    fn load(&mut self) -> Result<Loaded, Raised> {
        self.bridge.load()
    }

    fn utc(&mut self, value: &Text<'static>, field: &str) -> Result<Record, Raised> {
        self.bridge.utc(value, field)
    }

    fn kill_events(
        &mut self,
        lines: &[Text<'static>],
        started: &Record,
        ended: &Record,
        tolerance_s: &BigInt,
    ) -> Result<Record, Raised> {
        self.bridge.kill_events(lines, started, ended, tolerance_s)
    }

    fn take_stderr(&mut self) -> Vec<Text<'static>> {
        self.bridge.take_stderr()
    }

    fn record_event(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        self.bridge.note(name, fields);
    }
}

impl CliHost for Controlled {
    fn print_stderr(&mut self, text: &Text<'static>) -> Res<()> {
        if self.live && !self.start.stderr_open {
            if self.start.stdout_open {
                print_to_stream(&mut self.streams, text);
            }
            return Ok(());
        }
        if self.live {
            write_real_stderr(text)?;
        }
        self.stderr_event(text);
        Ok(())
    }

    fn write_stderr(&mut self, text: &Text<'static>) -> Res<()> {
        if self.live && !self.start.stderr_open {
            return Err(Error::new(
                ErrorKind::Attribute,
                "'NoneType' object has no attribute 'write'",
            ));
        }
        if self.live {
            write_real_stderr(text)?;
        }
        self.stderr_event(text);
        Ok(())
    }

    fn write_stdout(&mut self, text: &Text<'static>) {
        self.streams.write(text);
    }

    fn parser_error(&mut self, usage: &Text<'static>, message: &Text<'static>) {
        if self.start.stderr_open {
            for text in [usage, message].into_iter().filter(|text| !text.is_empty()) {
                let _ = self.print_stderr_raw(text);
            }
        } else if self.start.stdout_open && !usage.is_empty() {
            self.streams.write(usage);
        }
    }

    fn parser_help(&mut self, help: &Text<'static>) {
        if self.start.stdout_open {
            self.streams.write(help);
        } else if self.start.stderr_open {
            let _ = self.print_stderr_raw(help);
        }
    }

    fn write_uncaught(&mut self, text: &Text<'static>) {
        if self.start.stderr_open {
            let _ = write_real_stderr(text);
        }
    }
}

impl Controlled {
    /// A write to standard error that is an event when it succeeded (the parser's own writes).
    fn print_stderr_raw(&mut self, text: &Text<'static>) -> Res<()> {
        if self.live {
            write_real_stderr(text)?;
        }
        self.stderr_event(text);
        Ok(())
    }
}

fn finish(
    mut row: Members,
    host: &Controlled,
    vocabulary: &Vocabulary,
    streams: Option<(Text<'static>, Vec<Record>, Members)>,
) -> Record {
    let (trace, rpc) = host.observations();
    row.set("trace", trace);
    row.set("rpc", rpc);
    row.set("globals_before", vocabulary.to_value());
    row.set("globals_after", vocabulary.to_value());
    if let Some((stderr, args, kwargs)) = streams {
        row.set("stdout", string(""));
        row.set("stderr", Record::String(text(&stderr)));
        row.set("args_after", Record::Array(args));
        row.set("kwargs_after", Record::Object(kwargs));
    }
    Record::Object(row)
}

/// Runs one API case in `root`: the control record in the original collector's format.
pub fn run_api_case(case: &Case, root: &Text<'static>) -> Record {
    let mut host = Controlled::new(root, false);
    let vocabulary = case.vocabulary();
    let Record::Array(args) = rebase(&Record::Array(case.args.clone()), root) else {
        unreachable!("a list stays a list")
    };
    let Record::Object(kwargs) = rebase(&Record::Object(case.kwargs.clone()), root) else {
        unreachable!("a dict stays a dict")
    };
    let outcome = call_judge(&mut host, &vocabulary, &args, &kwargs);
    let mut row = Members::new();
    row.set("id", case.id.clone());
    match outcome {
        Ok(value) => {
            row.set("kind", string("value"));
            row.set("value", Record::Object(value));
        }
        Err(raised) => {
            row.set("kind", string("exception"));
            row.set("type", string(&raised.class));
            row.set("message", Record::String(text(&raised.message)));
            row.set("exception_chain", raised.chain_record());
        }
    }
    let stderr = host.captured.clone();
    finish(row, &host, &vocabulary, Some((stderr, args, kwargs)))
}

/// Runs one command-line case in `root` (the standard streams are the real ones): the exit status and the control record.
pub fn run_cli_case(
    case: &Case,
    root: &Text<'static>,
    args: &[Text<'static>],
    columns: Option<&str>,
) -> (i32, Record) {
    let mut host = Controlled::new(root, true);
    let vocabulary = case.vocabulary();
    let args = crate::cliparse::wire_arguments(args).expect("fixture CLI arguments fit OS strings");
    let outcome = execute(&mut host, &vocabulary, &args, columns);
    let mut row = Members::new();
    row.set("id", case.id.clone());
    let status = match outcome {
        Ok(done) => {
            let status = done.status;
            let mut exit = Raised::new("SystemExit", "builtins", Text::from(status.to_string()));
            exit.set_exit_status(status);
            if let Some(context) = done.context {
                exit.cause = Some(Box::new(context));
                exit.via_context = true;
            }
            row.set("kind", string("exit"));
            row.set("type", string("SystemExit"));
            row.set("message", Record::String(text(&exit.message)));
            row.set("exception_chain", exit.chain_record());
            row.set("status", integer(status));
            status
        }
        Err(raised) => {
            let report = if raised.class == "SystemExit" {
                let mut text = raised.message.clone();
                text.push_str("\n");
                text
            } else {
                raised.report()
            };
            host.write_uncaught(&report);
            row.set(
                "kind",
                string(if raised.class == "SystemExit" {
                    "exit"
                } else {
                    "exception"
                }),
            );
            row.set("type", string(&raised.class));
            row.set("message", Record::String(text(&raised.message)));
            row.set("exception_chain", raised.chain_record());
            row.set("status", integer(1));
            1
        }
    };
    let streams = std::mem::take(&mut host.streams);
    let status = emit(&Run {
        status,
        stdout: streams.stdout,
        stderr: Text::default(),
        writes: streams.writes,
    });
    (status, finish(row, &host, &vocabulary, None))
}
