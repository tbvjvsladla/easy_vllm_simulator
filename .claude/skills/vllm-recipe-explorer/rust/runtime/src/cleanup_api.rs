//! `recipe_cleanup_api`: the four `cleanup_docker` operations as a JSON-lines service, wire-compatible with the other recipe services
//! (the transport is `ABI.md` of the R32 round; the final text is in `PORTING.md`).
//!
//! * `constants`: `{"cleanup_docker": {"REPO": <default REPO of the installed binary>}}`.
//! * `evaluate-jsonl`: one request per line `{id, operation, args, kwargs, globals?}` with `operation` one of
//!   `cleanup_docker.{_run, preserve_set, list_images, main}`; one record per request:
//!   `{id, kind: "value", value, stdout, stderr, args_after, kwargs_after}` or `{id, kind: "exception", type, message, exception_chain, stdout,
//!   stderr, args_after, kwargs_after}`. `globals` is a member of its own (never a business keyword): `REPO` (any JSON value, the module
//!   global as a path value) and `argv` (the whole `sys.argv`, strings). The file reads and the child processes are real.

use crate::cleanup_cli::PROGRAM;
use crate::cleanup_docker::{
    dto, list_images, main, preserve_set, CleanupConsole, Done, Thrown, World, MODULE,
};
use crate::cleanup_process::run_text;
use crate::escalation::Raised;
use crate::model_files::{record_path, wire_text};
use crate::operation_record::{self, bind, code_text, object, string, Members, ObjectFields};
use crate::pyexpr::Res;
use crate::transform_cli::Console;
use agent_runtime_support::text::Failure;
use agent_runtime_support::json::call::{optional, required, Param, Signature};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::text::CodePointString as PyStr;

fn sixty() -> Value {
    Value::from(60)
}

fn falsy() -> Value {
    Value::Bool(false)
}

const RUN: &[Param] = &[required("cmd"), optional("timeout", sixty)];
const CANONICAL: &[Param] = &[optional("canonical_only", falsy)];
const NOTHING: &[Param] = &[];

/// The four operations.
#[derive(Clone, Copy)]
pub enum Function {
    Run,
    Preserve,
    ListImages,
    Main,
}

impl Function {
    pub fn named(name: &str) -> Option<Function> {
        Some(match name {
            "_run" => Function::Run,
            "preserve_set" => Function::Preserve,
            "list_images" => Function::ListImages,
            "main" => Function::Main,
            _ => return None,
        })
    }

    fn signature(self) -> Signature {
        let (name, params) = match self {
            Function::Run => ("_run", RUN),
            Function::Preserve => ("preserve_set", CANONICAL),
            Function::ListImages => ("list_images", NOTHING),
            Function::Main => ("main", CANONICAL),
        };
        Signature {
            name,
            params,
            rest: false,
        }
    }
}

/// The two module values a call can read: `REPO` and `sys.argv`.
#[derive(Clone)]
pub struct Globals {
    pub repo: Record,
    pub argv: Vec<PyStr>,
}

impl Globals {
    /// The defaults: the given default `REPO` and the program name alone.
    pub fn defaults(repo: &PyStr) -> Globals {
        Globals {
            repo: code_text(repo),
            argv: vec![PyStr::new(PROGRAM)],
        }
    }

    pub fn to_value(&self) -> Record {
        let mut map = Members::new();
        map.set("REPO", self.repo.clone());
        map.set(
            "argv",
            Record::Array(self.argv.iter().map(code_text).collect()),
        );
        Record::Object(map)
    }

