//! The controlled run of `cleanup_docker` for the checks: the same library, with the original collector's control record. Only with the
//! `fixture` feature; no production program has it.
//!
//! A case is `{id, owner: "cleanup_docker", function?, args, kwargs, context, ...}`; `@CASE@` in any text of `args`/`kwargs`/`context`
//! becomes the case root. `files`, `process`, `label`, `observation`, `stdin_hex` describe what the CALLER prepared or why the case exists
//! and are never read. The default `REPO` is `ROOT/node` (the layout the collector's source file implies), `context.REPO` replaces it,
//! `context.argv` (API) follows the program name, the command line's `args` are the arguments; `context.python_script_path` is the Python
//! import routing and does not exist here (the record has no `python_routing`). The file reads and the child processes are real: the
//! caller runs the fixture with its own stand-in `docker` as `PATH`.

use crate::cleanup_api::{call, resolve, trace_event, trace_stderr, Capture, Globals};
use crate::cleanup_cli::{conclude, end, exit_status, End, LiveConsole};
use crate::cleanup_docker::{dto, CleanupConsole, Done, Thrown, World, MODULE};
use crate::error::{Error, ErrorKind};
use crate::escalation::Raised;
use crate::memory_cli::write_real_stderr;
use crate::memory_system::{startup_stdio, StdioAtStart};
use crate::model_files::{join, record_path};
use crate::operation_record::{code_text, integer, string, Members, ObjectFields};
use crate::pyexpr::Res;
use crate::transform_cli::Console;
use agent_runtime_support::json::wire::{self, Record, Text};

fn rebase_text(text: &Text<'static>, root: &Text<'static>) -> Text<'static> {
    let marker: Vec<u32> = "@CASE@".chars().map(u32::from).collect();
    let points = text.code_points().collect::<Vec<_>>();
    let mut remaining = points.as_slice();
    let mut out = Vec::with_capacity(remaining.len());
    while let Some((&point, tail)) = remaining.split_first() {
        if let Some(rest) = remaining.strip_prefix(marker.as_slice()) {
            out.extend(root.code_points());
            remaining = rest;
        } else {
            out.push(point);
            remaining = tail;
        }
    }
    Text::from_code_points(out)
}

