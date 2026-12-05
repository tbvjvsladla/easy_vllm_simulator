//! The controlled run of the escalation owner for the checks: the same library over an owned root, with the original collector's
//! control record. Only with the `fixture` feature; no production program has it.
//!
//! The root is `<root>/node/.claude/skills/{vllm-recipe-explorer,adversarial-benchmark}` (the layout the original's fixture builds):
//! the classifier asset, its launcher and the event files are plain files of that tree, and the launcher's environment choices are the
//! caller's environment, as in the original. A case is `{id, function?, args, kwargs, context}`; `context` may add to the globals
//! (`model_add`, `host_add`) or replace `refuted` before the call. `@CASE@` in a text is the root. Nothing here is a classifier: every
//! launcher call is the existing owner's.

use crate::cli::{emit, Run};
use crate::error::{Error, ErrorKind};
use crate::escalation::{Dependency, Loaded, Raised, Vocabulary};
use crate::escalation_api::call_judge;
use crate::escalation_bridge::Bridge;
use crate::escalation_cli::{execute, CliHost};
use crate::memory_cli::{print_to_stream, write_real_stderr};
use crate::memory_system::{startup_stdio, StdioAtStart};
use crate::model_cli::Streams;
use std::ffi::OsString;
use std::path::Path;

use crate::operation_record::{self, integer, string, Members, ObjectFields};
use crate::pyexpr::Res;
use agent_runtime_support::json::wire::Record;
use num_bigint::BigInt;

fn rebase(value: &Record, root: &Path) -> Record {
    crate::operation_record::rebase_records(value, &[("@CASE@", root.as_os_str())])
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

/// `<root>/node/.claude/skills/vllm-recipe-explorer`.
pub fn skill_root(root: &Path) -> std::path::PathBuf {
    root.join("node/.claude/skills/vllm-recipe-explorer")
}

/// The recording host of one run.
pub struct Controlled {
    bridge: Bridge,
    streams: Streams,
    start: StdioAtStart,
    live: bool,
    captured: String,
    pending: String,
}

impl Controlled {
    pub fn new(root: &Path, live: bool) -> Controlled {
        Controlled {
            bridge: Bridge::original_layout(&skill_root(root)).recording(),
            streams: Streams::default(),
            start: if live {
                startup_stdio()
            } else {
                StdioAtStart::OPEN
            },
            live,
            captured: String::new(),
            pending: String::new(),
        }
    }

    fn stderr_event(&mut self, text: &str) {
        self.captured.push_str(text);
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
            self.bridge.note(
                "stderr",
                vec![(
                    "text",
                    Record::String(operation_record::text(&line.to_owned().into())),
                )],
            );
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

    fn utc(&mut self, value: &str, field: &str) -> Result<Record, Raised> {
        self.bridge.utc(value, field)
    }

    fn kill_events(
        &mut self,
        lines: &[String],
        started: &Record,
        ended: &Record,
        tolerance_s: &BigInt,
    ) -> Result<Record, Raised> {
        self.bridge.kill_events(lines, started, ended, tolerance_s)
    }

    fn take_stderr(&mut self) -> Vec<String> {
        self.bridge.take_stderr()
    }

    fn record_event(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        self.bridge.note(name, fields);
    }
}

impl CliHost for Controlled {
    fn print_stderr(&mut self, text: &str) -> Res<()> {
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

    fn write_stderr(&mut self, text: &str) -> Res<()> {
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

    fn write_stdout(&mut self, text: &str) {
        self.streams.write(text);
    }

    fn parser_error(&mut self, usage: &str, message: &str) {
        if self.start.stderr_open {
            for text in [usage, message].into_iter().filter(|text| !text.is_empty()) {
                let _ = self.print_stderr_raw(text);
            }
        } else if self.start.stdout_open && !usage.is_empty() {
            self.streams.write(usage);
        }
    }

    fn parser_help(&mut self, help: &str) {
        if self.start.stdout_open {
            self.streams.write(help);
        } else if self.start.stderr_open {
            let _ = self.print_stderr_raw(help);
        }
    }

    fn write_uncaught(&mut self, text: &str) {
        if self.start.stderr_open {
            let _ = write_real_stderr(text);
        }
    }
}

impl Controlled {
    /// A write to standard error that is an event when it succeeded (the parser's own writes).
    fn print_stderr_raw(&mut self, text: &str) -> Res<()> {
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
    streams: Option<(String, Vec<Record>, Members)>,
) -> Record {
    let (trace, rpc) = host.observations();
    row.set("trace", trace);
    row.set("rpc", rpc);
    row.set("globals_before", vocabulary.to_value());
    row.set("globals_after", vocabulary.to_value());
    if let Some((stderr, args, kwargs)) = streams {
        row.set("stdout", string(""));
        row.set("stderr", crate::operation_record::string(&stderr));
        row.set("args_after", Record::Array(args));
        row.set("kwargs_after", Record::Object(kwargs));
    }
    Record::Object(row)
}

/// Runs one API case in `root`: the control record in the original collector's format.
pub fn run_api_case(case: &Case, root: &Path) -> Record {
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
            row.set("type", string(raised.class()));
            row.set("message", crate::operation_record::string(&raised.message));
            row.set("exception_chain", raised.chain_record());
        }
    }
    let stderr = host.captured.clone();
    finish(row, &host, &vocabulary, Some((stderr, args, kwargs)))
}

/// Runs one command-line case in `root` (the standard streams are the real ones): the exit status and the control record.
pub fn run_cli_case(
    case: &Case,
    root: &Path,
    args: &[OsString],
    columns: Option<&str>,
) -> (i32, Record) {
    let mut host = Controlled::new(root, true);
    let vocabulary = case.vocabulary();
    let outcome = execute(&mut host, &vocabulary, args, columns);
    let mut row = Members::new();
    row.set("id", case.id.clone());
    let status = match outcome {
        Ok(done) => {
            let status = done.status;
            let mut exit = Raised::exit(status);
            if let Some(context) = done.context {
                exit.cause = Some(Box::new(context));
                exit.via_context = true;
            }
            row.set("kind", string("exit"));
            row.set("type", string("SystemExit"));
            row.set("message", crate::operation_record::string(&exit.message));
            row.set("exception_chain", exit.chain_record());
            row.set("status", integer(status));
            status
        }
        Err(raised) => {
            let report = if raised.exit_status().is_some() {
                let mut text = raised.message.clone();
                text.push('\n');
                text
            } else {
                raised.report()
            };
            host.write_uncaught(&report);
            row.set(
                "kind",
                string(if raised.exit_status().is_some() {
                    "exit"
                } else {
                    "exception"
                }),
            );
            row.set("type", string(raised.class()));
            row.set("message", crate::operation_record::string(&raised.message));
            row.set("exception_chain", raised.chain_record());
            row.set("status", integer(1));
            1
        }
    };
    let streams = std::mem::take(&mut host.streams);
    let status = emit(&Run {
        status,
        stdout: streams.stdout,
        stderr: String::new(),
        writes: streams.writes,
    });
    (status, finish(row, &host, &vocabulary, None))
}
