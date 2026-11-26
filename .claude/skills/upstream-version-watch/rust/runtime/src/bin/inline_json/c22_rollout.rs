//! Local projection for V's c22 B rollout check. The caller binds the session
//! and workspace and supplies either a snapshot and turn or fresh session dates.
use agent_runtime_support::{
    pyjson,
    pystr::PyStr,
    pyvalue::{PyDict, PyValue},
};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

const MAX_INPUT: usize = 32 * 1024 * 1024;
const MAX_LINE: usize = 2 * 1024 * 1024;
const MAX_OUTPUT: usize = 64 * 1024;
const MAX_DEPTH: usize = 64;
const MAX_TEXT: usize = 4096;
const MAX_SESSION_ENTRIES: usize = 4096;

type Result<T> = std::result::Result<T, &'static str>;

pub(super) fn run(args: &[String]) -> i32 {
    let [path, session, workspace, turn] = args else {
        eprintln!("usage: inline_json c22-rollout ROLLOUT_PATH SESSION_UUID WORKSPACE TURN_ID");
        return 2;
    };
    if !absolute(path) || path == "/" || !uuid(session) || !absolute(workspace) || !token(turn) {
        eprintln!("c22-rollout: invalid path, session UUID, workspace or turn ID");
        return 2;
    }
    emit("c22-rollout", recover(path, session, workspace, turn))
}

pub(super) fn run_fresh(args: &[String]) -> i32 {
    let [root, session, workspace, days @ ..] = args else {
        eprintln!("usage: inline_json c22-fresh-rollout SESSIONS_ROOT SESSION_UUID WORKSPACE DAY [DAY ...]");
        return 2;
    };
    if !absolute(root)
        || root == "/"
        || !uuid(session)
        || !absolute(workspace)
        || !(1..=3).contains(&days.len())
        || !days.iter().all(|day| calendar_day(day.as_bytes(), b'/'))
    {
        eprintln!("c22-fresh-rollout: expected an absolute sessions root and workspace, a session UUID, and one to three YYYY/MM/DD dates");
        return 2;
    }
    let output = find_fresh_rollout(root, session, days)
        .and_then(|file| recover_file(file, session, workspace, None));
    emit("c22-fresh-rollout", output)
}

fn emit(command: &str, output: Result<String>) -> i32 {
    match output {
        Ok(output) => {
            let mut stdout = io::stdout().lock();
            if stdout
                .write_all(output.as_bytes())
                .and_then(|()| stdout.flush())
                .is_ok()
            {
                return 0;
            }
            eprintln!("{command}: could not write projection");
        }
        Err(reason) => eprintln!("{command}: {reason}"),
    }
    1
}

fn absolute(path: &str) -> bool {
    path == "/"
        || (path.starts_with('/')
            && path.len() <= MAX_TEXT
            && !path.chars().any(char::is_control)
            && path[1..]
                .split('/')
                .all(|part| !matches!(part, "" | "." | "..")))
}

fn lower_hex(b: u8) -> bool {
    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => lower_hex(byte),
        })
}

