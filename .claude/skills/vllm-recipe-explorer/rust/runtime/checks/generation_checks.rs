//! The registered checks of the generation owner (`gen_recipe_set.py`, `feedback_log.py`): the saved original results,
//! observed whole, and the behaviour the saved results do not pin down.
//!
//! * `reference_cases` runs the 128 saved function calls through the real `recipe_generation_api` binary and the 26 saved
//!   command lines through the real `gen_recipe_set` / `feedback_log` binaries, each in its own new private directory made
//!   from the saved declarative setup, and compares the complete answer (values, types, key order, tuples, exception class and
//!   message, standard streams, the arguments after the call) and the complete file tree before and after (type, bytes, mode,
//!   link target, partial writes) with the saved original's. The only rebasing is the token `@CASE@`, replaced by this run's
//!   private directory. The original modules are never run: the expected values are the saved observations of the capture.
//!   A command line's standard error is compared after the original's Python traceback frames (the interpreter's own, from
//!   exactly the two scripts and the two `json` modules) were removed and nothing else: the native program writes the complete final
//!   `Class: message` block only.
//! * `parser_cases`, `anchor_cases`, `clock_cases`, `path_cases` check the pieces the saved cases cannot reach: how the command lines
//!   end for their shell callers, the deployed-root anchoring, the production clock's text, and the directory making.

use agent_runtime_support::json::wire::{Record, Text};
fn wire_text(value: &PyStr) -> Record { Record::String(Text::from_code_points(value.code_points().to_vec())) }
use recipe_runtime::operation_record::parse as loads_text;
use recipe_runtime::operation_record::Members;
use recipe_runtime::operation_record::integer;
use recipe_runtime::operation_record::string as wire_string;
use recipe_runtime::operation_record::ObjectFields;
#[path = "record_checks.rs"]
pub mod record_checks;
use record_checks::InspectRecord;
use agent_runtime_support::text::CodePointString as PyStr;

use recipe_runtime::model_files::PrivateDirectory;
use recipe_runtime::observe::same_record;
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A program is started only while no thread of these checks has a file open for writing, and a program file is written only
/// while none is being started: the checks run in parallel threads, and a child forked while another thread still holds a
/// freshly written program open for writing could not exec that program (`ETXTBSY`).
static START: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn locked() -> std::sync::MutexGuard<'static, ()> {
    START
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `Command::spawn()` under the start lock.
fn spawn_locked(command: &mut Command) -> std::io::Result<std::process::Child> {
    let _guard = locked();
    command.spawn()
}

/// `Command::output()` under the start lock (standard input is empty, the two output streams are captured).
fn output_locked(command: &mut Command) -> std::io::Result<std::process::Output> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    spawn_locked(command)?.wait_with_output()
}

/// `std::fs::copy` under the start lock.
fn copy_locked(from: &str, to: &Path) -> std::io::Result<u64> {
    let _guard = locked();
    std::fs::copy(from, to)
}

mod support {
    use super::*;

    pub fn data(relative: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("checks")
            .join("data")
            .join("generation_reference")
            .join(relative)
    }

    pub fn load(relative: &str) -> Record {
        let bytes = std::fs::read(data(relative)).expect("saved data");
        loads_text(&PyStr::from_surrogateescape(&bytes)).expect("saved JSON")
    }

    pub fn member<'a>(value: &'a Record, key: &str) -> &'a Record {
        match value {
            Record::Object(map) => map.field(key).unwrap_or_else(|| panic!("missing {key}")),
            other => panic!("not an object: {}", other.repr()),
        }
    }

    pub fn has(value: &Record, key: &str) -> bool {
        matches!(value, Record::Object(map) if map.field(key).is_some())
    }

    pub fn items(value: &Record) -> &[Record] {
        match value {
            Record::Array(items) => items,
            other => panic!("not a list: {}", other.repr()),
        }
    }

    pub fn text_of(value: &Record) -> PyStr {
        match value {
            Record::String(text) => PyStr::from_code_points(text.code_points().collect()),
            other => panic!("not text: {}", other.repr()),
        }
    }

    pub fn native(text: &PyStr) -> PathBuf {
        PathBuf::from(OsString::from_vec(
            text.to_surrogateescape_bytes().expect("a path"),
        ))
    }

    /// `text.replace(token, with)` over code points (the text may hold lone surrogates).
    pub fn replace_token(text: &PyStr, token: &str, with: &PyStr) -> PyStr {
        let needle: Vec<u32> = token.chars().map(u32::from).collect();
        let points = text.code_points();
        let mut out: Vec<u32> = Vec::with_capacity(points.len());
        let mut at = 0;
        while at < points.len() {
            if points[at..].starts_with(&needle) {
                out.extend_from_slice(with.code_points());
                at += needle.len();
            } else {
                out.push(points[at]);
                at += 1;
            }
        }
        PyStr::from_code_points(out)
    }

    /// Every string of the value with `@CASE@` replaced by `root`.
    pub fn rebased(value: &Record, root: &PyStr) -> Record {
        match value {
            Record::String(text) => wire_text(&replace_token(&PyStr::from_code_points(text.code_points().collect()), "@CASE@", root)),
            Record::Array(items) => {
                Record::Array(items.iter().map(|item| rebased(item, root)).collect())
            }
            Record::Object(map) => {
                let mut copy = Members::new();
                for (key, item) in map.iter() {
                    let key = PyStr::from_code_points(key.code_points().collect());
                    let key = replace_token(&key, "@CASE@", root);
                    copy.push((Text::from_code_points(key.code_points().to_vec()), rebased(item, root)));
                }
                Record::Object(copy)
            }
            other => other.clone(),
        }
    }

    pub fn replace_bytes(bytes: &[u8], token: &str, with: &[u8]) -> Vec<u8> {
        let token = token.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at..].starts_with(token) {
                out.extend_from_slice(with);
                at += token.len();
            } else {
                out.push(bytes[at]);
                at += 1;
            }
        }
        out
    }

    pub fn base64_decode(body: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let (mut accumulator, mut bits) = (0u32, 0u32);
        for byte in body.bytes().filter(|byte| *byte != b'=') {
            let value = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => continue,
            };
            accumulator = (accumulator << 6) | u32::from(value);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((accumulator >> bits) as u8);
                accumulator &= (1 << bits) - 1;
            }
        }
        out
    }

    pub fn hex_decode(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).expect("hex"))
            .collect()
    }
}

/// One file-tree entry as the saved snapshots describe it.
#[derive(Debug, PartialEq, Eq, Clone)]
struct Entry {
    path: PyStr,
    mode: u32,
    kind: String,
    target: Option<PyStr>,
    bytes: Option<Vec<u8>>,
}

mod tree {
    use super::support::*;
    use super::*;

    /// The tree below `root` as `snapshot()` of the capture lists it: depth first, children by the bytes of their names.
    pub fn snapshot(root: &Path) -> Vec<Entry> {
        let mut rows = Vec::new();
        visit(root, root, &mut rows);
        rows
    }

