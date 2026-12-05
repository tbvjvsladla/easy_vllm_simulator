//! `load_manifest(path)` and `_load_yaml_flat(path)`: the manifest as the common YAML reader reads it, or, where the original's `import yaml` raises
//! `ImportError`, as the flat mini parser reads it. The import is asked of the host at the very point the original makes it.

use crate::wire_text;
use recipe_runtime::error::ErrorKind;
use recipe_runtime::operation_record::{object, string};

use crate::business::text_comment_index;
use crate::host::Host;
use crate::tagged::fspath;
use crate::tagged::Argument;
use crate::textfile::TextStream;
use crate::thrown::{encode_thrown, Ctor, Done, Thrown};
use agent_runtime_support::json::wire::{Record, Text};
use agent_runtime_support::serde_json::{json, Map, Value};
use agent_runtime_support::yaml::{self, YamlError};
use recipe_runtime::escalation::Raised;
use recipe_runtime::memory::open_text_file;
use recipe_runtime::model_files::os_failure;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

/// What a call runs on, as the manifest code sees it.
pub struct World<'a> {
    pub host: &'a mut dyn Host,
    /// `sys.argv`, the program name first.
    pub argv: crate::gate_cli::Argv<'a>,
    /// The terminal width argparse formats for.
    pub columns: Option<&'a str>,
}

impl World<'_> {
    fn event(&mut self, name: &str, path: &Path, extra: Vec<(&str, Record)>) {
        if self.host.tracing() {
            let mut fields = vec![(
                "path",
                Record::String(Text::from_os_bytes(path.as_os_str().as_bytes()).into_owned()),
            )];
            fields.extend(extra);
            self.host.trace(name, fields);
        }
    }
}

/// `os.path.isfile(path)`: a regular file after following links; any error (an unencodable path, a NUL, a missing file) is `False`.
pub fn is_file(world: &mut World<'_>, path: &Path) -> bool {
    let found = path.is_file();
    world.event("isfile", path, vec![("result", Record::Bool(found))]);
    found
}

fn failure_thrown(failure: recipe_runtime::error::Error) -> Box<Thrown> {
    Thrown::plain(Raised::from(failure))
}

/// `open(path, encoding="utf-8")` and the whole content of the file, told as the collector sees it (`file_open`, `file_open_error`).
fn open_file(world: &mut World<'_>, name: &Path) -> Done<Vec<u8>> {
    let keywords = object([("encoding", string("utf-8"))]);
    world.event(
        "file_open",
        name,
        vec![("args", Record::Array(Vec::new())), ("kwargs", keywords)],
    );
    let opened = open_text_file(name).map_err(failure_thrown);
    match opened {
        Ok(mut file) => {
            let mut bytes = Vec::new();
            match file.read_to_end(&mut bytes) {
                Ok(_) => Ok(bytes),
                Err(error) => Err(Thrown::plain(Raised::from(os_failure(&error, None)))),
            }
        }
        Err(thrown) => {
            world.event(
                "file_open_error",
                name,
                vec![
                    ("type", string(thrown.raised.class())),
                    ("message", Record::String(thrown.raised.message.clone())),
                ],
            );
            Err(thrown)
        }
    }
}

/// A YAML failure carries the reader's message with its line and column; there is no constructor state to report.
fn yaml_thrown(error: YamlError) -> Box<Thrown> {
    Box::new(Thrown {
        raised: Raised::new("YAMLError", "yaml", wire_text(&error.to_string())),
        ctors: vec![None],
        bases: None,
    })
}

/// `with open(path, encoding="utf-8") as f: return yaml.safe_load(f) or {}`.
fn yaml_branch(world: &mut World<'_>, path: &Path) -> Done<Value> {
    let bytes = open_file(world, path)?;
    // the file is read once, whole
    world.event(
        "file_read",
        path,
        vec![
            ("args", Record::Array(Vec::new())),
            ("kwargs", Record::Object(Vec::new())),
        ],
    );
    let result = yaml::from_slice(&bytes);
    world.event("file_close", path, Vec::new());
    let value = result.map_err(yaml_thrown)?;
    Ok(if crate::shell_json::Field::Native(&value).truthy() {
        value
    } else {
        json!({})
    })
}