fn rebase(value: &Record, root: &Text<'static>) -> Record {
    match value {
        Record::String(text) => code_text(&rebase_text(&(text).clone().into_owned(), root)),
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
    function: Option<Text<'static>>,
    args: Vec<Record>,
    kwargs: Members,
    repo: Option<Record>,
    argv: Vec<Record>,
}

impl Case {
    pub fn parse(text: &Text<'static>) -> Res<Case> {
        let Record::Object(members) = wire::from_code_points(text.code_points(), false)
            .map_err(|error| spec_error(&format!("the spec is not JSON: {error}")))?
        else {
            return Err(spec_error("the spec is not an object"));
        };
        if !matches!(members.field("owner"), Some(Record::String(owner)) if owner.as_str() == Some(MODULE))
        {
            return Err(spec_error("the owner is cleanup_docker"));
        }
        let (mut repo, mut argv) = (None, Vec::new());
        if let Some(Record::Object(context)) = members.field("context") {
            for (key, value) in context.iter() {
                if key.as_str() == Some("REPO") {
                    repo = Some(value.clone());
                } else if key.as_str() == Some("argv") {
                    let Record::Array(items) = value else {
                        return Err(spec_error("context.argv is a list"));
                    };
                    argv = items.clone();
                } else if key.as_str() != Some("python_script_path") {
                    return Err(spec_error(
                        "the context holds REPO, argv and python_script_path only",
                    ));
                }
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
            Some(Record::String(name)) => Some((name).clone().into_owned()),
            _ => None,
        };
        Ok(Case {
            id: members.field("id").cloned().unwrap_or(Record::Null),
            function,
            args: list("args"),
            kwargs,
            repo,
            argv,
        })
    }

    /// The globals of the case over `root`: the default `REPO` (`root/node`), the script path as `sys.argv[0]`, then `context.argv`.
    fn globals(&self, root: &Text<'static>) -> Res<Globals> {
        let node = join(root, &Text::from("node"));
        let mut script = node.clone();
        for part in [
            ".claude",
            "skills",
            "vllm-recipe-explorer",
            "scripts",
            "cleanup_docker.sh",
        ] {
            script = join(&script, &Text::from(part.to_string()));
        }
        let mut argv = vec![script];
        for item in &self.argv {
            match item {
                Record::String(text) => argv.push(rebase_text(&(text).clone().into_owned(), root)),
                _ => return Err(spec_error("context.argv holds text only")),
            }
        }
        Ok(Globals {
            repo: self
                .repo
                .as_ref()
                .map_or(code_text(&node), |repo| rebase(repo, root)),
            argv,
        })
    }

    /// The command line's arguments (after the program name), rebased.
    pub fn cli_arguments(&self, root: &Text<'static>) -> Res<Vec<Text<'static>>> {
        self.args
            .iter()
            .map(|argument| match argument {
                Record::String(text) => Ok(rebase_text(&(text).clone().into_owned(), root)),
                _ => Err(spec_error("a command-line argument is not text")),
            })
            .collect()
    }
}

fn thrown_fields(row: &mut Members, thrown: &Thrown) {
    row.set("type", string(thrown.raised.class()));
    row.set("message", code_text(&thrown.raised.message));
    row.set("exception_chain", thrown.chain());
}

/// Runs one API case: the control record in the original collector's format (without `python_routing`).
pub fn run_api_case(case: &Case, root: &Text<'static>, columns: Option<&str>) -> Record {
    let mut row = Members::new();
    row.set("id", case.id.clone());
    row.set("owner", string(MODULE));
    let globals = match case.globals(root) {
        Ok(globals) => globals,
        Err(failure) => {
            row.set("kind", string("exception"));
            thrown_fields(&mut row, &Thrown::plain(Raised::from(failure)));
            return Record::Object(row);
        }
    };
    let Record::Array(args) = rebase(&Record::Array(case.args.clone()), root) else {
        unreachable!("a list stays a list")
    };
    let Record::Object(kwargs) = rebase(&Record::Object(case.kwargs.clone()), root) else {
        unreachable!("a dict stays a dict")
    };
    let mut capture = Capture::new(true);
    let function = case
        .function
        .as_ref()
        .and_then(|name| name.as_str().map(str::to_owned))
        .map(|name| format!("{MODULE}.{name}"))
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
        })
        .and_then(|operation| resolve(&operation));
    let outcome: Done<Record> = match function {
        Err(raised) => Err(Thrown::plain(raised)),
        Ok(function) => call(
            function,
            &mut World {
                console: &mut capture,
                tracing: true,
            },
            &globals,
            columns,
            &args,
            &kwargs,
        ),
    };
    match &outcome {
        Ok(value) => {
            row.set("kind", string("value"));
            row.set("value", value.clone());
        }
        Err(thrown) => {
            row.set("kind", string("exception"));
            thrown_fields(&mut row, thrown);
        }
    }
    row.set("trace", Record::Array(std::mem::take(&mut capture.trace)));
    row.set("globals_before", globals.to_value());
    row.set("globals_after", globals.to_value());
    row.set("stdout", code_text(&capture.stdout));
    row.set("stderr", code_text(&capture.stderr));
    row.set("args_after", Record::Array(args));
    row.set("kwargs_after", Record::Object(kwargs));
    Record::Object(row)
}

/// The recording console of a command-line run: the production console's live standard output, the trace of the steps.
struct Controlled {
    live: LiveConsole,
    start: StdioAtStart,
    trace: Vec<Record>,
    pending: Text<'static>,
}

impl Controlled {
    fn new() -> Controlled {
        Controlled {
            live: LiveConsole::new(),
            start: startup_stdio(),
            trace: Vec::new(),
            pending: Text::default(),
        }
    }

    fn write_stderr(&mut self, text: &Text<'static>) -> Res<()> {
        write_real_stderr(text)?;
        trace_stderr(&mut self.pending, &mut self.trace, text);
        Ok(())
    }
}

impl CleanupConsole for Controlled {
    fn out(&mut self, text: &Text<'static>) -> Done<()> {
        self.live.out(text)
    }

    fn take_parser_failure(&mut self) -> Option<Box<Thrown>> {
        self.live.take_parser_failure()
    }

    fn err(&mut self, text: &Text<'static>) -> Done<()> {
        if self.start.stderr_open {
            self.write_stderr(text)
                .map_err(|failure| Thrown::plain(Raised::from(failure)))
        } else {
            self.live.out(text)
        }
    }
}

impl Console for Controlled {
    fn print_stderr(&mut self, text: &Text<'static>) -> Res<()> {
        if self.start.stderr_open {
            self.write_stderr(text)
        } else {
            let _ = self.live.out(text);
            Ok(())
        }
    }

    fn write_stdout(&mut self, text: &Text<'static>) {
        let _ = self.live.out(text);
    }

    fn parser_error(&mut self, usage: &Text<'static>, message: &Text<'static>) {
        if self.start.stderr_open {
            for text in [usage, message].into_iter().filter(|text| !text.is_empty()) {
                let _ = self.write_stderr(text);
            }
        } else if self.start.stdout_open && !usage.is_empty() {
            self.live.parser_stdout(usage);
        }
    }

    fn parser_help(&mut self, help: &Text<'static>) {
        if self.start.stdout_open {
            self.live.parser_stdout(help);
        } else if self.start.stderr_open {
            let _ = self.write_stderr(help);
        }
    }

    fn write_uncaught(&mut self, text: &Text<'static>) {
        self.live.write_uncaught(text);
    }

    fn observe_wire(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        self.trace.push(trace_event(name, fields));
    }

    fn read_stdin(&mut self) -> Result<Text<'static>, Raised> {
        crate::transform_cli::read_process_stdin()
    }
}

