//! The three file-reading functions of `check_spec_layout.py`: `read_method_from_config`, `load_index_keys` and `read_num_nextn`, with the file
//! steps told as the original collector sees them (`isfile`, `file_open`, `file_read`, `file_iter_line`, `file_close`, ...).
//!
//! Two reading styles are kept apart because their reading and decoding differ: the config is read by LINE ITERATION (`for line in f`: the open file
//! is read 8192 bytes at a time, only as the next line is needed, and decoded as it comes, so where a decoding error surfaces, and which bytes it
//! names, is the chunk boundary's, the first match returns without waiting for the end of the file and a later bad byte is never read), the JSON
//! files by `json.load(f)` (`f.read()`: the whole rest of the file is read and decoded at once, the error names the whole file; the read is a step
//! AFTER the open).
//!
//! Where an exception can escape the command uncaught, the failing function stamps the frames the interpreter's traceback would show (see
//! [`crate::layout_traceback`]); stamping changes nothing else and an exception that is caught never leaves a stamp.

use crate::tagged::Argument;
use crate::wire_text;
use recipe_runtime::operation_record::{object, string};

use crate::host::Sink;
use crate::layout_rules::{
    config_line_value, search_quoted_method, text_of, unquote_value, Method, Nextn,
};
use crate::layout_sites::SiteId;
use crate::shell_json::{code_points, LoadError, ShellJson};
use crate::tagged::fspath;
use crate::textfile::{StreamFailure, TextStream};
use crate::thrown::{encode_thrown, Ctor, Done, Thrown};
use crate::WireText;
use agent_runtime_support::encoding::decode_file_utf8;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::Value;
use recipe_runtime::error::{Error as OperationError, ErrorKind};
use recipe_runtime::escalation::Raised;
use recipe_runtime::model_files::{is_dir, is_file, join, os_failure};
use std::io::Read;

/// What a call runs on: the console and trace sink, `sys.argv` (the program name first) and the terminal width argparse formats for.
pub struct LayoutWorld<'a> {
    pub host: &'a mut dyn Sink,
    pub argv: crate::gate_cli::Argv<'a>,
    pub columns: Option<&'a str>,
    /// The frames an uncaught exception would show, innermost first: stamped where it is raised and by each caller that lets it through.
    pub frames: Vec<SiteId>,
}

impl<'a> LayoutWorld<'a> {
    pub fn new(
        host: &'a mut dyn Sink,
        argv: crate::gate_cli::Argv<'a>,
        columns: Option<&'a str>,
    ) -> LayoutWorld<'a> {
        LayoutWorld {
            host,
            argv,
            columns,
            frames: Vec::new(),
        }
    }

    /// The file name the script's own frames show: the caller's `argv[0]` when it names the script, else the canonical logical name.
    pub fn script_file(&self) -> WireText {
        match self.argv.program_text() {
            Some(program) if crate::main_cmd::basename(&program) == crate::layout_main::PROGRAM => {
                program
            }
            _ => wire_text(crate::layout_main::PROGRAM),
        }
    }

    /// Lets a callee's outcome through; when it is an exception that stamped frames, the call site is the next frame outwards.
    pub fn through<T>(&mut self, call_site: SiteId, outcome: Done<T>) -> Done<T> {
        if outcome.is_err() && !self.frames.is_empty() {
            self.frames.push(call_site);
        }
        outcome
    }

    fn stamp(&mut self, frames: &[SiteId]) {
        self.frames = frames.to_vec();
    }
}

enum Observation<'a> {
    IsFile(bool),
    IsDir(bool),
    Open,
    OpenError(&'a str, &'a WireText),
    Read,
    ReadError(&'a str, &'a WireText),
    ReadReturn(&'a WireText),
    IterLine(&'a WireText),
    IterEnd,
    IterError(&'a str, &'a WireText),
    Close,
}

impl Observation<'_> {
    fn wire_fields(self) -> (&'static str, Vec<(&'static str, Record)>) {
        let call = |keywords| vec![("args", Record::Array(Vec::new())), ("kwargs", keywords)];
        let failure = |class: &str, message: &WireText| {
            vec![
                ("type", string(class)),
                ("message", Record::String(message.clone())),
            ]
        };
        let text_field = |value: &WireText| vec![("text", Record::String(value.clone()))];
        match self {
            Self::IsFile(found) => ("isfile", vec![("result", Record::Bool(found))]),
            Self::IsDir(found) => ("isdir", vec![("result", Record::Bool(found))]),
            Self::Open => {
                let keywords = object([("encoding", string("utf-8"))]);
                ("file_open", call(keywords))
            }
            Self::OpenError(class, message) => ("file_open_error", failure(class, message)),
            Self::Read => ("file_read", call(Record::Object(Vec::new()))),
            Self::ReadError(class, message) => ("file_read_error", failure(class, message)),
            Self::ReadReturn(value) => ("file_read_return", text_field(value)),
            Self::IterLine(value) => ("file_iter_line", text_field(value)),
            Self::IterEnd => ("file_iter_end", Vec::new()),
            Self::IterError(class, message) => ("file_iter_error", failure(class, message)),
            Self::Close => ("file_close", Vec::new()),
        }
    }
}