fn token(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn fd_path(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn descend(mut dir: File, path: &str) -> io::Result<File> {
    let mut directories = OpenOptions::new();
    directories
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW);
    for part in path.split_terminator('/') {
        dir = directories.open(fd_path(&dir).join(part))?;
    }
    Ok(dir)
}

fn open_directory(path: &str) -> io::Result<File> {
    let root = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open("/")?;
    descend(root, path.trim_start_matches('/'))
}

fn open_rollout(path: &str) -> io::Result<File> {
    let (parent, name) = path.rsplit_once('/').expect("validated absolute path");
    open_rollout_at(&open_directory(parent)?, OsStr::new(name))
}

fn open_rollout_at(dir: &File, name: &OsStr) -> io::Result<File> {
    // Inspect the pinned inode before opening it for I/O, including devices and FIFOs.
    let entry = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(fd_path(dir).join(name))?;
    let meta = entry.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    File::open(fd_path(&entry))
}

fn find_fresh_rollout(root: &str, session: &str, days: &[String]) -> Result<File> {
    let root = open_directory(root).map_err(|_| "could not open sessions root without symlinks")?;
    let suffix = format!("-{session}.jsonl");
    let mut entries = 0;
    let mut found = None;
    for (index, day) in days.iter().enumerate() {
        if days[..index].contains(day) {
            continue;
        }
        let base = root
            .try_clone()
            .map_err(|_| "could not retain sessions root")?;
        let dir = match descend(base, day) {
            Ok(dir) => dir,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return Err("could not open scoped session date without symlinks"),
        };
        for entry in
            fs::read_dir(fd_path(&dir)).map_err(|_| "could not list scoped session date")?
        {
            entries += 1;
            if entries > MAX_SESSION_ENTRIES {
                return Err("scoped session entry limit exceeded");
            }
            let name = entry
                .map_err(|_| "could not read scoped session entry")?
                .file_name();
            let exact = name
                .as_encoded_bytes()
                .strip_prefix(b"rollout-")
                .and_then(|name| name.strip_suffix(suffix.as_bytes()))
                .is_some_and(|prefix| !prefix.is_empty());
            if exact {
                if found.is_some() {
                    return Err("ambiguous session rollout UUID");
                }
                found = Some(
                    open_rollout_at(&dir, &name)
                        .map_err(|_| "expected a regular single-link rollout file")?,
                );
            }
        }
    }
    found.ok_or("no matching rollout in scoped session dates")
}

fn recover(path: &str, session: &str, workspace: &str, turn: &str) -> Result<String> {
    let file = open_rollout(path).map_err(|_| "expected a regular single-link rollout file")?;
    recover_file(file, session, workspace, Some(turn))
}

fn recover_file(file: File, session: &str, workspace: &str, turn: Option<&str>) -> Result<String> {
    let before = file.metadata().map_err(|_| "could not stat rollout")?;
    if before.len() > MAX_INPUT as u64 {
        return Err("rollout exceeds input byte limit");
    }
    let output = project(BufReader::new(&file), session, workspace, turn)?;
    let after = file.metadata().map_err(|_| "could not recheck rollout")?;
    if after.nlink() != 1
        || before.len() != after.len()
        || (before.mtime(), before.mtime_nsec()) != (after.mtime(), after.mtime_nsec())
        || (before.ctime(), before.ctime_nsec()) != (after.ctime(), after.ctime_nsec())
    {
        return Err("rollout changed during recovery");
    }
    Ok(output)
}

// pyjson supports Python's non-JSON constants and a much larger recursion limit.
// Check these two properties before passing the line to the shared parser.
fn bounded_json(line: &str) -> bool {
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for byte in line.bytes() {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
            continue;
        }
        match byte {
            b'"' => quoted = true,
            b'[' | b'{' if depth == MAX_DEPTH => return false,
            b'[' | b'{' => depth += 1,
            b']' | b'}' if depth == 0 => return false,
            b']' | b'}' => depth -= 1,
            b'N' | b'I' => return false,
            _ => {}
        }
    }
    !quoted && depth == 0
}

fn two_digits(bytes: &[u8], at: usize) -> u8 {
    (bytes[at] - b'0') * 10 + (bytes[at + 1] - b'0')
}

fn calendar_day(b: &[u8], separator: u8) -> bool {
    if b.len() != 10
        || !b.iter().enumerate().all(|(i, byte)| match i {
            4 | 7 => *byte == separator,
            _ => byte.is_ascii_digit(),
        })
    {
        return false;
    }
    let year = u16::from(two_digits(b, 0)) * 100 + u16::from(two_digits(b, 2));
    let days = match two_digits(b, 5) {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => return false,
    };
    year != 0 && (1..=days).contains(&two_digits(b, 8))
}