/// Runs one command-line case (the standard streams are the real ones): the exit status and the control record.
pub fn run_cli_case(case: &Case, root: &Text<'static>, columns: Option<&str>) -> (i32, Record) {
    let mut row = Members::new();
    row.set("id", case.id.clone());
    row.set("owner", string(MODULE));
    let setup = case.globals(root).and_then(|mut globals| {
        let arguments = case.cli_arguments(root)?;
        globals.argv.truncate(1);
        globals.argv.extend(arguments);
        Ok(globals)
    });
    let globals = match setup {
        Ok(globals) => globals,
        Err(failure) => {
            row.set("kind", string("exception"));
            thrown_fields(&mut row, &Thrown::plain(Raised::from(failure)));
            row.set("status", integer(1));
            return (1, Record::Object(row));
        }
    };
    let mut console = Controlled::new();
    let repo = record_path(&globals.repo, false);
    let end = end(crate::cleanup_docker::main_with_repo(
        &mut crate::cleanup_docker::World {
            console: &mut console,
            tracing: true,
        },
        repo.as_ref().map_err(Clone::clone),
        &globals.argv,
        false,
        columns,
    ));
    let status = match &end {
        End::Returned => {
            row.set("kind", string("return"));
            row.set("value", dto::none());
            0
        }
        End::Exited(thrown) => {
            row.set("kind", string("exit"));
            thrown_fields(&mut row, thrown);
            exit_status(thrown)
        }
        End::Raised(thrown) => {
            row.set("kind", string("exception"));
            thrown_fields(&mut row, thrown);
            1
        }
    };
    row.set("status", integer(status));
    // The process ends as the interpreter ends it: an uncaught exception is reported, the streams are closed (the flush of standard
    // output can still fail: status 120 while the record above says what `main` itself did).
    let status = conclude(&mut console.live, end);
    let trace = std::mem::take(&mut console.trace);
    row.set("trace", Record::Array(trace));
    row.set("globals_before", globals.to_value());
    row.set("globals_after", globals.to_value());
    (status, Record::Object(row))
}