impl LayoutWorld<'_> {
    fn observe(&mut self, path: &WireText, observation: Observation<'_>) {
        if self.host.tracing() {
            let (name, extra) = observation.wire_fields();
            let mut fields = vec![("path", Record::String(path.clone()))];
            fields.extend(extra);
            self.host.trace(name, fields);
        }
    }
}
const INDEX_FILES: [&str; 2] = [
    "model.safetensors.index.json",
    "pytorch_model.bin.index.json",
];
const NO_INDEX: &str = "index.json 부재(단일 샤드 체크포인트일 수 있음 — 검사 생략)";

/// `os.path.isfile(path)`, told to the trace.
pub fn isfile(world: &mut LayoutWorld<'_>, path: &WireText) -> bool {
    let found = is_file(&path.clone());
    world.observe(path, Observation::IsFile(found));
    found
}

/// `os.path.isdir(path)`, told to the trace.
pub fn isdir(world: &mut LayoutWorld<'_>, path: &WireText) -> bool {
    let found = is_dir(&path.clone());
    world.observe(path, Observation::IsDir(found));
    found
}

fn failure_thrown(failure: OperationError) -> Box<Thrown> {
    Thrown::plain(Raised::from(failure))
}

/// A file that was opened: its path as `open()` took it and the open file, which is read only when a step asks for bytes.
struct Opened {
    name: WireText,
    file: std::fs::File,
}

/// Why an `open()` failed, with `repr(error)` for an operating-system error (what `{e!r}` prints).
struct OpenFailure {
    thrown: Box<Thrown>,
    os_repr: Option<String>,
}

/// `repr(OSError)` of an operating-system failure: the class, the errno and the message of the system (no file name: it is not an argument).
fn os_repr(class: &str, error: &std::io::Error) -> Option<String> {
    let detail = error.to_string();
    let strerror = detail.split(" (os error").next().unwrap_or(&detail);
    error
        .raw_os_error()
        .map(|errno| format!("{class}({errno}, {})", wire_text(strerror).repr()))
}

fn os_open_failure(error: &std::io::Error, path: &WireText) -> OpenFailure {
    let failure = os_failure(error, Some(&path.clone()));
    OpenFailure {
        os_repr: os_repr(failure.class(), error),
        thrown: failure_thrown(failure),
    }
}

/// `open(path, encoding="utf-8")`: the file is opened and nothing is read. The steps are told as the collector sees them (`file_open`, and
/// `file_open_error` when it fails).
fn open_for_text(world: &mut LayoutWorld<'_>, name: &WireText) -> Result<Opened, OpenFailure> {
    world.observe(name, Observation::Open);
    let opened = open_file(name);
    if let Err(failure) = &opened {
        let raised = &failure.thrown.raised;
        world.observe(
            name,
            Observation::OpenError(raised.class(), &raised.message.clone()),
        );
    }
    opened.map(|file| Opened {
        name: name.clone(),
        file,
    })
}

fn open_file(name: &WireText) -> Result<std::fs::File, OpenFailure> {
    use std::os::unix::ffi::OsStrExt;
    let encoded = name.to_os_bytes().map_err(|failure| OpenFailure {
        thrown: encode_thrown(name, &failure),
        os_repr: None,
    })?;
    if encoded.contains(&0) {
        return Err(OpenFailure {
            thrown: Thrown::builtin("ValueError", "embedded null byte"),
            os_repr: None,
        });
    }
    let file = std::fs::File::open(std::ffi::OsStr::from_bytes(&encoded))
        .map_err(|error| os_open_failure(&error, name))?;
    // the system call opens a directory; the file object's own check of the descriptor is what refuses it, still at `open()`
    if file.metadata().is_ok_and(|metadata| metadata.is_dir()) {
        return Err(os_open_failure(
            &std::io::Error::from_raw_os_error(21),
            name,
        ));
    }
    Ok(file)
}