fn timestamp(text: &str) -> bool {
    let b = text.as_bytes();
    if b.len() < 19
        || !calendar_day(&b[..10], b'-')
        || !b[10..19].iter().enumerate().all(|(i, byte)| match i {
            0 => *byte == b'T',
            3 | 6 => *byte == b':',
            _ => byte.is_ascii_digit(),
        })
        || two_digits(b, 11) > 23
        || two_digits(b, 14) > 59
        || two_digits(b, 17) > 59
    {
        return false;
    }
    let mut zone = &b[19..];
    if let Some(fraction) = zone.strip_prefix(b".") {
        let digits = fraction.iter().take_while(|b| b.is_ascii_digit()).count();
        if !(1..=9).contains(&digits) {
            return false;
        }
        zone = &fraction[digits..];
    }
    match zone {
        b"Z" => true,
        [b'+' | b'-', h1, h2, b':', m1, m2] => {
            [h1, h2, m1, m2].into_iter().all(u8::is_ascii_digit)
                && [*h1, *h2] <= *b"23"
                && [*m1, *m2] <= *b"59"
        }
        _ => false,
    }
}

fn dict(value: Option<&PyValue>) -> Result<&PyDict> {
    match value {
        Some(PyValue::Dict(value)) => Ok(value),
        _ => Err("expected rollout object"),
    }
}

fn string(value: &PyDict, key: &str) -> Result<String> {
    if let Some(PyValue::Str(text)) = value.get(key) {
        if let Some(text) = text.to_utf8() {
            if !text.is_empty() && text.len() <= MAX_TEXT && !text.chars().any(char::is_control) {
                return Ok(text);
            }
        }
    }
    Err("missing or invalid rollout string")
}

fn atom(value: &PyDict, key: &str) -> Result<String> {
    let text = string(value, key)?;
    token(&text)
        .then_some(text)
        .ok_or("invalid rollout identifier")
}

fn object<const N: usize>(fields: [(&str, PyValue); N]) -> PyValue {
    let mut result = PyDict::new();
    for (key, value) in fields {
        result.set(key, value);
    }
    PyValue::Dict(result)
}

fn session_meta(meta: &PyDict, session: &str, workspace: &str) -> Result<PyValue> {
    let id = string(meta, "id")?;
    let cwd = string(meta, "cwd")?;
    let source = string(meta, "source")?;
    if id != session || cwd != workspace || source != "exec" {
        return Err("rollout session, workspace or source does not match");
    }
    let git = dict(meta.get("git"))?;
    let branch = string(git, "branch")?;
    let commit = string(git, "commit_hash")?;
    if !branch.split('/').all(token)
        || !matches!(commit.len(), 40 | 64)
        || !commit.bytes().all(lower_hex)
    {
        return Err("invalid rollout Git identity");
    }
    Ok(object([
        ("id", PyValue::str(&id)),
        ("cwd", PyValue::str(&cwd)),
        ("source", PyValue::str(&source)),
        ("cli_version", PyValue::str(&atom(meta, "cli_version")?)),
        (
            "git",
            object([
                ("branch", PyValue::str(&branch)),
                ("commit_hash", PyValue::str(&commit)),
            ]),
        ),
    ]))
}

fn permission_profile(profile: &PyDict) -> Result<PyValue> {
    let filesystem = dict(profile.get("file_system"))?;
    let Some(PyValue::List(entries)) = filesystem.get("entries") else {
        return Err("expected rollout filesystem entries");
    };
    let mut writes = Vec::new();
    for entry in entries {
        let entry = dict(Some(entry))?;
        let access = atom(entry, "access")?;
        if access != "write" {
            continue;
        }
        let path = dict(entry.get("path"))?;
        let kind = atom(path, "type")?;
        let value = string(path, "path")?;
        if kind != "path" || !absolute(&value) {
            return Err("expected a literal absolute rollout write root");
        }
        writes.push(object([
            ("access", PyValue::str(&access)),
            (
                "path",
                object([
                    ("type", PyValue::str(&kind)),
                    ("path", PyValue::str(&value)),
                ]),
            ),
        ]));
    }
    Ok(object([
        ("type", PyValue::str(&atom(profile, "type")?)),
        ("network", PyValue::str(&atom(profile, "network")?)),
        (
            "file_system",
            object([
                ("type", PyValue::str(&atom(filesystem, "type")?)),
                ("entries", PyValue::List(writes)),
            ]),
        ),
    ]))
}

