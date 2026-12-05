//! `load_manifest(path)` and `_load_yaml_flat(path)`: the manifest as the common YAML reader reads it, or, where the original's `import yaml` raises
//! `ImportError`, as the flat mini parser reads it. The import is asked of the host at the very point the original makes it.

use crate::business::text_comment_index;
use crate::host::Host;
use crate::textfile::TextStream;
use crate::thrown::{encode_thrown, Ctor, Done, Thrown};
use agent_runtime_support::text::CodePointString as PyStr;
use crate::tagged::Argument;
use agent_runtime_support::json::wire::Record;
use recipe_runtime::operation_record::{object, string};
use crate::protocol_record::text;
use agent_runtime_support::serde_json::{json, Map, Value};
use agent_runtime_support::yaml::{self, YamlError};
use recipe_runtime::escalation::Raised;
use recipe_runtime::memory::open_text_file;
use recipe_runtime::model_files::os_failure;
use crate::tagged::fspath;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;

/// What a call runs on, as the manifest code sees it.
pub struct World<'a> {
    pub host: &'a mut dyn Host,
    /// `sys.argv`, the program name first.
    pub argv: &'a [PyStr],
    /// The terminal width argparse formats for.
    pub columns: Option<&'a str>,
}

impl World<'_> {
    fn event(&mut self, name: &str, path: &PyStr, extra: Vec<(&str, Record)>) {
        if self.host.tracing() {
            let mut fields = vec![("path", Record::String(text(path)))];
            fields.extend(extra);
            self.host.trace(name, fields);
        }
    }
}

/// `os.path.isfile(path)`: a regular file after following links; any error (an unencodable path, a NUL, a missing file) is `False`.
pub fn is_file(world: &mut World<'_>, path: &PyStr) -> bool {
    let found = path
        .to_surrogateescape_bytes()
        .ok()
        .filter(|bytes| !bytes.contains(&0))
        .and_then(|bytes| {
            use std::os::unix::ffi::OsStrExt;
            std::fs::metadata(std::ffi::OsStr::from_bytes(&bytes)).ok()
        })
        .is_some_and(|metadata| metadata.is_file());
    world.event("isfile", path, vec![("result", Record::Bool(found))]);
    found
}

fn failure_thrown(failure: agent_runtime_support::text::Failure) -> Box<Thrown> {
    Thrown::plain(crate::protocol_record::raised_from_failure(failure))
}