/// The decoding error of a chunk or of a whole file: `UnicodeDecodeError` with the five constructor fields of the failure itself.
fn decode_thrown(
    message: &str,
    object: Vec<u8>,
    start: usize,
    end: usize,
    reason: &str,
) -> Box<Thrown> {
    Box::new(Thrown {
        raised: Raised::plain("UnicodeDecodeError", message),
        ctors: vec![Some(Ctor::Decode {
            encoding: "utf-8".to_string(),
            object,
            start,
            end,
            reason: reason.to_string(),
        })],
        bases: None,
    })
}

/// A failure of the common JSON reader as the Python exception it stands for: `JSONDecodeError` with its constructor fields, or the
/// `ValueError` / `RecursionError` the decoder lets through.
fn json_thrown(error: LoadError, document: &WireText) -> Box<Thrown> {
    match error {
        LoadError::Decode { message, position, .. } => Box::new(Thrown {
            raised: Raised::new("JSONDecodeError", "json.decoder", wire_text(&error.to_string())),
            ctors: vec![Some(Ctor::Json {
                msg: message.to_string(),
                doc: document.clone(),
                pos: position,
            })],
            bases: None,
        }),
        LoadError::IntegerTooLong { .. } => Thrown::builtin("ValueError", &error.to_string()),
        LoadError::TooDeep { container } => Thrown::builtin(
            "RecursionError",
            &format!(
                "maximum recursion depth exceeded while decoding a JSON {container} from a unicode string"
            ),
        ),
        LoadError::Encoding(message) => Thrown::builtin("UnicodeDecodeError", &message),
    }
}

fn is_json_decode_error(thrown: &Thrown) -> bool {
    thrown.raised.kind() == Some(ErrorKind::JsonDecode) && thrown.raised.module == "json.decoder"
}

/// `repr(JSONDecodeError)`: the class and the repr of the message (the exception's arguments are its formatted message).
fn json_error_repr(thrown: &Thrown) -> String {
    format!("JSONDecodeError({})", thrown.raised.message.repr())
}

/// Where in `json.load(f).get(key)` a step failed: the read (an operating-system error or a decoding error), the parse, or the `.get`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    ReadSystem,
    ReadDecode,
    Parse,
    Get,
    Keys,
}

/// A failure of `json.load(f).get(key)` with `repr(error)` for an operating-system error.
struct JsonFailure {
    thrown: Box<Thrown>,
    os_repr: Option<String>,
    step: Step,
}

/// `json.load(f)`: the `file_read` step, then `f.read()` reads the rest of the file and decodes it at once (the error names the whole file),
/// then `json.loads` of the text.
fn json_load(world: &mut LayoutWorld<'_>, file: &mut Opened) -> Result<ShellJson, JsonFailure> {
    world.observe(&file.name, Observation::Read);
    let mut bytes = Vec::new();
    if let Err(error) = file.file.read_to_end(&mut bytes) {
        let failure = os_failure(&error, None);
        world.observe(
            &file.name,
            Observation::ReadError(failure.class(), &failure.wire_message()),
        );
        return Err(JsonFailure {
            os_repr: os_repr(failure.class(), &error),
            thrown: failure_thrown(failure),
            step: Step::ReadSystem,
        });
    }
    // The whole file is validated and decoded ONCE (`open(..., encoding="utf-8").read()`: strict UTF-8, universal newlines). Only a rejected file is
    // inspected again, to derive the exact `UnicodeDecodeError` constructor fields and the `file_read_error` event of the original.
    let text = match decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            let message = error.to_string();
            let reason = error.reason.to_string();
            let start = error.range.start;
            let end = error.range.end;
            world.observe(
                &file.name,
                Observation::ReadError("UnicodeDecodeError", &wire_text(&message)),
            );
            return Err(JsonFailure {
                thrown: decode_thrown(&message, bytes, start, end, &reason),
                os_repr: None,
                step: Step::ReadDecode,
            });
        }
    };
    let observed = wire_text(&text);
    world.observe(&file.name, Observation::ReadReturn(&observed));
    ShellJson::text(&text).map_err(|error| JsonFailure {
        thrown: json_thrown(error, &observed),
        os_repr: None,
        step: Step::Parse,
    })
}