    /// Takes the members a request's `globals` names; anything else is refused with the reason.
    pub fn replace_from(&mut self, given: &Record) -> Result<(), String> {
        let Record::Object(members) = given else {
            return Err("globals must be an object".to_string());
        };
        for (key, _) in members.iter() {
            if !matches!(key.as_str(), Some("REPO" | "argv")) {
                return Err(format!("globals holds REPO and argv only: {}", wire_text(key).repr()));
            }
        }
        if let Some(repo) = members.field("REPO") {
            self.repo = repo.clone();
        }
        if let Some(argv) = members.field("argv") {
            let Record::Array(items) = argv else {
                return Err("argv must be an array of strings".to_string());
            };
            let mut strings = Vec::new();
            for item in items {
                let Record::String(text) = item else {
                    return Err("argv must be an array of strings".to_string());
                };
                strings.push(wire_text(text));
            }
            self.argv = strings;
        }
        Ok(())
    }
}

/// The constants, keyed by owner.
pub fn constants(repo: &PyStr) -> Record {
    object([(MODULE, object([("REPO", code_text(repo))]))])
}

/// Resolves `cleanup_docker.function`.
pub fn resolve(operation: &str) -> Result<Function, Raised> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    if module != MODULE {
        return Err(Raised::plain(
            "ModuleNotFoundError",
            &format!("No module named '{module}'"),
        ));
    }
    Function::named(name).ok_or_else(|| {
        Raised::plain(
            "AttributeError",
            &format!("module '{module}' has no attribute '{name}'"),
        )
    })
}

pub(crate) fn trace_event(name: &str, fields: Vec<(&str, Record)>) -> Record {
    let mut row = Members::new();
    row.set("event", string(name));
    for (key, value) in fields {
        row.set(key, value);
    }
    Record::Object(row)
}

pub(crate) fn trace_stderr(pending: &mut PyStr, trace: &mut Vec<Record>, text: &PyStr) {
    pending.push_py(text);
    let points = pending.code_points();
    let mut start = 0;
    for (at, &point) in points.iter().enumerate() {
        if point == u32::from('\n') {
            let line = PyStr::from_code_points(points[start..=at].to_vec());
            trace.push(trace_event("stderr", vec![("text", code_text(&line))]));
            start = at + 1;
        }
    }
    if start != 0 {
        *pending = PyStr::from_code_points(points[start..].to_vec());
    }
}

/// What an API call printed (and, in a check, the ordered record of its file and process steps).
#[derive(Default)]
pub struct Capture {
    pub stdout: PyStr,
    pub stderr: PyStr,
    pub tracing: bool,
    pub trace: Vec<Record>,
    pending: PyStr,
}

impl Capture {
    pub fn new(tracing: bool) -> Capture {
        Capture {
            tracing,
            ..Capture::default()
        }
    }

    fn write_stderr(&mut self, text: &PyStr) {
        self.stderr.push_py(text);
        if self.tracing {
            trace_stderr(&mut self.pending, &mut self.trace, text);
        }
    }
}

impl CleanupConsole for Capture {
    fn out(&mut self, text: &PyStr) -> Done<()> {
        self.stdout.push_py(text);
        Ok(())
    }

    fn err(&mut self, text: &PyStr) -> Done<()> {
        self.write_stderr(text);
        Ok(())
    }
}

impl Console for Capture {
    fn print_stderr(&mut self, text: &PyStr) -> Res<()> {
        self.write_stderr(text);
        Ok(())
    }

    fn write_stdout(&mut self, text: &PyStr) {
        self.stdout.push_py(text);
    }

    fn parser_error(&mut self, usage: &PyStr, message: &PyStr) {
        for text in [usage, message].into_iter().filter(|text| !text.is_empty()) {
            self.write_stderr(text);
        }
    }

    fn parser_help(&mut self, help: &PyStr) {
        self.stdout.push_py(help);
    }

    fn write_uncaught(&mut self, _text: &PyStr) {}

    fn observe_wire(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        if self.tracing {
            self.trace.push(trace_event(name, fields));
        }
    }

    fn read_stdin(&mut self) -> Result<PyStr, Raised> {
        Ok(PyStr::default())
    }
}