    fn visit(root: &Path, path: &Path, rows: &mut Vec<Entry>) {
        let info = std::fs::symlink_metadata(path).expect("an entry");
        let kind = info.file_type();
        let relative = path.strip_prefix(root).expect("below the root");
        let shown = if relative.as_os_str().is_empty() {
            PyStr::new(".")
        } else {
            PyStr::from_surrogateescape(relative.as_os_str().as_bytes())
        };
        let mode = info.permissions().mode() & 0o7777;
        if kind.is_symlink() {
            let target = std::fs::read_link(path).expect("a link target");
            rows.push(Entry {
                path: shown,
                mode,
                kind: "link".to_string(),
                target: Some(PyStr::from_surrogateescape(target.as_os_str().as_bytes())),
                bytes: None,
            });
        } else if kind.is_dir() {
            rows.push(Entry {
                path: shown,
                mode,
                kind: "dir".to_string(),
                target: None,
                bytes: None,
            });
            let mut children: Vec<PathBuf> = std::fs::read_dir(path)
                .expect("a directory")
                .map(|child| child.expect("a child").path())
                .collect();
            children.sort_by(|a, b| {
                a.file_name()
                    .unwrap()
                    .as_bytes()
                    .cmp(b.file_name().unwrap().as_bytes())
            });
            for child in children {
                visit(root, &child, rows);
            }
        } else if kind.is_file() {
            rows.push(Entry {
                path: shown,
                mode,
                kind: "file".to_string(),
                target: None,
                bytes: Some(std::fs::read(path).expect("file bytes")),
            });
        } else {
            panic!("unexpected private fixture kind: {path:?}");
        }
    }

    /// The saved snapshot without the capture's scaffolding: the rows of the two original scripts the capture ran from the
    /// node (`"source"` rows) and of the original companion `scripts/run_trial.py` are dropped, because the Rust programs run
    /// without them (the companion is now staged under the Rust sources and compared as part of the staged program).
    pub fn saved(relative: &str) -> Vec<Entry> {
        items(&load(relative))
            .iter()
            .filter(|row| {
                !has(row, "source")
                    && !text_of(member(row, "path"))
                        .to_utf8()
                        .unwrap_or_default()
                        .ends_with("/vllm-recipe-explorer/scripts/run_trial.py")
            })
            .map(|row| {
                let kind = text_of(member(row, "kind")).to_utf8().expect("text");
                let bytes = match kind.as_str() {
                    "file" => Some(base64_decode(
                        &text_of(member(row, "base64")).to_utf8().expect("text"),
                    )),
                    _ => None,
                };
                let mode = match member(row, "mode") {
                    Record::Integer(number) => number.parse::<u32>().expect("a mode"),
                    other => panic!("{}", other.repr()),
                };
                Entry {
                    path: text_of(member(row, "path")),
                    mode,
                    kind,
                    target: has(row, "target").then(|| text_of(member(row, "target"))),
                    bytes,
                }
            })
            .collect()
    }
}

use support::*;

/// Where the parity check's companion (the Rust trial owner's sources) sits in a staged node, relative to the case root.
const COMPANION_DIR: &str = "node/.claude/skills/vllm-recipe-explorer/rust/runtime/src";

/// Directories the fixtures create get the mode of the capture's machinery under its umask (`0o775`), whatever the process's
/// umask is; the programs under test run under that same umask (see [`run_under_capture_umask`]).
fn make_dirs(path: &Path) {
    let mut missing: Vec<PathBuf> = Vec::new();
    let mut current = path.to_path_buf();
    while !current.exists() {
        missing.push(current.clone());
        if !current.pop() {
            break;
        }
    }
    for directory in missing.into_iter().rev() {
        std::fs::create_dir(&directory).expect("a fixture directory");
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o775))
            .expect("a mode");
    }
}

extern "C" {
    fn umask(mask: u32) -> u32;
}

/// The program runs with the umask `002` the capture ran under (set in the child only, before it starts).
fn run_under_capture_umask(command: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;
    // SAFETY: `umask` is async-signal-safe and touches only the child process's own state.
    unsafe {
        command.pre_exec(|| {
            umask(0o002);
            Ok(())
        });
    }
    command
}

/// The directory of one case: new, private, and removed (with what the case wrote into it) at the end.
struct Case {
    _directory: PrivateDirectory,
    root: PathBuf,
    root_text: PyStr,
}

impl Case {
    fn new(label: &str) -> Case {
        let directory =
            PrivateDirectory::create(&format!("generation-{label}-")).expect("a private directory");
        let root = directory.path().join("case");
        make_dirs(&root);
        let root_text = PyStr::from_surrogateescape(root.as_os_str().as_bytes());
        Case {
            _directory: directory,
            root,
            root_text,
        }
    }
}

/// `setup(case, root, cli)` of the capture's fixture machinery, declaratively.
fn setup(case: &Record, root: &Path, command_line: bool) {
    let write = |path: &Path, bytes: &[u8]| {
        std::fs::write(path, bytes).expect("write a fixture file");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o664)).expect("a mode");
    };
    if command_line {
        // The capture ran the two original scripts from this directory; the Rust programs need nothing in it, so only the
        // directory is made (the saved trees' rows of those scripts are dropped by `tree::saved`).
        let scripts = root.join("node/.claude/skills/vllm-recipe-explorer/scripts");
        make_dirs(&scripts);
        if text_of(member(case, "owner")).equals("gen_recipe_set") {
            let defaults = load("default-inputs.json");
            if !(has(case, "missing_parsed")) {
                let parsed: Vec<u8> = if has(case, "parsed_bytes") {
                    hex_decode(
                        &text_of(member(case, "parsed_bytes"))
                            .to_utf8()
                            .expect("hex"),
                    )
                } else {
                    let value = if has(case, "parsed") {
                        member(case, "parsed")
                    } else {
                        member(&defaults, "parsed")
                    };
                    value.dumps_ascii().expect("JSON").into_bytes()
                };
                write(&root.join("parsed.json"), &parsed);
            }
            let recipe = if has(case, "recipe") {
                member(case, "recipe")
            } else {
                member(&defaults, "recipe")
            };
            write(
                &root.join("recipe.json"),
                recipe.dumps_ascii().expect("JSON").as_bytes(),
            );
            if has(case, "companion") {
                // The companion is now the Rust trial owner's two sources (`anchor::trial_source_paths`): "actual" = the live
                // sources of this crate, "missing" = neither, any other text = that text as `run_trial.rs` and an empty session.
                let companion = text_of(member(case, "companion")).to_utf8().expect("text");
                let sources = root.join(COMPANION_DIR);
                let live = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
                match companion.as_str() {
                    "missing" => {}
                    "actual" => {
                        make_dirs(&sources);
                        for name in ["run_trial.rs", "run_trial_session.rs"] {
                            write(
                                &sources.join(name),
                                &std::fs::read(live.join(name)).expect("the live trial source"),
                            );
                        }
                    }
                    other => {
                        make_dirs(&sources);
                        write(&sources.join("run_trial.rs"), other.as_bytes());
                        write(&sources.join("run_trial_session.rs"), b"");
                    }
                }
            }
        }
    }
    if has(case, "setup") {
        for item in items(member(case, "setup")) {
            let parts = items(item);
            let kind = text_of(&parts[0]).to_utf8().expect("text");
            let path = root.join(native(&text_of(&parts[1])));
            assert!(
                !text_of(&parts[1])
                    .code_points()
                    .windows(2)
                    .any(|pair| pair == [46, 46])
                    && !text_of(&parts[1]).equals("")
                    && !text_of(&parts[1])
                        .to_utf8()
                        .unwrap_or_default()
                        .starts_with('/'),
                "a setup path stays inside the case"
            );
            make_dirs(path.parent().expect("a parent"));
            let mode = |at: usize| match &parts[at] {
                Record::Integer(number) => number.parse::<u32>().expect("a mode"),
                other => panic!("{}", other.repr()),
            };
            match kind.as_str() {
                "dir" => {
                    make_dirs(&path);
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode(2)))
                        .expect("a mode");
                }
                "link" => {
                    let target = native(&text_of(&parts[2]));
                    symlink(target, &path).expect("a fixture link");
                }
                "file" | "file-text" | "file-hex" => {
                    let bytes = if kind == "file-hex" {
                        hex_decode(&text_of(&parts[2]).to_utf8().expect("hex"))
                    } else {
                        text_of(&parts[2]).to_utf8().expect("text").into_bytes()
                    };
                    write(&path, &bytes);
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode(3)))
                        .expect("a mode");
                }
                other => panic!("{other}"),
            }
        }
    }
}