/// `json.load(f).get(key)` of the opened file, then the `with` statement closes it.
fn json_member(
    world: &mut LayoutWorld<'_>,
    file: &mut Opened,
    key: &str,
) -> Result<ShellJson, JsonFailure> {
    let outcome = json_load(world, file).and_then(|document| {
        take_json_member(document, key).map_err(|failure| JsonFailure {
            thrown: failure_thrown(failure),
            os_repr: None,
            step: Step::Get,
        })
    });
    world.observe(&file.name, Observation::Close);
    outcome
}

fn take_json_member(mut document: ShellJson, key: &str) -> Result<ShellJson, OperationError> {
    match &mut document {
        ShellJson::Native(Value::Object(fields)) => Ok(ShellJson::Native(
            fields.get_mut(key).map_or(Value::Null, std::mem::take),
        )),
        ShellJson::Wire(Record::Object(fields)) => Ok(ShellJson::Wire(
            fields
                .iter_mut()
                .find(|(name, _)| name.as_str() == Some(key))
                .map_or(Record::Null, |(_, value)| {
                    std::mem::replace(value, Record::Null)
                }),
        )),
        _ => Err(OperationError::new(
            ErrorKind::Attribute,
            format!(
                "'{}' object has no attribute 'get'",
                document.root().type_name()
            ),
        )),
    }
}

/// A false JSON config is treated as empty. Malformed JSON is searched by the source pattern.
fn method_of(raw: &[u32]) -> Result<Method, (Box<Thrown>, Fault)> {
    let text = text_of(raw);
    match ShellJson::point_text(&text) {
        Ok(value) if !value.root().truthy() => Ok(Method::Absent),
        Ok(value) => take_json_member(value, "method")
            .map(Method::from_record)
            .map_err(|failure| (failure_thrown(failure), Fault::MethodGet)),
        Err(LoadError::Decode { .. }) => {
            Ok(search_quoted_method(raw)
                .map_or(Method::Absent, |group| Method::Text(text_of(&group))))
        }
        Err(other) => Err((json_thrown(other, &text), Fault::Other)),
    }
}

/// Where `first_method` failed: a decoding error of the iteration, the `.get` of the method, or anything else (not stamped).
enum Fault {
    Iteration,
    MethodGet,
    Other,
}

/// `for line in f`: the open file is read as the decoder needs bytes and the lines are told one by one; the first line that is the speculative config
/// decides and ends the loop (the file is closed without the rest of it ever being read or decoded).
fn first_method(
    world: &mut LayoutWorld<'_>,
    file: &mut Opened,
) -> Result<Method, (Box<Thrown>, Fault)> {
    let mut stream = TextStream::from_reader(&mut file.file);
    loop {
        match stream.next_line_checked() {
            Ok(Some(line)) => {
                let line = wire_text(&line);
                world.observe(&file.name, Observation::IterLine(&line));
                if let Some(group) = config_line_value(&line.code_points().collect::<Vec<_>>()) {
                    return method_of(&unquote_value(&group));
                }
            }
            Ok(None) => {
                world.observe(&file.name, Observation::IterEnd);
                return Ok(Method::Absent);
            }
            Err(StreamFailure::Decode(failure)) => {
                let message = failure.message();
                world.observe(
                    &file.name,
                    Observation::IterError("UnicodeDecodeError", &wire_text(&message)),
                );
                return Err((
                    decode_thrown(
                        &message,
                        failure.object,
                        failure.start,
                        failure.end,
                        failure.reason,
                    ),
                    Fault::Iteration,
                ));
            }
            Err(StreamFailure::Read(error)) => {
                let failure = os_failure(&error, None);
                world.observe(
                    &file.name,
                    Observation::IterError(failure.class(), &failure.wire_message()),
                );
                return Err((failure_thrown(failure), Fault::Other));
            }
        }
    }
}

/// `read_method_from_config(config_yaml)`: the `method` of the first `speculative-config:` line, `None` when the file cannot be opened or read
/// (an `OSError`), has no such line, or its value holds no method; a malformed value is searched by the source pattern.
pub fn read_method_from_config(
    world: &mut LayoutWorld<'_>,
    config_yaml: &Argument,
) -> Done<Argument> {
    let path = fspath(config_yaml).map_err(failure_thrown)?;
    read_method(world, path).map(Method::into_value)
}

