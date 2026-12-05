//! The controlled run of `resolve_build_track` for the checks: the same library, with the original collector's control record. Only with the
//! `fixture` feature; no production program has it.
//!
//! A case is `{id, owner: "resolve_build_track", kind, function, args, kwargs, profile, argv?, files?, label?}`; `@CASE@` in any text of
//! `args`/`kwargs`/`argv` becomes the case root. `files` describes what the CALLER prepared and is never read. The manifest paths are relative to
//! the working directory the caller chose (the root). `profile` (`pyyaml-6.0.3` or `flat`) chooses the dependency the original's `import yaml`
//! meets; the record carries it in `globals_*` as the collector's does.

use crate::api::{call, event, resolve_operation, Capture, Function};
use crate::business::{manifest_sm_keys, source_build_min};
use crate::cli::{conclude, exit_status, run, End};
use crate::dto::encode_record;
use crate::host::{Host, Sink, YamlProfile};
use crate::live::LiveConsole;
use crate::manifest::World;
use crate::tagged::{from_json_argument, json_keywords, Argument, ArgumentMap};
use crate::thrown::{Done, Thrown};

use agent_runtime_support::json::wire::{Record, Text};
use recipe_runtime::error::{Error as OperationError, ErrorKind};
use recipe_runtime::escalation::Raised;
use recipe_runtime::operation_record::{integer, object, string};

pub const OWNER: &str = "resolve_build_track";

pub(crate) fn rebase(value: &Record, root: &Text<'static>) -> Record {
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
        Record::Object(fields) => Record::Object(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), rebase(value, root)))
                .collect(),
        ),
        other => other.clone(),
    }
}

pub(crate) fn spec_error(message: &str) -> OperationError {
    OperationError::new(ErrorKind::External("SpecError"), message)
}

/// A case read from its JSON text.
pub struct Case {
    pub id: Record,
    function: Option<Text<'static>>,
    args: Vec<Record>,
    kwargs: Record,
    argv: Vec<Record>,
    profile: YamlProfile,
    cli: bool,
}