/// `open(path, encoding="utf-8")` and the whole content of the file, told as the collector sees it (`file_open`, `file_open_error`).
fn open_file(world: &mut World<'_>, name: &PyStr) -> Done<(PyStr, Vec<u8>)> {
    let keywords = object([("encoding", string("utf-8"))]);
    world.event(
        "file_open",
        name,
        vec![
            ("args", Record::Array(Vec::new())),
            ("kwargs", keywords),
        ],
    );
    let opened = match name.to_surrogateescape_bytes() {
        Err(failure) => Err(encode_thrown(name, &failure)),
        Ok(bytes) => open_text_file(std::path::Path::new(std::ffi::OsStr::from_bytes(&bytes)))
            .map_err(|error| Thrown::plain(Raised::from(error))),
    };
    match opened {
        Ok(mut file) => {
            let mut bytes = Vec::new();
            match file.read_to_end(&mut bytes) {
                Ok(_) => Ok((name.clone(), bytes)),
                Err(error) => Err(Thrown::plain(Raised::from(os_failure(&error, None)))),
            }
        }
        Err(thrown) => {
            world.event(
                "file_open_error",
                &name,
                vec![
                    ("type", string(&thrown.raised.class)),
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
        raised: crate::protocol_record::raised("YAMLError", "yaml", PyStr::new(&error.to_string())),
        ctors: vec![None],
        bases: None,
    })
}

/// `with open(path, encoding="utf-8") as f: return yaml.safe_load(f) or {}`.
fn yaml_branch(world: &mut World<'_>, path: &PyStr) -> Done<Value> {
    let (name, bytes) = open_file(world, path)?;
    // the file is read once, whole
    world.event(
        "file_read",
        &name,
        vec![
            ("args", Record::Array(Vec::new())),
            ("kwargs", Record::Object(Vec::new())),
        ],
    );
    let result = yaml::from_slice(&bytes);
    world.event("file_close", &name, Vec::new());
    let value = result.map_err(yaml_thrown)?;
    Ok(if crate::shell_json::Field::Native(&value).truthy() {
        value
    } else {
        json!({})
    })
}

/// `load_manifest(path)`: PyYAML when `import yaml` succeeds, the flat parser when it raises `ImportError` (an exception raised there has the
/// import error as its context), `{}` for a missing file; every other exception is the original's.
pub fn load_manifest(world: &mut World<'_>, path: &Argument) -> Done<Argument> {
    load_manifest_with(world, || fspath(path).map_err(failure_thrown)).map(Argument::from)
}

pub(crate) fn load_manifest_value(world: &mut World<'_>, path: &PyStr) -> Done<Value> {
    load_manifest_with(world, || Ok(path))
}

fn load_manifest_with<'a>(
    world: &mut World<'_>,
    path: impl FnOnce() -> Done<&'a PyStr>,
) -> Done<Value> {
    match world.host.import_yaml() {
        Ok(()) => match path().and_then(|path| yaml_branch(world, path)) {
            Err(thrown) if thrown.is_a("FileNotFoundError") => Ok(json!({})),
            other => other,
        },
        Err(imported) if imported.is_a("ImportError") => {
            path().and_then(|path| load_flat_value(world, path)).map_err(|thrown| thrown.with_context(&imported))
        }
        Err(imported) if imported.is_a("FileNotFoundError") => Ok(json!({})),
        Err(imported) => Err(imported),
    }
}

/// `_load_yaml_flat(path)`: the first colon of each top-level line splits key and value; indented, `-` and comment lines are skipped.
pub fn load_yaml_flat(world: &mut World<'_>, path: &Argument) -> Done<Argument> {
    load_flat_value(world, fspath(path).map_err(failure_thrown)?).map(Argument::from)
}

fn load_flat_value(world: &mut World<'_>, path: &PyStr) -> Done<Value> {
    let (name, bytes) = match open_file(world, path) {
        Ok(opened) => opened,
        Err(thrown) if thrown.is_a("FileNotFoundError") => return Ok(json!({})),
        Err(thrown) => return Err(thrown),
    };
    let outcome = flat_lines(world, &name, bytes);
    world.event("file_close", &name, Vec::new());
    outcome
}

fn flat_lines(world: &mut World<'_>, name: &PyStr, bytes: Vec<u8>) -> Done<Value> {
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
    let s = PyStr::new(line.trim_end_matches('\n'));
    if s.strip().is_empty() {
        return;
    }
    let points = s.code_points();
    let leading = points
        .iter()
        .position(|&c| !agent_runtime_support::text::is_space_point(c))
        .unwrap_or(points.len());
    // `s.lstrip().startswith("#")`
    if points.get(leading) == Some(&u32::from('#')) {
        return;
    }
    // `s[0] in (" ", "\t", "-")`
    if matches!(points[0], 0x20 | 0x09 | 0x2D) {
        return;
    }
    let Some(colon) = points.iter().position(|&c| c == u32::from(':')) else {
        return;
    };
    let key = PyStr::from_code_points(points[..colon].to_vec())
        .strip()
        .to_utf8()
        .expect("the flat parser reads UTF-8 lines");
    let rest = &points[colon + 1..];
    let end = text_comment_index(rest).unwrap_or(rest.len());
    let value = PyStr::from_code_points(rest[..end].to_vec()).strip();
    if value.equals("[]") {
        out.insert(key, json!([]));
        return;
    }
    if value.is_empty() {
        out.insert(key, json!(""));
        return;
    }
    let chars = value.code_points();
    let (first, last) = (chars[0], chars[chars.len() - 1]);
    let value = if first == last && (first == u32::from('\'') || first == u32::from('"')) {
        // `val[1:-1]`: empty for a single quote character
        PyStr::from_code_points(chars[1..chars.len().saturating_sub(1).max(1)].to_vec())
    } else {
        value
    };
    out.insert(
        key,
        Value::String(value.to_utf8().expect("the flat parser reads UTF-8 lines")),
    );
}