pub(crate) fn read_method(world: &mut LayoutWorld<'_>, path: &WireText) -> Done<Method> {
    let mut file = match open_for_text(world, path) {
        Ok(file) => file,
        Err(failure) if failure.thrown.is_a(ErrorKind::Io) => return Ok(Method::Absent),
        Err(failure) => return Err(failure.thrown),
    };
    let outcome = first_method(world, &mut file);
    world.observe(&file.name, Observation::Close);
    match outcome {
        Ok(method) => Ok(method),
        Err((thrown, _)) if thrown.is_a(ErrorKind::Io) => Ok(Method::Absent),
        Err((thrown, fault)) => {
            match fault {
                Fault::Iteration => {
                    world.stamp(&[SiteId::CodecsDecode, SiteId::ConfigIteration]);
                }
                Fault::MethodGet => world.stamp(&[SiteId::MethodGet]),
                Fault::Other => {}
            }
            Err(thrown)
        }
    }
}

enum Index {
    Keys(Vec<WireText>),
    Caught(String),
    Raised(Box<Thrown>, Option<Step>),
}

fn read_index(world: &mut LayoutWorld<'_>, path: &WireText) -> Index {
    let mut file = match open_for_text(world, path) {
        Ok(file) => file,
        Err(failure) => {
            return match failure.os_repr {
                Some(repr) if failure.thrown.is_a(ErrorKind::Io) => Index::Caught(repr),
                _ => Index::Raised(failure.thrown, None),
            }
        }
    };
    match json_member(world, &mut file, "weight_map") {
        Ok(map) => match weight_keys(map) {
            Ok(keys) => Index::Keys(keys),
            Err(error) => Index::Raised(error, Some(Step::Keys)),
        },
        Err(failure) => match failure.os_repr {
            Some(repr) if failure.thrown.is_a(ErrorKind::Io) => Index::Caught(repr),
            _ if is_json_decode_error(&failure.thrown) => {
                Index::Caught(json_error_repr(&failure.thrown))
            }
            _ => Index::Raised(failure.thrown, Some(failure.step)),
        },
    }
}

fn weight_keys(weight_map: ShellJson) -> Done<Vec<WireText>> {
    // The original uses `value or {}` before calling `.keys()`.
    if !weight_map.root().truthy() {
        return Ok(Vec::new());
    }
    match weight_map {
        ShellJson::Native(Value::Object(fields)) => {
            Ok(fields.into_iter().map(|(key, _)| wire_text(&key)).collect())
        }
        ShellJson::Wire(Record::Object(fields)) => Ok(fields
            .into_iter()
            .map(|(key, _)| code_points(&key))
            .collect()),
        other => Err(Thrown::builtin(
            "AttributeError",
            &format!(
                "'{}' object has no attribute 'keys'",
                other.root().type_name()
            ),
        )),
    }
}

/// `load_index_keys(model_dir)`: `(keys, file name)` of the first index file that exists, or `(None, reason)` when none does or the first that does
/// cannot be read as JSON (the second is then NOT tried).
pub fn load_index_keys(world: &mut LayoutWorld<'_>, model_dir: &Argument) -> Done<Argument> {
    let directory = fspath(model_dir).map_err(failure_thrown)?;
    let (keys, source) = match read_index_keys(world, directory)? {
        IndexKeys::Loaded { keys, filename } => (
            Argument::List(keys.into_iter().map(Argument::Str).collect()),
            Argument::str(filename),
        ),
        IndexKeys::Unavailable(reason) => (Argument::None, Argument::Str(reason)),
    };
    Ok(Argument::Tuple(vec![keys, source]))
}

pub(crate) enum IndexKeys {
    Loaded {
        keys: Vec<WireText>,
        filename: &'static str,
    },
    Unavailable(WireText),
}