/// Binds the arguments as Python does and runs the function; the value is the function's typed DTO.
pub fn call(
    function: Function,
    world: &mut World<'_>,
    globals: &Globals,
    columns: Option<&str>,
    args: &[Record],
    kwargs: &Members,
) -> Done<Record> {
    let bound = bind(&function.signature(), args, kwargs)
        .map_err(|failure| Thrown::plain(Raised::from(failure)))?;
    match function {
        Function::Run => {
            let (code, out) = run_text(world, &bound[0], &bound[1]);
            Ok(dto::run_tuple(code, &out))
        }
        Function::Preserve => {
            let repo = record_path(&globals.repo, false)
                .map_err(|failure| Thrown::plain(Raised::from(failure)))?;
            preserve_set(world, &repo, bound[0].is_truthy()).map(|keep| dto::preserve_tuple(&keep))
        }
        Function::ListImages => list_images(world).map(dto::json),
        Function::Main => {
            main(
                world,
                record_path(&globals.repo, false).as_ref().map_err(Clone::clone),
                &globals.argv,
                bound[0].is_truthy(),
                columns,
            )
            .map(|()| dto::none())
        }
    }
}

/// The answer of a call: the outcome with the streams and the arguments after it.
pub fn record(
    id: Record,
    outcome: Done<Record>,
    stdout: &PyStr,
    stderr: &PyStr,
    args: Vec<Record>,
    kwargs: Members,
) -> Record {
    let mut row = Members::new();
    row.set("id", id);
    match outcome {
        Ok(value) => {
            row.set("kind", string("value"));
            row.set("value", value);
        }
        Err(thrown) => {
            row.set("kind", string("exception"));
            row.set("type", string(&thrown.raised.class));
            row.set("message", code_text(&thrown.raised.message));
            row.set("exception_chain", thrown.chain());
        }
    }
    row.set("stdout", code_text(stdout));
    row.set("stderr", code_text(stderr));
    row.set("args_after", Record::Array(args));
    row.set("kwargs_after", Record::Object(kwargs));
    Record::Object(row)
}

fn request_record(id: Record, message: &str) -> Record {
    record(
        id,
        Err(Thrown::plain(Raised::from(Failure::new(
            "RequestError",
            message,
        )))),
        &PyStr::default(),
        &PyStr::default(),
        Vec::new(),
        Members::new(),
    )
}

/// What a service run is configured with: the default `REPO` and the terminal width.
pub struct Defaults {
    pub repo: PyStr,
    pub columns: Option<String>,
}

/// Answers one request line on `console` (the files are read, the processes run and every real write goes through `console`). The
/// streams of the record are empty: what the call wrote is whatever `console` did with it.
pub fn answer_on(line: &PyStr, defaults: &Defaults, console: &mut dyn CleanupConsole) -> Record {
    let request = match operation_record::request(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let mut globals = Globals::defaults(&defaults.repo);
    if let Some(given) = request.globals.as_ref() {
        if let Err(problem) = globals.replace_from(given) {
            return request_record(request.id.clone(), &problem);
        }
    }
    let outcome = match resolve(&request.operation) {
        Err(raised) => Err(Thrown::plain(raised)),
        Ok(function) => call(
            function,
            &mut World {
                console,
                tracing: false,
            },
            &globals,
            defaults.columns.as_deref(),
            &request.args,
            &request.kwargs,
        ),
    };
    record(
        request.id,
        outcome,
        &PyStr::default(),
        &PyStr::default(),
        request.args,
        request.kwargs,
    )
}

/// Answers one request line (the files are read and the processes run); what the call printed is in the record.
pub fn answer(line: &PyStr, defaults: &Defaults) -> Record {
    let mut capture = Capture::new(false);
    let mut row = answer_on(line, defaults, &mut capture);
    row.set("stdout", code_text(&capture.stdout));
    row.set("stderr", code_text(&capture.stderr));
    row
}

/// One output line of a record.
pub fn render(row: &Record) -> Result<String, Failure> {
    operation_record::render_line(row)
}

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each.
pub fn evaluate_jsonl(input: &[u8], defaults: &Defaults) -> Result<Vec<u8>, Failure> {
    operation_record::evaluate_jsonl(input, |line| answer(line, defaults))
}