fn show(entries: &[Entry]) -> String {
    entries
        .iter()
        .map(|entry| {
            format!(
                "{:?} {:o} {} {:?} {}",
                entry.path.repr(),
                entry.mode,
                entry.kind,
                entry.target.as_ref().map(PyStr::repr),
                entry
                    .bytes
                    .as_ref()
                    .map_or(String::new(), |bytes| String::from_utf8_lossy(bytes)
                        .chars()
                        .take(80)
                        .collect())
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn tree_difference(label: &str, expected: &[Entry], actual: &[Entry]) -> Option<String> {
    if expected == actual {
        None
    } else {
        Some(format!(
            "{label}: the file tree differs\n--- want\n{}\n--- got\n{}",
            show(expected),
            show(actual)
        ))
    }
}

mod reference_cases {
    use super::*;

    /// A command line's saved standard error without the frames of the original's traceback: the header and each frame (`File`
    /// line, source line, caret marks) of the two original scripts or of the `json` modules; anything else is refused.
    fn strip_original_frames(saved: &[u8], scripts: &[u8]) -> Result<Vec<u8>, String> {
        const HEADER: &[u8] = b"Traceback (most recent call last):\n";
        let Some(mut rest) = saved.strip_prefix(HEADER) else {
            return Ok(saved.to_vec());
        };
        let allowed = |file: &[u8]| -> bool {
            [
                b"gen_recipe_set.py".as_slice(),
                b"feedback_log.py".as_slice(),
            ]
            .iter()
            .any(|name| file == [scripts, b"/", name].concat().as_slice())
                || file.ends_with(b"/json/__init__.py")
                || file.ends_with(b"/json/decoder.py")
        };
        let mut frames = 0;
        while rest.starts_with(b"  File \"") {
            let end = rest
                .iter()
                .position(|&byte| byte == b'\n')
                .map_or(rest.len(), |at| at + 1);
            let line = &rest[..end];
            let after = &line[b"  File \"".len()..];
            let Some(quote) = after.iter().position(|&byte| byte == b'"') else {
                return Err("a frame without a file".to_string());
            };
            if !allowed(&after[..quote]) {
                return Err(format!(
                    "a frame outside the original's modules: {}",
                    String::from_utf8_lossy(line)
                ));
            }
            frames += 1;
            rest = &rest[end..];
            while rest.starts_with(b"    ") {
                let end = rest
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .map_or(rest.len(), |at| at + 1);
                rest = &rest[end..];
            }
        }
        if frames == 0 || rest.is_empty() || rest.starts_with(b" ") {
            return Err(
                "no frame, no final block, or a final block that starts with a space".to_string(),
            );
        }
        Ok(rest.to_vec())
    }

    fn api_request(case: &Record, root: &PyStr) -> Record {
        let mut request = Members::new();
        request.set("id", member(case, "id").clone());
        let mut operation = text_of(member(case, "owner"));
        operation.push_str(".");
        operation.push_py(&text_of(member(case, "function")));
        request.set("operation", wire_text(&operation));
        request.set("args", member(case, "args").clone());
        request.set("kwargs", member(case, "kwargs").clone());
        if has(case, "context") {
            request.set("context", member(case, "context").clone());
        }
        rebased(&Record::Object(request), root)
    }

    fn run_api(case: &Record) -> Option<String> {
        let id = text_of(member(case, "id")).to_utf8().expect("text");
        let directory = Case::new(&id);
        setup(case, &directory.root, false);
        let before = tree::snapshot(&directory.root);
        let want_before = tree::saved(&format!("api/{id}/before.json"));
        if let Some(problem) =
            tree_difference(&format!("{id} fixture before"), &want_before, &before)
        {
            return Some(problem);
        }
        let request = api_request(case, &directory.root_text);
        let line = request.dumps_ascii().expect("a request line");
        let mut command = Command::new(env!("CARGO_BIN_EXE_recipe_generation_api"));
        run_under_capture_umask(&mut command);
        command
            .arg("evaluate-jsonl")
            .current_dir(&directory.root)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = spawn_locked(&mut command).expect("start the service");
        {
            use std::io::Write;
            let mut input = child.stdin.take().expect("stdin");
            input
                .write_all(line.as_bytes())
                .and_then(|()| input.write_all(b"\n"))
                .expect("send the request");
        }
        let output = child.wait_with_output().expect("the service ends");
        if output.status.code() != Some(0) || !output.stderr.is_empty() {
            return Some(format!(
                "{id}: transport {:?} {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let rows: Vec<&[u8]> = output
            .stdout
            .split(|&byte| byte == b'\n')
            .filter(|row| !row.is_empty())
            .collect();
        if rows.len() != 1 {
            return Some(format!("{id}: {} records", rows.len()));
        }
        let got = loads_text(&PyStr::from_surrogateescape(rows[0])).expect("a record");
        let expected = rebased(
            &load(&format!("api/{id}/original.json")),
            &directory.root_text,
        );
        if !same_record(&expected, &got) {
            return Some(format!(
                "{id}: the record differs\n  want {}\n  got  {}",
                expected.repr(),
                got.repr()
            ));
        }
        let after = tree::snapshot(&directory.root);
        tree_difference(&id, &tree::saved(&format!("api/{id}/after.json")), &after)
    }

    #[test]
    fn the_128_saved_function_calls_are_reproduced_whole_with_their_file_trees() {
        let cases = load("cases.json");
        assert_eq!(items(&cases).len(), 128);
        let failures: Vec<String> = items(&cases).iter().filter_map(run_api).collect();
        assert!(
            failures.is_empty(),
            "{} of 128 differ:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// A timestamp `YYYY-MM-DDTHH:MM:SS[.ffffff]` as a comparable tuple.
    fn instant(text: &str) -> Option<(u32, u32, u32, u32, u32, u32, u32)> {
        let (date, time) = text.split_once('T')?;
        let mut date = date.split('-');
        let mut time_parts = time.split(':');
        let (seconds, micros) = match time_parts.clone().nth(2)?.split_once('.') {
            Some((whole, fraction)) if fraction.len() == 6 => (whole, fraction.parse().ok()?),
            Some(_) => return None,
            None => (time_parts.clone().nth(2)?, 0),
        };
        Some((
            date.next()?.parse().ok()?,
            date.next()?.parse().ok()?,
            date.next()?.parse().ok()?,
            time_parts.next()?.parse().ok()?,
            time_parts.next()?.parse().ok()?,
            seconds.parse().ok()?,
            micros,
        ))
    }

    fn run_command_line(case: &Record) -> Option<String> {
        let id = text_of(member(case, "id")).to_utf8().expect("text");
        let owner = text_of(member(case, "owner")).to_utf8().expect("text");
        let directory = Case::new(&id);
        setup(case, &directory.root, true);
        // The program is staged where the deployed skill keeps its executables: a copy, never a link.
        let installed_dir = directory
            .root
            .join("node/.claude/skills/vllm-recipe-explorer/rust/runtime/target/release");
        make_dirs(&installed_dir);
        let binary = installed_dir.join(&owner);
        let built = match owner.as_str() {
            "gen_recipe_set" => env!("CARGO_BIN_EXE_gen_recipe_set"),
            _ => env!("CARGO_BIN_EXE_feedback_log"),
        };
        copy_locked(built, &binary).expect("stage the program");
        let staged = |entries: Vec<Entry>| -> (Vec<Entry>, Vec<Entry>) {
            let skip = [
                "node/.claude/skills/vllm-recipe-explorer/rust",
                "node/.claude/skills/vllm-recipe-explorer/rust/runtime",
                "node/.claude/skills/vllm-recipe-explorer/rust/runtime/target",
                "node/.claude/skills/vllm-recipe-explorer/rust/runtime/target/release",
            ];
            let binary_path = format!(
                "node/.claude/skills/vllm-recipe-explorer/rust/runtime/target/release/{owner}"
            );
            entries.into_iter().partition(|entry| {
                let path = entry.path.to_utf8().unwrap_or_default();
                skip.contains(&path.as_str())
                    || path == binary_path
                    || path == COMPANION_DIR
                    || path.starts_with(&format!("{COMPANION_DIR}/"))
            })
        };
        let (installed_before, before) = staged(tree::snapshot(&directory.root));
        if let Some(problem) = tree_difference(
            &format!("{id} fixture before"),
            &tree::saved(&format!("cli/{id}/before.json")),
            &before,
        ) {
            return Some(problem);
        }
        let saved = load(&format!("cli/{id}/original.json"));
        let arguments: Vec<OsString> = items(member(case, "args"))
            .iter()
            .map(|argument| {
                let rebased = replace_token(&text_of(argument), "@CASE@", &directory.root_text);
                OsString::from_vec(rebased.to_surrogateescape_bytes().expect("an argument"))
            })
            .collect();
        let began = recipe_runtime::feedback::local_now_iso();
        let mut command = Command::new(&binary);
        run_under_capture_umask(&mut command);
        command
            .args(&arguments)
            .current_dir(&directory.root)
            .env_clear();
        let output = output_locked(&mut command).expect("run the program");
        let ended = recipe_runtime::feedback::local_now_iso();
        let root_bytes = directory.root.as_os_str().as_bytes();
        let want_out = replace_bytes(
            &std::fs::read(data(&format!("cli/{id}/stdout.bin"))).expect("saved stdout"),
            "@CASE@",
            root_bytes,
        );
        let saved_err = std::fs::read(data(&format!("cli/{id}/stderr.bin"))).expect("saved stderr");
        let scripts = b"@CASE@/node/.claude/skills/vllm-recipe-explorer/scripts";
        let want_err = match strip_original_frames(&saved_err, scripts) {
            Ok(rest) => replace_bytes(&rest, "@CASE@", root_bytes),
            Err(problem) => {
                return Some(format!(
                    "{id}: the saved diagnostic is not in the expected shape: {problem}"
                ))
            }
        };
        let wanted_status = match member(&saved, "exit_code") {
            Record::Integer(number) => number.to_string(),
            other => panic!("{}", other.repr()),
        };
        let mut problems: Vec<String> = Vec::new();
        if output.status.code().map(|code| code.to_string()) != Some(wanted_status.clone()) {
            problems.push(format!(
                "status {:?} want {wanted_status}",
                output.status.code()
            ));
        }
        if output.stdout != want_out {
            problems.push(format!(
                "stdout differs:\n--- want\n{}\n--- got\n{}",
                String::from_utf8_lossy(&want_out),
                String::from_utf8_lossy(&output.stdout)
            ));
        }
        if output.stderr != want_err {
            problems.push(format!(
                "stderr differs:\n--- want\n{}\n--- got\n{}",
                String::from_utf8_lossy(&want_err),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let (installed_after, after) = staged(tree::snapshot(&directory.root));
        if installed_before != installed_after {
            problems.push("the staged program changed".to_string());
        }
        let mut expected_after = tree::saved(&format!("cli/{id}/after.json"));
        let mut actual_after = after;
        if has(case, "clock_dynamic") {
            // The production clock: both timestamps are the same ISO text inside the execution interval; everything else is exact.
            let log = "logs/feedback.jsonl";
            let at = actual_after
                .iter()
                .position(|entry| entry.path.equals(log))
                .expect("the log");
            let want_at = expected_after
                .iter()
                .position(|entry| entry.path.equals(log))
                .expect("the saved log");
            let raw = actual_after[at].bytes.clone().expect("log bytes");
            let want_raw = expected_after[want_at]
                .bytes
                .clone()
                .expect("saved log bytes");
            let record = loads_text(&PyStr::from_surrogateescape(&raw)).expect("a record");
            let want = loads_text(&PyStr::from_surrogateescape(&want_raw)).expect("a saved record");
            let stamp = text_of(member(&record, "timestamp"))
                .to_utf8()
                .expect("text");
            let keys = |value: &Record| match value {
                Record::Object(map) => map.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>(),
                other => panic!("{}", other.repr()),
            };
            let interval = instant(&began) <= instant(&stamp) && instant(&stamp) <= instant(&ended);
            if !(stamp
                == text_of(member(&record, "selection_timestamp"))
                    .to_utf8()
                    .expect("text")
                && instant(&stamp).is_some()
                && interval
                && keys(&record) == keys(&want))
            {
                problems.push(format!(
                    "the production clock's record is wrong: {stamp} in [{began}, {ended}]"
                ));
            }
            let mut projected = String::from_utf8(raw).expect("UTF-8 log");
            for key in ["timestamp", "selection_timestamp"] {
                let shown = |value: &Record| {
                    Record::Object({
                        let mut one = Members::new();
                        one.set(key, member(value, key).clone());
                        one
                    })
                    .dumps_unicode()
                    .expect("JSON")
                    .to_utf8()
                    .expect("text")
                };
                let (needle, replacement) = (shown(&record), shown(&want));
                let needle = needle
                    .trim_start_matches('{')
                    .trim_end_matches('}')
                    .to_string();
                let replacement = replacement
                    .trim_start_matches('{')
                    .trim_end_matches('}')
                    .to_string();
                assert_eq!(projected.matches(&needle).count(), 1, "{needle}");
                projected = projected.replacen(&needle, &replacement, 1);
            }
            actual_after[at].bytes = Some(projected.into_bytes());
            expected_after[want_at].bytes = Some(want_raw);
        }
        if let Some(problem) = tree_difference(&id, &expected_after, &actual_after) {
            problems.push(problem);
        }
        if problems.is_empty() {
            None
        } else {
            Some(format!("{id} {arguments:?}: {}", problems.join("; ")))
        }
    }

    #[test]
    fn the_26_saved_command_lines_end_as_the_originals_did_with_their_file_trees() {
        let cases = load("cli-cases.json");
        assert_eq!(items(&cases).len(), 26);
        let failures: Vec<String> = items(&cases).iter().filter_map(run_command_line).collect();
        assert!(
            failures.is_empty(),
            "{} of 26 differ:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    #[test]
    fn the_diagnostic_comparator_removes_only_original_frames_and_keeps_the_whole_final_block() {
        let scripts = b"@CASE@/s";
        let saved: &[u8] = b"Traceback (most recent call last):\n  File \"@CASE@/s/gen_recipe_set.py\", line 9, in <module>\n    x()\n    ^^^\n  File \"/usr/lib/python3.12/json/decoder.py\", line 1, in f\n    y\nValueError: a\n    indented second line\nthird\n";
        assert_eq!(
            strip_original_frames(saved, scripts).expect("stripped"),
            b"ValueError: a\n    indented second line\nthird\n".to_vec()
        );
        assert_eq!(
            strip_original_frames(b"usage: x\n", scripts).expect("plain"),
            b"usage: x\n".to_vec()
        );
        assert!(strip_original_frames(b"Traceback (most recent call last):\n  File \"/elsewhere/other.py\", line 1, in f\n    x\nE: m\n", scripts).is_err());
        assert!(strip_original_frames(b"Traceback (most recent call last):\n  File \"@CASE@/s/feedback_log.py\", line 1, in f\n    x\n", scripts).is_err());
        assert!(
            strip_original_frames(b"Traceback (most recent call last):\nE: m\n", scripts).is_err()
        );
    }
}

mod parser_cases {
    use super::*;
    use recipe_runtime::cliparse::{parse, Outcome, Value};
    use recipe_runtime::generation_cli::{feedback_spec, generator_spec};

    fn args(list: &[&str]) -> Vec<PyStr> {
        list.iter().map(|argument| PyStr::new(argument)).collect()
    }

    const REQUIRED: [&str; 12] = [
        "--parsed",
        "p",
        "--recipe",
        "r",
        "--name",
        "n",
        "--repo",
        "d",
        "--port",
        "80",
        "--served-model-name",
        "s",
    ];

    fn exits_with(spec: &recipe_runtime::cliparse::Spec, list: &[&str]) -> i32 {
        match parse(spec, &args(list), Some("80")) {
            Outcome::Exit { status, .. } => status,
            Outcome::Values(_) => panic!("{list:?} was accepted"),
        }
    }

    /// What the shell callers of `gen_recipe_set` and `feedback_log` rely on: `--option=value` is read, a value that looks like an
    /// option is refused, a missing required option or a bad number ends with status 2, and `-h` ends with status 0.
    #[test]
    fn the_command_lines_of_the_two_programs_end_the_way_their_shell_callers_expect() {
        let generator = generator_spec();
        let mut ok = REQUIRED.to_vec();
        ok.extend(["--topology=multi", "--force"]);
        match parse(&generator, &args(&ok), Some("80")) {
            Outcome::Values(values) => {
                assert!(matches!(values.get("topology"), Some(Value::Text(text)) if text.equals("multi")));
                assert!(matches!(values.get("force"), Some(Value::Flag)));
            }
            Outcome::Exit { status, stderr, .. } => {
                panic!("refused with {status}: {}", stderr.to_utf8().unwrap_or_default())
            }
        }
        assert_eq!(exits_with(&generator, &["-h"]), 0);
        assert_eq!(exits_with(&generator, &[]), 2);
        let mut value_like_option = REQUIRED.to_vec();
        value_like_option.extend(["--image", "--force"]);
        assert_eq!(exits_with(&generator, &value_like_option), 2);
        let mut bad_topology = REQUIRED.to_vec();
        bad_topology.extend(["--topology", "other"]);
        assert_eq!(exits_with(&generator, &bad_topology), 2);
        let mut bad_port = REQUIRED.to_vec();
        bad_port[9] = "eighty";
        assert_eq!(exits_with(&generator, &bad_port), 2);
        assert_eq!(exits_with(&generator, &[REQUIRED.as_slice(), &["--bogus"]].concat()), 2);

        let feedback = feedback_spec();
        assert_eq!(exits_with(&feedback, &["-h"]), 0);
        assert_eq!(exits_with(&feedback, &[]), 2);
        assert_eq!(
            exits_with(&feedback, &["--model-id", "m", "--quantization"]),
            2
        );
    }
}

mod clock_cases {
    use super::*;
    use recipe_runtime::feedback::{iso_text, local_now_iso};

    /// Runs the service once with an empty environment except `TZ=<tz>` and returns the `timestamp` and `selection_timestamp`
    /// texts of one `feedback_log.build_record` answer.
    fn stamps_under(tz: &str) -> (String, String) {
        let request = r#"{"id":"c","operation":"feedback_log.build_record","args":["m","q",1,0.5,1,1,1,0.5]}"#;
        let mut command = Command::new(env!("CARGO_BIN_EXE_recipe_generation_api"));
        command
            .arg("evaluate-jsonl")
            .env_clear()
            .env("TZ", tz)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = spawn_locked(&mut command).expect("start the service");
        {
            use std::io::Write;
            child
                .stdin
                .take()
                .expect("stdin")
                .write_all(format!("{request}\n").as_bytes())
                .expect("send");
        }
        let output = child.wait_with_output().expect("ends");
        let record = loads_text(&PyStr::from_surrogateescape(
            output.stdout.split(|&b| b == b'\n').next().expect("a line"),
        ))
        .expect("a record");
        let field = |name: &str| {
            text_of(member(member(&record, "value"), name))
                .to_utf8()
                .expect("text")
        };
        (field("timestamp"), field("selection_timestamp"))
    }

    /// Seconds since 1970 of the wall-clock fields of `YYYY-MM-DDTHH:MM:SS[.ffffff]`, read as if they were UTC.
    fn wall_seconds(stamp: &str) -> i64 {
        let number = |range: std::ops::Range<usize>| stamp[range].parse::<i64>().expect("digits");
        let (year, month, day) = (number(0..4), number(5..7), number(8..10));
        let shifted_year = if month <= 2 { year - 1 } else { year };
        let era = shifted_year.div_euclid(400);
        let year_of_era = shifted_year - era * 400;
        let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        let days = era * 146_097 + day_of_era - 719_468;
        days * 86_400 + number(11..13) * 3600 + number(14..16) * 60 + number(17..19)
    }

    /// The record stamped by the production clock carries one local ISO text in both timestamp fields, the microseconds are
    /// written only when they are not zero, and the text follows the process time zone.
    #[test]
    fn the_production_clock_stamps_one_iso_text_and_microseconds_appear_only_when_not_zero() {
        let (stamp, selection) = stamps_under("UTC0");
        assert_eq!(stamp, selection);
        assert!(stamp.len() == 19 || stamp.len() == 26, "{stamp}");
        assert_eq!(&stamp[10..11], "T", "{stamp}");

        // Two processes run one after the other, so the gap is 9 hours plus the time between their starts; 120 s is far above
        // that and far below any other offset.
        let (east, _) = stamps_under("<+09>-9");
        let gap = wall_seconds(&east) - wall_seconds(&stamp);
        assert!(
            (gap - 9 * 3600).abs() <= 120,
            "UTC0 {stamp} and <+09>-9 {east} differ by {gap} s, not 9 hours"
        );

        assert_eq!(iso_text(1_730_000_000, 0).len(), 19);
        assert!(iso_text(1_730_000_000, 5).ends_with(".000005"));
        let shown = local_now_iso();
        assert!(shown.len() == 19 || shown.len() == 26, "{shown}");
    }
}

mod path_cases {
    use super::*;
    use recipe_runtime::recipe_set::makedirs;

    /// What the generator relies on when it makes the output directories: missing parents are made, an existing directory is
    /// accepted, and a path through a plain file fails.
    #[test]
    fn makedirs_makes_missing_parents_accepts_a_directory_and_fails_through_a_file() {
        let base = PrivateDirectory::create("generation-makedirs-").expect("a private directory");
        std::fs::write(base.path().join("file"), b"x").expect("file");
        let root = base.path().to_string_lossy().into_owned();
        makedirs(&PyStr::new(&format!("{root}/a/b/c"))).expect("nested directories are made");
        assert!(base.path().join("a/b/c").is_dir());
        makedirs(&PyStr::new(&format!("{root}/a/b/c/"))).expect("an existing directory is accepted");
        assert!(makedirs(&PyStr::new(&format!("{root}/file/sub"))).is_err());
        assert!(!base.path().join("file/sub").exists());
    }
}

/// The parity check reads the Rust trial owner instead of the retired `run_trial.py`: every non-exempt candidate field the
/// original trial read (`candidate.get("<field>")` of its saved source text) is also found in the live Rust trial sources, and
/// the live sources have no gap.
mod companion_cases {
    use super::*;
    use recipe_runtime::recipe_set::{
        consumed_fields, rust_trial_consumed_fields, rust_trial_serve_knob_gaps,
    };

    #[test]
    fn the_rust_trial_sources_read_every_field_the_original_trial_read_and_reach_the_generated_files(
    ) {
        let original = PyStr::new(
            &std::fs::read_to_string(data("run_trial-source.txt")).expect("the saved source text"),
        );
        let live_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut live = String::new();
        for name in ["run_trial.rs", "run_trial_session.rs"] {
            live.push_str(&std::fs::read_to_string(live_dir.join(name)).expect("a live source"));
            live.push('\n');
        }
        let live = PyStr::new(&live);
        let exempt = recipe_runtime::recipe_set::PARITY_EXEMPT;
        let ours = rust_trial_consumed_fields(&live);
        let mut missing: Vec<String> = consumed_fields(&original)
            .into_iter()
            .filter(|field| !exempt.contains(&field.as_str()) && !ours.contains(field))
            .collect();
        missing.sort();
        missing.dedup();
        assert!(
            missing.is_empty(),
            "fields the original read but the Rust trial sources do not: {missing:?}"
        );
        assert!(rust_trial_serve_knob_gaps(&live).expect("gaps").is_empty());
    }
}

mod anchor_cases {
    use super::*;
    use recipe_runtime::anchor::{default_log_path, skill_root_of, trial_source_paths};

    #[test]
    fn the_skill_root_is_five_directories_above_the_program_and_its_two_places_hang_off_it() {
        let root = skill_root_of(&PyStr::new(
            "/n/.claude/skills/vllm-recipe-explorer/rust/runtime/target/release/gen_recipe_set",
        ));
        assert!(root.equals("/n/.claude/skills/vllm-recipe-explorer"));
        assert!(default_log_path(&root)
            .equals("/n/.claude/skills/vllm-recipe-explorer/feedback/recipe_feedback.jsonl"));
        let sources: Vec<String> = trial_source_paths(&root)
            .iter()
            .map(|path| path.to_utf8().expect("text"))
            .collect();
        assert_eq!(
            sources,
            [
                "/n/.claude/skills/vllm-recipe-explorer/rust/runtime/src/run_trial.rs",
                "/n/.claude/skills/vllm-recipe-explorer/rust/runtime/src/run_trial_session.rs"
            ]
        );
        // A shallower path just ends at the top.
        assert!(skill_root_of(&PyStr::new("/a/b")).equals("/"));
    }

    /// A staged program learns its root from the path it was started by, lexically: links in that path are not resolved and a
    /// relative start is made absolute against the working directory it was started in.
    #[test]
    fn a_staged_program_derives_its_root_lexically_from_how_it_was_started() {
        let area = PrivateDirectory::create("generation-anchor-").expect("a private directory");
        let real = area.path().join("real");
        let staged = real.join("skill/rust/runtime/target/release");
        make_dirs(&staged);
        let program = staged.join("recipe_generation_api");
        copy_locked(env!("CARGO_BIN_EXE_recipe_generation_api"), &program)
            .expect("stage the program");
        symlink(&real, area.path().join("link")).expect("a link");
        let ask = |argv0: &Path, directory: &Path| -> String {
            let mut command = Command::new(argv0);
            command.arg("constants").current_dir(directory).env_clear();
            let output = output_locked(&mut command).expect("run the program");
            assert_eq!(
                output.status.code(),
                Some(0),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let record =
                loads_text(&PyStr::from_surrogateescape(&output.stdout)).expect("constants");
            text_of(member(&record, "DEFAULT_LOG_PATH"))
                .to_utf8()
                .expect("text")
        };
        let base = area.path().to_string_lossy().into_owned();
        // started through the link: the link stays in the path
        let through_link = area
            .path()
            .join("link/skill/rust/runtime/target/release/recipe_generation_api");
        assert_eq!(
            ask(&through_link, area.path()),
            format!("{base}/link/skill/feedback/recipe_feedback.jsonl")
        );
        // started by a relative path with dots: made absolute and normalized, not resolved
        let relative =
            Path::new("./link/skill/rust/../rust/runtime/target/release/recipe_generation_api");
        assert_eq!(
            ask(relative, area.path()),
            format!("{base}/link/skill/feedback/recipe_feedback.jsonl")
        );
        // started by the real path
        assert_eq!(
            ask(&program, area.path()),
            format!("{base}/real/skill/feedback/recipe_feedback.jsonl")
        );
    }

    /// `append` without a path uses the module default: the explicit root of the call when given, else the deployed root.
    #[test]
    fn append_without_a_path_uses_the_default_log_of_the_explicit_root_of_the_call() {
        let area = Case::new("default-log");
        let request = |extra: &str| {
            format!(
                r#"{{"id":"d","operation":"feedback_log.append","args":[{{"timestamp":"t","selection_timestamp":"s"}}],"kwargs":{{}},"context":{{"now_iso":"2026-11-06T01:02:03","skill_root":{extra}}}}}"#
            )
        };
        let root_json = wire_text(&area.root_text)
            .dumps_ascii()
            .expect("JSON");
        let mut command = Command::new(env!("CARGO_BIN_EXE_recipe_generation_api"));
        command
            .arg("evaluate-jsonl")
            .current_dir(&area.root)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = spawn_locked(&mut command).expect("start");
        {
            use std::io::Write;
            child
                .stdin
                .take()
                .expect("stdin")
                .write_all(format!("{}\n", request(&root_json)).as_bytes())
                .expect("send");
        }
        let output = child.wait_with_output().expect("ends");
        assert_eq!(output.status.code(), Some(0));
        let record = loads_text(&PyStr::from_surrogateescape(
            output.stdout.split(|&b| b == b'\n').next().expect("a line"),
        ))
        .expect("a record");
        let expected_path = format!("{}/feedback/recipe_feedback.jsonl", area.root.display());
        assert_eq!(
            text_of(member(&record, "value")).to_utf8().expect("text"),
            expected_path
        );
        let written = std::fs::read_to_string(&expected_path).expect("the default log");
        assert!(
            written.starts_with(
                "{\"timestamp\": \"t\", \"selection_timestamp\": \"s\", \"actual_vram_gb\": null"
            ),
            "{written}"
        );
        assert!(written.ends_with("}\n"));
    }
}

/// The frozen post-quality measurement program, on a tiny schedule (2 rounds of 3 calls): these are diagnostic children of the
/// checks, not official measurements. Its rows come from saved original results: `_build_yaml` of a full recipe, `serve_env_pairs`
/// of a dict, `_normalize` of a fully timestamped record (the real clock still runs inside it), `generate` with `force` over
/// three existing files, and `append` of a complete record to a real JSONL log.
mod bench_cases {
    use super::*;

    fn case_of(id: &str) -> Record {
        let cases = load("cases.json");
        items(&cases)
            .iter()
            .find(|case| text_of(member(case, "id")).equals(id))
            .unwrap_or_else(|| panic!("{id}"))
            .clone()
    }

    fn saved_value(id: &str, root: &PyStr) -> Record {
        rebased(
            member(&load(&format!("api/{id}/original.json")), "value"),
            root,
        )
    }

    fn saved_text(id: &str, key: &str) -> PyStr {
        text_of(member(&load(&format!("api/{id}/original.json")), key))
    }

    fn row(metric: &str, id: &str, root: &PyStr, keep_context: bool) -> Members {
        let case = rebased(&case_of(id), root);
        let mut row = Members::new();
        row.set("metric", wire_string(metric));
        let mut operation = text_of(member(&case, "owner"));
        operation.push_str(".");
        operation.push_py(&text_of(member(&case, "function")));
        row.set("operation", wire_text(&operation));
        row.set("args", member(&case, "args").clone());
        row.set("kwargs", member(&case, "kwargs").clone());
        if keep_context && has(&case, "context") {
            row.set("context", member(&case, "context").clone());
        }
        row.set("expected", saved_value(id, root));
        row.set("expected_stderr", wire_text(&saved_text(id, "stderr")));
        row
    }

    /// `files` / `log` expectations from the saved tree after the call.
    fn file_expectation(id: &str, path: &str, root: &PyStr) -> Record {
        let entry = tree::saved(&format!("api/{id}/after.json"))
            .into_iter()
            .find(|entry| entry.path.equals(path))
            .unwrap_or_else(|| panic!("{path}"));
        let mut item = Members::new();
        let mut absolute = root.clone();
        absolute.push_str("/");
        absolute.push_py(&entry.path);
        item.set("path", wire_text(&absolute));
        item.set(
            "text",
            wire_string(&String::from_utf8(entry.bytes.expect("bytes")).expect("UTF-8")),
        );
        item.set("mode", integer(entry.mode));
        Record::Object(item)
    }

    struct Prepared {
        case: Case,
        fixture: PathBuf,
    }

    fn prepare(edit: impl Fn(&mut Vec<Members>)) -> Prepared {
        let case = Case::new("bench");
        // The existing three files of the force row are made the way the saved case made them.
        setup(&case_of("api-083"), &case.root, false);
        let root = &case.root_text;
        let mut rows = vec![
            row("pure.yaml", "api-023", root, true),
            row("pure.pairs", "api-039", root, true),
            row("pure.normalize", "api-072", root, false),
        ];
        let mut generate = row("io.generate", "api-083", root, true);
        generate.set(
            "files",
            Record::Array(vec![
                file_expectation("api-083", "node/configs/generated.yaml", root),
                file_expectation("api-083", "node/configs/generated.sh", root),
                file_expectation("api-083", "node/envs/.env.generated", root),
            ]),
        );
        rows.push(generate);
        let mut append = row("io.append", "api-101", root, true);
        let line = file_expectation("api-101", "logs/nested/feedback.jsonl", root);
        let mut log = Members::new();
        log.set("path", member(&line, "path").clone());
        log.set("line", member(&line, "text").clone());
        log.set("mode", member(&line, "mode").clone());
        append.set("log", Record::Object(log));
        rows.push(append);
        edit(&mut rows);
        let fixture = case.root.join("fixture.json");
        let text = Record::Array(rows.into_iter().map(Record::Object).collect())
            .dumps_ascii()
            .expect("JSON");
        std::fs::write(&fixture, text).expect("the fixture");
        Prepared { case, fixture }
    }

    fn run(prepared: &Prepared) -> (Option<i32>, String, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_recipe_generation_bench"));
        command
            .args(["--fixture"])
            .arg(&prepared.fixture)
            .args(["--rounds", "2", "--iterations", "3"])
            .env_clear();
        let output = output_locked(&mut command).expect("run the benchmark program");
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    #[test]
    fn the_whole_program_measures_after_every_whole_value_stream_and_file_check_and_the_log_ends_with_one_line_per_call(
    ) {
        let prepared = prepare(|_| {});
        let (code, out, err) = run(&prepared);
        assert_eq!(code, Some(0), "{err}");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 6, "{out}");
        assert_eq!(lines[0], "{\"rounds\": 2, \"iterations\": 3}");
        for (line, metric) in lines[1..].iter().zip([
            "pure.yaml",
            "pure.pairs",
            "pure.normalize",
            "io.generate",
            "io.append",
        ]) {
            let report = loads_text(&PyStr::new(line)).expect("a series");
            assert_eq!(
                text_of(member(&report, "metric")).to_utf8().expect("text"),
                metric
            );
            assert_eq!(items(member(&report, "rounds")).len(), 2);
        }
        // The warm call wrote one line and the log was then cleared outside the timers; the 2 x 3 measured calls left six.
        let log = prepared.case.root.join("logs/nested/feedback.jsonl");
        let written = std::fs::read(&log).expect("the log");
        let want = file_expectation(
            "api-101",
            "logs/nested/feedback.jsonl",
            &prepared.case.root_text,
        );
        let line = text_of(member(&want, "text")).to_utf8().expect("text");
        assert_eq!(String::from_utf8(written).expect("UTF-8"), line.repeat(6));
        assert_eq!(
            std::fs::metadata(&log)
                .expect("the log")
                .permissions()
                .mode()
                & 0o7777,
            0o664
        );
        // The generated files keep their expected text and modes (the force row rewrote them each time).
        for (path, mode) in [
            ("node/configs/generated.yaml", 0o640),
            ("node/configs/generated.sh", 0o755),
            ("node/envs/.env.generated", 0o600),
        ] {
            let info = std::fs::metadata(prepared.case.root.join(path)).expect("a generated file");
            assert_eq!(info.permissions().mode() & 0o7777, mode, "{path}");
        }
    }

    fn assert_no_report(prepared: &Prepared, fragment: &str) {
        let (code, out, err) = run(prepared);
        assert_eq!(code, Some(1), "{err}");
        assert!(
            out.is_empty(),
            "nothing is timed or reported after a failed check: {out}"
        );
        assert!(err.contains(fragment), "{err}");
    }

    #[test]
    fn a_wrong_value_a_wrong_stream_a_wrong_file_or_a_failing_call_ends_the_run_before_anything_is_reported(
    ) {
        // A later row with a wrong whole value: nothing is reported even though the first rows are right.
        assert_no_report(
            &prepare(|rows| {
                rows[1].set("expected", Record::Array(vec![]));
            }),
            "differs from the saved original result",
        );
        // The standard error is part of the original result.
        assert_no_report(
            &prepare(|rows| {
                rows[3].set("expected_stderr", wire_string("unexpected warning\n"));
            }),
            "differs from the saved original result",
        );
        // A file the call must leave behind with other text.
        assert_no_report(
            &prepare(|rows| {
                let mut files = match rows[3].field("files") {
                    Some(Record::Array(items)) => items.clone(),
                    _ => panic!(),
                };
                if let Record::Object(first) = &mut files[0] {
                    first.set("text", wire_string("other"));
                }
                rows[3].set("files", Record::Array(files));
            }),
            "differs from the saved original result",
        );
        // A log whose appended line is not the expected one.
        assert_no_report(
            &prepare(|rows| {
                let mut log = match rows[4].field("log") {
                    Some(Record::Object(map)) => map.clone(),
                    _ => panic!(),
                };
                log.set("line", wire_string("{}\n"));
                rows[4].set("log", Record::Object(log));
            }),
            "does not hold exactly 1 expected line",
        );
        // A call that fails before measurement.
        assert_no_report(
            &prepare(|rows| {
                rows[2].set("args", Record::Array(vec![integer(3)]));
            }),
            "fails before measurement",
        );
    }
}

mod constants_cases {
    use super::*;

    /// The module constants as one flat object: tuples and sets are arrays (the declared conversion of the Python wrappers is
    /// theirs), the probe table is an object, in declaration order; values equal the original's definitions (re-read from
    /// the golden `source_constants.json`, extracted once from the frozen source text).
    #[test]
    fn the_constants_are_one_flat_object_equal_to_the_originals_definitions() {
        let mut command = Command::new(env!("CARGO_BIN_EXE_recipe_generation_api"));
        command.arg("constants").env_clear();
        let output = output_locked(&mut command).expect("run the service");
        assert_eq!(output.status.code(), Some(0));
        let constants =
            loads_text(&PyStr::from_surrogateescape(&output.stdout)).expect("constants");
        let keys: Vec<String> = match &constants {
            Record::Object(map) => map
                .iter()
                .map(|(key, _)| key.as_str().expect("text").to_owned())
                .collect(),
            other => panic!("{}", other.repr()),
        };
        assert_eq!(
            keys,
            [
                "SERVE_KNOB_KEYS",
                "_NATIVE_QUANT_VALUES",
                "_PARITY_EXEMPT",
                "_PROBE",
                "ESTIMATED_FIELDS",
                "NULLABLE_FIELDS",
                "DEFAULT_LOG_PATH"
            ]
        );
        let strings = |value: &Record| -> Vec<String> {
            items(value)
                .iter()
                .map(|item| text_of(item).to_utf8().expect("text"))
                .collect()
        };
        // The golden of the original's definitions (their string members in definition order, extracted once from the frozen
        // source text): the tuples are equal in order, the set has the same members.
        let golden = load("source_constants.json");
        for name in ["SERVE_KNOB_KEYS", "ESTIMATED_FIELDS", "NULLABLE_FIELDS"] {
            assert_eq!(
                strings(member(&constants, name)),
                strings(member(&golden, name)),
                "{name}"
            );
        }
        // The sets: the same members as the original's set displays.
        let native = items(member(&constants, "_NATIVE_QUANT_VALUES"));
        assert_eq!(native.len(), 11);
        assert!(native.iter().any(|item| matches!(item, Record::Null)));
        let mut exempt = strings(member(&constants, "_PARITY_EXEMPT"));
        let mut want = strings(member(&golden, "_PARITY_EXEMPT"));
        exempt.sort();
        want.sort();
        assert_eq!(exempt.len(), 11);
        assert_eq!(exempt, want);
        let probe = member(&constants, "_PROBE");
        assert_eq!(member(probe, "enforce_eager"), &Record::Bool(true));
        assert_eq!(member(probe, "batch"), &integer(4242));
        assert_eq!(
            member(probe, "gpu_memory_utilization"),
            &Record::Float(0.77)
        );
        assert!(text_of(member(&constants, "DEFAULT_LOG_PATH"))
            .to_utf8()
            .expect("text")
            .ends_with("/feedback/recipe_feedback.jsonl"));
    }
}

/// The parity repairs of the independent review (I1 raw keyword text, I2 the one NaN object, I3 the typed root of `_normalize`),
/// as raw request lines and raw reply lines authored in `data/generation_parity/cases.json` (built with `json.dumps` defaults by a
/// stdlib-only script; no original module is involved). The reply is compared as text, so a repeated raw key cannot hide behind a
/// parser that would collapse it.
mod parity_cases {
    use super::*;

    #[test]
    fn the_raw_replies_of_the_repaired_cases_are_exactly_the_authored_lines() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("checks")
            .join("data")
            .join("generation_parity")
            .join("cases.json");
        let bytes = std::fs::read(path).expect("the authored cases");
        let cases = loads_text(&PyStr::from_surrogateescape(&bytes)).expect("authored JSON");
        assert_eq!(items(&cases).len(), 14);
        let mut wrong: Vec<String> = Vec::new();
        for case in items(&cases) {
            let id = text_of(member(case, "id")).to_utf8().expect("text");
            let request = text_of(member(case, "request")).to_utf8().expect("text");
            let expected = text_of(member(case, "expected")).to_utf8().expect("text");
            let mut command = Command::new(env!("CARGO_BIN_EXE_recipe_generation_api"));
            command
                .arg("evaluate-jsonl")
                .env_clear()
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = spawn_locked(&mut command).expect("start the service");
            {
                use std::io::Write;
                child
                    .stdin
                    .take()
                    .expect("stdin")
                    .write_all(format!("{request}\n").as_bytes())
                    .expect("send");
            }
            let output = child.wait_with_output().expect("the service ends");
            let got = String::from_utf8_lossy(&output.stdout).into_owned();
            if output.status.code() != Some(0)
                || !output.stderr.is_empty()
                || got != format!("{expected}\n")
            {
                wrong.push(format!(
                    "{id}\n  want {expected}\n  got  {}",
                    got.trim_end()
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of 14 differ:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    /// The measurement program reads its input with the same decoder, so a NaN key written twice is one key there too. A JSON
    /// `expected` cannot name a non-string key, so the row is refused by the preflight, and the refusal shows the value the call
    /// returned: one `nan` key holding the later value (a plain-float decoder would show two).
    #[test]
    fn the_measurement_programs_input_keeps_the_one_nan_object_too() {
        let case = Case::new("bench-nan");
        let fixture = case.root.join("fixture.json");
        let row = r#"[{"metric": "pure.normalize", "operation": "feedback_log._normalize", "args": [[[NaN, 1], [NaN, 2], ["timestamp", "provided"], ["selection_timestamp", "kept"]]], "kwargs": {}, "expected": {}}]"#;
        std::fs::write(&fixture, row).expect("the fixture");
        let mut command = Command::new(env!("CARGO_BIN_EXE_recipe_generation_bench"));
        command
            .args(["--fixture"])
            .arg(&fixture)
            .args(["--rounds", "2", "--iterations", "3"])
            .env_clear();
        let output = output_locked(&mut command).expect("run the benchmark program");
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let message = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(
            message.contains("{nan: 2, 'timestamp': 'provided', 'selection_timestamp': 'kept'"),
            "{message}"
        );
    }
}