fn turn_context(context: &PyDict, turn: &str, workspace: &str) -> Result<PyValue> {
    let cwd = string(context, "cwd")?;
    if cwd != workspace {
        return Err("rollout turn workspace does not match");
    }
    Ok(object([
        ("turn_id", PyValue::str(turn)),
        ("cwd", PyValue::str(&cwd)),
        ("model", PyValue::str(&atom(context, "model")?)),
        ("effort", PyValue::str(&atom(context, "effort")?)),
        (
            "approval_policy",
            PyValue::str(&atom(context, "approval_policy")?),
        ),
        (
            "permission_profile",
            permission_profile(dict(context.get("permission_profile"))?)?,
        ),
    ]))
}

fn project(
    mut input: impl BufRead,
    session: &str,
    workspace: &str,
    explicit_turn: Option<&str>,
) -> Result<String> {
    let mut bytes = Vec::new();
    let mut total = 0;
    let mut seen = Vec::new();
    let mut output = String::new();
    let mut fresh_turn = None;
    loop {
        bytes.clear();
        let size = input
            .by_ref()
            .take((MAX_LINE + 1) as u64)
            .read_until(b'\n', &mut bytes)
            .map_err(|_| "could not read rollout")?;
        if size == 0 {
            break;
        }
        total += size;
        if size > MAX_LINE || total > MAX_INPUT {
            return Err("rollout exceeds input or line byte limit");
        }
        if bytes.last() != Some(&b'\n') {
            return Err("unterminated rollout line");
        }
        let line = std::str::from_utf8(&bytes).map_err(|_| "rollout is not UTF-8")?;
        if !bounded_json(line) {
            return Err("rollout has invalid or over-depth JSON");
        }
        let parsed =
            pyjson::loads_text_unique(&PyStr::new(line)).map_err(|_| "invalid rollout JSON")?;
        let row = dict(Some(&parsed))?;
        let stamp = string(row, "timestamp")?;
        if !timestamp(&stamp) {
            return Err("invalid rollout timestamp");
        }
        let kind = atom(row, "type")?;
        let payload = dict(row.get("payload"))?;
        if seen.is_empty() && kind != "session_meta" {
            return Err("rollout does not start with session_meta");
        }
        let record = match kind.as_str() {
            "session_meta" => "session_meta",
            "turn_context" => "turn_context",
            "event_msg" => match atom(payload, "type")?.as_str() {
                "task_started" => "task_started",
                "task_complete" => "task_complete",
                "turn_aborted" | "thread_rolled_back" if explicit_turn.is_none() => {
                    return Err("fresh rollout contains an aborted or rolled-back turn");
                }
                _ => continue,
            },
            _ => continue,
        };
        let projected = if record == "session_meta" {
            session_meta(payload, session, workspace)?
        } else {
            let turn = atom(payload, "turn_id")?;
            match explicit_turn.or(fresh_turn.as_deref()) {
                Some(expected) if expected == turn => {}
                Some(_) if explicit_turn.is_some() => continue,
                None if record == "task_started" => fresh_turn = Some(turn.clone()),
                _ => return Err("fresh rollout contains another or out-of-order turn"),
            }
            if record == "task_complete" {
                if !seen.contains(&"task_started") {
                    return Err("rollout task completion precedes start");
                }
                if explicit_turn.is_none() && !seen.contains(&"turn_context") {
                    return Err("fresh rollout task completion precedes turn context");
                }
            }
            if record == "turn_context" {
                turn_context(payload, &turn, workspace)?
            } else {
                object([
                    ("type", PyValue::str(record)),
                    ("turn_id", PyValue::str(&turn)),
                ])
            }
        };
        if seen.contains(&record) {
            return Err("duplicate rollout session or turn record");
        }
        seen.push(record);
        let line = object([
            ("timestamp", PyValue::str(&stamp)),
            ("type", PyValue::str(&kind)),
            ("payload", projected),
        ])
        .dumps_ascii_tight()
        .map_err(|_| "could not serialize rollout projection")?;
        if output.len() + line.len() + 1 > MAX_OUTPUT {
            return Err("rollout projection exceeds output byte limit");
        }
        output.push_str(&line);
        output.push('\n');
    }
    if seen.len() != 4 {
        return Err("rollout lacks the requested complete turn");
    }
    Ok(output)
}

#[cfg(test)]
#[path = "c22_rollout_tests.rs"]
mod tests;