pub(crate) fn argument_path(value: &Argument) -> Done<PathBuf> {
    let text = fspath(value).map_err(failure_thrown)?;
    let bytes = text
        .to_os_bytes()
        .map_err(|error| encode_thrown(text, &error))?;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(
        bytes.into_owned(),
    )))
}

/// `load_manifest(path)`: PyYAML when `import yaml` succeeds, the flat parser when it raises `ImportError` (an exception raised there has the
/// import error as its context), `{}` for a missing file; every other exception is the original's.
pub fn load_manifest(world: &mut World<'_>, path: &Argument) -> Done<Argument> {
    load_manifest_with(world, || argument_path(path)).map(Argument::from)
}

pub(crate) fn load_manifest_value(world: &mut World<'_>, path: &Path) -> Done<Value> {
    load_manifest_with(world, || Ok(path.to_path_buf()))
}

fn load_manifest_with(world: &mut World<'_>, path: impl FnOnce() -> Done<PathBuf>) -> Done<Value> {
    match world.host.import_yaml() {
        Ok(()) => match path().and_then(|path| yaml_branch(world, &path)) {
            Err(thrown) if thrown.is_a(ErrorKind::FileNotFound) => Ok(json!({})),
            other => other,
        },
        Err(imported) if imported.is_a(ErrorKind::Import) => path()
            .and_then(|path| load_flat_value(world, &path))
            .map_err(|thrown| thrown.with_context(&imported)),
        Err(imported) if imported.is_a(ErrorKind::FileNotFound) => Ok(json!({})),
        Err(imported) => Err(imported),
    }
}

/// `_load_yaml_flat(path)`: the first colon of each top-level line splits key and value; indented, `-` and comment lines are skipped.
pub fn load_yaml_flat(world: &mut World<'_>, path: &Argument) -> Done<Argument> {
    load_flat_value(world, &argument_path(path)?).map(Argument::from)
}

fn load_flat_value(world: &mut World<'_>, path: &Path) -> Done<Value> {
    let bytes = match open_file(world, path) {
        Ok(opened) => opened,
        Err(thrown) if thrown.is_a(ErrorKind::FileNotFound) => return Ok(json!({})),
        Err(thrown) => return Err(thrown),
    };
    let outcome = flat_lines(world, path, bytes);
    world.event("file_close", path, Vec::new());
    outcome
}

fn flat_lines(world: &mut World<'_>, name: &Path, bytes: Vec<u8>) -> Done<Value> {
    let mut out = Map::new();
    let mut stream = TextStream::new(bytes);
    loop {
        let line = match stream.next_line() {
            Ok(Some(line)) => line,
            Ok(None) => {
                world.event("file_iter_end", name, Vec::new());
                return Ok(Value::Object(out));
            }
            Err(failure) => {
                let message = failure.message();
                world.event(
                    "file_iter_error",
                    name,
                    vec![
                        ("type", string("UnicodeDecodeError")),
                        ("message", string(&message)),
                    ],
                );
                return Err(Box::new(Thrown {
                    raised: Raised::plain("UnicodeDecodeError", &message),
                    ctors: vec![Some(Ctor::Decode {
                        encoding: "utf-8".to_string(),
                        object: failure.object,
                        start: failure.start,
                        end: failure.end,
                        reason: failure.reason.to_string(),
                    })],
                    bases: None,
                }));
            }
        };
        world.event("file_iter_line", name, vec![("text", string(&line))]);
        flat_line(&mut out, &line);
    }
}

/// One iteration of the flat parser's loop body.
fn flat_line(out: &mut Map<String, Value>, line: &str) {
    let line = line.trim_end_matches('\n');
    let leading = line.trim_start();
    if leading.is_empty() || leading.starts_with('#') || line.starts_with([' ', '\t', '-']) {
        return;
    }
    let Some((key, rest)) = line.split_once(':') else {
        return;
    };
    let key = key.trim().to_owned();
    let end = text_comment_index(rest.char_indices().map(|(at, ch)| (at, u32::from(ch))))
        .unwrap_or(rest.len());
    let value = rest[..end].trim();
    if value == "[]" {
        out.insert(key, json!([]));
        return;
    }
    let value = value
        .chars()
        .next()
        .filter(|quote| matches!(quote, '\'' | '"') && value.ends_with(*quote))
        .map_or(value, |_| &value[1..value.len().saturating_sub(1).max(1)]);
    out.insert(key, Value::String(value.to_owned()));
}