impl Case {
    pub fn parse(bytes: &[u8]) -> Result<Case, OperationError> {
        let members @ Record::Object(_) = crate::protocol_record::read_line(bytes)
            .map_err(|error| spec_error(&format!("the spec is not JSON: {error}")))?
        else {
            return Err(spec_error("the spec is not an object"));
        };
        if !matches!(members.get("owner"), Some(Record::String(owner)) if owner.as_str() == Some(OWNER))
        {
            return Err(spec_error("the owner is resolve_build_track"));
        }
        let profile = match members.get("profile") {
            Some(Record::String(name)) => name
                .as_str()
                .and_then(YamlProfile::from_declared)
                .ok_or_else(|| spec_error("the profile is pyyaml-6.0.3 or flat"))?,
            _ => return Err(spec_error("the spec declares its profile")),
        };
        let list = |key: &str| match members.get(key) {
            Some(Record::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        let kwargs = match members.get("kwargs") {
            Some(map @ Record::Object(_)) => map.clone(),
            _ => Record::Object(Vec::new()),
        };
        let function = match members.get("function") {
            Some(Record::String(name)) => Some(name.clone()),
            _ => None,
        };
        let mut argv = list("argv");
        if members.get("argv").is_none() {
            argv = vec![string(crate::main_cmd::PROGRAM)];
        }
        Ok(Case {
            id: members.get("id").cloned().unwrap_or(Record::Null),
            function,
            args: list("args"),
            kwargs,
            argv,
            profile,
            cli: matches!(members.get("kind"), Some(Record::String(kind)) if kind.as_str() == Some("cli")),
        })
    }

    pub fn is_cli(&self) -> bool {
        self.cli
    }

    fn argv(&self, root: &Text<'static>) -> Result<Vec<std::ffi::OsString>, OperationError> {
        self.argv
            .iter()
            .map(|item| match rebase(item, root) {
                Record::String(text) => {
                    crate::gate_cli::record_arg(&text).map_err(|error| spec_error(&error))
                }
                _ => Err(spec_error("argv holds text only")),
            })
            .collect()
    }

    fn function(&self) -> Result<Function, Raised> {
        match self
            .function
            .as_ref()
            .and_then(|name| name.as_str().map(str::to_owned))
        {
            Some(name) => resolve_operation(&format!("{}.{name}", crate::api::MODULE)),
            None => Err(Raised::plain(
                "AttributeError",
                &format!(
                    "module '{}' has no attribute {}",
                    crate::api::MODULE,
                    self.function
                        .as_ref()
                        .map_or_else(|| "None".to_string(), Text::repr)
                ),
            )),
        }
    }
}

fn globals_of(profile: YamlProfile) -> Record {
    object([
        (
            "SOURCE_BUILD_MIN",
            encode_record(&source_build_min()).unwrap_or(Record::Null),
        ),
        (
            "_MANIFEST_SM_KEYS",
            encode_record(&manifest_sm_keys()).unwrap_or(Record::Null),
        ),
        ("yaml_profile", string(profile.declared())),
    ])
}

pub(crate) fn argv_value(argv: &[std::ffi::OsString]) -> Record {
    Record::Array(
        argv.iter()
            .map(|value| crate::gate_cli::path_record(std::path::Path::new(value)))
            .collect(),
    )
}

pub(crate) fn put_outcome(row: &mut Record, cli: bool, outcome: &Done<Argument>) {
    // a value outside the DTO profile is the program's refusal: a `TypeError` record, never a silent value
    let shown = match outcome {
        Ok(value) => encode_record(value).map_err(|refusal| Thrown::builtin("TypeError", &refusal)),
        Err(thrown) => Err(thrown.clone()),
    };
    match shown {
        Ok(value) => {
            row.set("kind", string(if cli { "return" } else { "value" }));
            row.set("value", value);
        }
        Err(thrown) => {
            let exit = thrown.raised.exit_status().is_some();
            row.set(
                "kind",
                string(if exit && cli { "exit" } else { "exception" }),
            );
            row.set("type", string(thrown.raised.class()));
            row.set("module", string(&thrown.raised.module));
            row.set("message", Record::String(thrown.raised.message.clone()));
            row.set("exception_chain", thrown.chain_record());
            if let Some(code) = thrown.raised.code() {
                row.set("code", code);
            }
        }
    }
}

/// Runs one API case: the control record in the original collector's format.
pub fn run_api_case(case: &Case, root: &std::path::Path, columns: Option<&str>) -> Record {
    use std::os::unix::ffi::OsStrExt;
    let root_text = Text::from_os_bytes(root.as_os_str().as_bytes()).into_owned();
    let root = &root_text;
    let mut row = Record::Object(Vec::new());
    row.set("id", case.id.clone());
    row.set("owner", string(OWNER));
    let argv = match case.argv(root) {
        Ok(argv) => argv,
        Err(failure) => {
            let thrown = Thrown::plain(Raised::from(failure));
            put_outcome(&mut row, false, &Err(thrown));
            return row;
        }
    };
    let args: Vec<_> = case
        .args
        .iter()
        .map(|value| from_json_argument(rebase(value, root)))
        .collect();
    let Record::Object(fields) = rebase(&case.kwargs, root) else {
        unreachable!("object case keywords")
    };
    let kwargs = json_keywords(fields);
    let mut capture = Capture::new(case.profile, true);
    let outcome: Done<Argument> = match case.function() {
        Err(raised) => Err(Thrown::plain(raised)),
        Ok(function) => call(
            function,
            &mut World {
                host: &mut capture,
                argv: crate::gate_cli::Argv(&argv),
                columns,
            },
            &args,
            &kwargs,
        ),
    };
    put_outcome(&mut row, false, &outcome);
    row.set("trace", Record::Array(std::mem::take(&mut capture.trace)));
    row.set("globals_before", globals_of(case.profile));
    row.set("globals_after", globals_of(case.profile));
    row.set(
        "args_after",
        encode_record(&Argument::List(args)).unwrap_or(Record::Null),
    );
    row.set(
        "kwargs_after",
        encode_record(&Argument::Dict(kwargs)).unwrap_or(Record::Null),
    );
    row.set("argv_after", argv_value(&argv));
    row.set(
        "stdout",
        Record::String(
            agent_runtime_support::json::wire::Text::from_os_bytes(&capture.stdout).into_owned(),
        ),
    );
    row.set("stderr", string(&capture.stderr));
    row
}

/// The recording console of a command-line run: the production console's live standard output, the trace of the file steps.
pub(crate) struct Controlled {
    pub(crate) live: LiveConsole,
    pub(crate) trace: Vec<Record>,
}

impl Sink for Controlled {
    fn out_bytes(&mut self, bytes: &[u8]) -> Done<()> {
        self.live.out_bytes(bytes)
    }

    fn err(&mut self, text: &str) -> Done<()> {
        self.live.err(text)
    }

    fn parser_help(&mut self, help: &str) {
        self.live.parser_help(help);
    }

    fn parser_error(&mut self, usage: &str, message: &str) {
        self.live.parser_error(usage, message);
    }

    fn take_parser_failure(&mut self) -> Option<Box<Thrown>> {
        self.live.take_parser_failure()
    }

    fn tracing(&self) -> bool {
        true
    }

    fn trace(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        self.trace.push(event(name, fields));
    }
}

impl Host for Controlled {
    fn import_yaml(&mut self) -> Done<()> {
        self.live.import_yaml()
    }
}

/// Runs one command-line case (the standard streams are the real ones): the exit status and the control record.
pub fn run_cli_case(case: &Case, root: &std::path::Path, columns: Option<&str>) -> (i32, Record) {
    use std::os::unix::ffi::OsStrExt;
    let root_text = Text::from_os_bytes(root.as_os_str().as_bytes()).into_owned();
    let root = &root_text;
    let mut row = Record::Object(Vec::new());
    row.set("id", case.id.clone());
    row.set("owner", string(OWNER));
    let argv = match case.argv(root) {
        Ok(argv) => argv,
        Err(failure) => {
            put_outcome(&mut row, true, &Err(Thrown::plain(Raised::from(failure))));
            row.set("status", integer(1));
            return (1, row);
        }
    };
    let mut console = Controlled {
        live: LiveConsole::new(case.profile),
        trace: Vec::new(),
    };
    let end = run(&mut console, crate::gate_cli::Argv(&argv), columns);
    let status = match &end {
        End::Returned => {
            put_outcome(&mut row, true, &Ok(Argument::None));
            0
        }
        End::Exited(thrown) => {
            put_outcome(&mut row, true, &Err(thrown.clone()));
            exit_status(thrown)
        }
        End::Raised(thrown) => {
            put_outcome(&mut row, true, &Err(thrown.clone()));
            1
        }
    };
    let trace = std::mem::take(&mut console.trace);
    row.set("trace", Record::Array(trace));
    row.set("globals_before", globals_of(case.profile));
    row.set("globals_after", globals_of(case.profile));
    row.set(
        "args_after",
        encode_record(&Argument::List(Vec::new())).unwrap_or(Record::Null),
    );
    row.set(
        "kwargs_after",
        encode_record(&Argument::Dict(ArgumentMap::new())).unwrap_or(Record::Null),
    );
    row.set("argv_after", argv_value(&argv));
    row.set("status", integer(status));
    // The process ends as the interpreter ends it: an uncaught exception is reported, the streams are closed (the flush of standard output
    // can still fail: status 120 while the record above says what `main` itself did).
    let status = conclude(&mut console.live, end);
    (status, row)
}