pub(crate) fn read_index_keys(
    world: &mut LayoutWorld<'_>,
    directory: &WireText,
) -> Done<IndexKeys> {
    for name in INDEX_FILES {
        let path = WireText::from(join(&directory.clone(), &name.into()));
        if !isfile(world, &path) {
            continue;
        }
        let keys = match read_index(world, &path) {
            Index::Keys(keys) => keys,
            Index::Caught(repr) => {
                return Ok(IndexKeys::Unavailable(wire_text(&format!(
                    "{name} 파싱 실패: {repr}"
                ))))
            }
            Index::Raised(thrown, step) => {
                match step {
                    Some(Step::ReadDecode) => world.stamp(&[
                        SiteId::CodecsDecode,
                        SiteId::JsonLoadRead,
                        SiteId::IndexJsonLoad,
                    ]),
                    Some(Step::Get) => world.stamp(&[SiteId::IndexGet]),
                    Some(Step::Keys) => world.stamp(&[SiteId::IndexKeys]),
                    _ => {}
                }
                return Err(thrown);
            }
        };
        return Ok(IndexKeys::Loaded {
            keys,
            filename: name,
        });
    }
    Ok(IndexKeys::Unavailable(wire_text(NO_INDEX)))
}

/// `read_num_nextn(model_dir)`: the `num_nextn_predict_layers` of `config.json` as the document holds it (no coercion), `None` when the file
/// cannot be opened or is not JSON.
pub fn read_num_nextn(world: &mut LayoutWorld<'_>, model_dir: &Argument) -> Done<Argument> {
    let directory = fspath(model_dir).map_err(failure_thrown)?;
    read_nextn(world, directory).map(Nextn::into_value)
}

pub(crate) fn read_nextn(
    world: &mut LayoutWorld<'_>,
    directory: &WireText,
) -> Done<Nextn<'static>> {
    let path = WireText::from(join(&directory.clone(), &"config.json".into()));
    let mut file = match open_for_text(world, &path) {
        Ok(file) => file,
        Err(failure) if failure.thrown.is_a(ErrorKind::Io) => return Ok(Nextn::Absent),
        Err(failure) => return Err(failure.thrown),
    };
    match json_member(world, &mut file, "num_nextn_predict_layers") {
        Ok(value) => Ok(Nextn::from_record(value)),
        Err(failure)
            if failure.thrown.is_a(ErrorKind::Io) || is_json_decode_error(&failure.thrown) =>
        {
            Ok(Nextn::Absent)
        }
        Err(failure) => {
            match failure.step {
                Step::ReadDecode => world.stamp(&[
                    SiteId::CodecsDecode,
                    SiteId::JsonLoadRead,
                    SiteId::NextnJsonLoad,
                ]),
                Step::Get => world.stamp(&[SiteId::NextnGet]),
                _ => {}
            }
            Err(failure.thrown)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A host that counts how often it is asked whether it traces and keeps what it is told.
    struct Counting {
        traces: bool,
        asked: Cell<usize>,
        told: Vec<(String, Vec<String>)>,
    }

    impl Sink for Counting {
        fn out(&mut self, _: &WireText) -> Done<()> {
            Ok(())
        }
        fn err(&mut self, _: &WireText) -> Done<()> {
            Ok(())
        }
        fn parser_help(&mut self, _: &WireText) {}
        fn parser_error(&mut self, _: &WireText, _: &WireText) {}
        fn tracing(&self) -> bool {
            self.asked.set(self.asked.get() + 1);
            self.traces
        }
        fn trace(&mut self, name: &str, fields: Vec<(&str, Record)>) {
            self.told.push((
                name.to_string(),
                fields.iter().map(|(key, _)| key.to_string()).collect(),
            ));
        }
    }

    fn run(traces: bool) -> (usize, Vec<(String, Vec<String>)>) {
        let mut host = Counting {
            traces,
            asked: Cell::new(0),
            told: Vec::new(),
        };
        {
            let argv = [wire_text("check_spec_layout.sh")];
            let mut world = LayoutWorld::new(&mut host, crate::gate_cli::Argv::Record(&argv), None);
            let path = wire_text("p");
            world.observe(&path, Observation::ReadReturn(&wire_text("t")));
            world.observe(&path, Observation::IsFile(true));
        }
        (host.asked.get(), host.told)
    }

    #[test]
    fn observations_are_projected_only_when_the_host_traces() {
        let (asked, told) = run(false);
        assert_eq!(asked, 2);
        assert!(told.is_empty());
        let (asked, told) = run(true);
        assert_eq!(asked, 2);
        assert_eq!(
            told,
            vec![
                (
                    "file_read_return".to_string(),
                    vec!["path".to_string(), "text".to_string()]
                ),
                (
                    "isfile".to_string(),
                    vec!["path".to_string(), "result".to_string()]
                ),
            ]
        );
    }
}
