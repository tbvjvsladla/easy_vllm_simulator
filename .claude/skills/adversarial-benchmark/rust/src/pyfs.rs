//! The file-system operations the repeat axis performs, with the observable behaviour of CPython 3.12.3's
//! `pathlib` and `open()`: path text normalisation, `Path.mkdir(parents=True, exist_ok=True)`, `Path.is_dir()`,
//! `Path.write_text()` and `Path.read_text()`.
//!
//! Failures are returned as [`Failure`]s carrying the exception class and `str(exception)` the original raises.
//! Mutation order matters and is kept: `write_text` creates or truncates the file *before* it encodes the text, so
//! text that cannot be encoded leaves an empty file behind, exactly as the original does.
use crate::error::ErrorKind;

use crate::cli::os_error_text;
use crate::guidellm::Failure;
use crate::wire_text::{os_text, wire_text, WireText, WireTextExt as _};
use agent_runtime_support::encoding::EncodeError as EncodeFailure;
use agent_runtime_support::json::wire::{self, Record};
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

/// `errno` values `Path.is_dir()` and `Path.is_file()` treat as "not that kind of file" instead of raising.
const IGNORED_ERRNOS: [i32; 4] = [2, 20, 9, 40]; // ENOENT, ENOTDIR, EBADF, ELOOP

/// A failed file-system call, before it is turned into the exception the original shows.
#[derive(Debug)]
pub enum FsFailure {
    Os {
        error: std::io::Error,
        path: WireText,
    },
    /// `ValueError: embedded null byte`.
    EmbeddedNul,
    /// The path text holds a lone surrogate that `os.fsencode` cannot encode.
    Encode(EncodeFailure),
}

impl FsFailure {
    pub fn into_failure(self) -> Failure {
        match self {
            FsFailure::Os { error, path } => {
                Failure::builtin(os_error_kind(&error), &os_error_text(&error, &path))
            }
            FsFailure::EmbeddedNul => Failure::builtin(ErrorKind::ValueError, "embedded null byte"),
            FsFailure::Encode(failure) => {
                Failure::builtin(ErrorKind::UnicodeEncodeError, &failure.to_string())
            }
        }
    }

    /// Whether `Path.is_dir()`/`is_file()` report `False` instead of raising.
    fn is_ignored_by_stat_predicates(&self) -> bool {
        match self {
            FsFailure::Os { error, .. } => error
                .raw_os_error()
                .is_some_and(|errno| IGNORED_ERRNOS.contains(&errno)),
            FsFailure::EmbeddedNul | FsFailure::Encode(_) => true,
        }
    }
}

/// The `OSError` subclass Python raises for an operating-system error number (Linux numbering).
pub fn os_error_kind(error: &std::io::Error) -> ErrorKind {
    match error.raw_os_error() {
        Some(1 | 13) => ErrorKind::PermissionError,
        Some(2) => ErrorKind::FileNotFoundError,
        Some(3) => ErrorKind::ProcessLookupError,
        Some(4) => ErrorKind::InterruptedError,
        Some(10) => ErrorKind::ChildProcessError,
        Some(11) => ErrorKind::BlockingIOError,
        Some(17) => ErrorKind::FileExistsError,
        Some(20) => ErrorKind::NotADirectoryError,
        Some(21) => ErrorKind::IsADirectoryError,
        Some(32 | 108) => ErrorKind::BrokenPipeError,
        Some(103) => ErrorKind::ConnectionAbortedError,
        Some(104) => ErrorKind::ConnectionResetError,
        Some(110) => ErrorKind::TimeoutError,
        Some(111) => ErrorKind::ConnectionRefusedError,
        _ => ErrorKind::OsError,
    }
}

/// `os.fsencode(path)`: UTF-8 with `surrogateescape`; an embedded NUL is a `ValueError`.
pub fn os_string(path: &WireText) -> Result<OsString, FsFailure> {
    let bytes = path.os_bytes().map_err(FsFailure::Encode)?;
    if bytes.contains(&0) {
        return Err(FsFailure::EmbeddedNul);
    }
    Ok(OsString::from_vec(bytes))
}

fn os_failure(error: std::io::Error, path: &WireText) -> FsFailure {
    FsFailure::Os {
        error,
        path: path.clone(),
    }
}

// ── pathlib text ────────────────────────────────────────────────────────────────

/// `str(PurePosixPath(text))`: empty and `.` components dropped, `..` kept, a leading `//` (exactly two slashes)
/// preserved, an empty result spelled `.`.
pub fn normalize(text: &WireText) -> WireText {
    let slash = u32::from('/');
    let points = text.code_points().collect::<Vec<_>>();
    let leading = points.iter().take_while(|&&p| p == slash).count();
    let root: &[u32] = match leading {
        0 => &[],
        2 => &[slash, slash],
        _ => &[slash],
    };
    let mut out = root.to_vec();
    let mut first = true;
    for part in points[leading..].split(|&p| p == slash) {
        if part.is_empty() || part == [u32::from('.')] {
            continue;
        }
        if !first {
            out.push(slash);
        }
        out.extend_from_slice(part);
        first = false;
    }
    if out.is_empty() {
        return wire_text(".");
    }
    WireText::from_code_points(out)
}

/// `str(Path(base) / name)` for a relative `name` without separators.
pub fn join(base: &WireText, name: &str) -> WireText {
    let mut joined = base.clone();
    if !joined.ends_with_code_point(u32::from('/')) {
        joined.push_str("/");
    }
    joined.push_str(name);
    normalize(&joined)
}

/// `str(Path(base) / child)` where `child` is any string (an absolute `child` replaces `base`).
pub fn join_text(base: &WireText, child: &WireText) -> WireText {
    if child.code_points().collect::<Vec<_>>().first() == Some(&u32::from('/')) {
        return normalize(child);
    }
    let mut joined = base.clone();
    joined.push_str("/");
    joined.push_text(child);
    normalize(&joined)
}

/// `str(Path(path).parent)`.
pub fn parent(path: &WireText) -> WireText {
    let points = path.code_points().collect::<Vec<_>>();
    let slash = u32::from('/');
    match points.iter().rposition(|&p| p == slash) {
        None => wire_text("."),
        Some(0) => wire_text("/"),
        Some(at) => WireText::from_code_points(points[..at].to_vec()),
    }
}

// ── stat predicates ─────────────────────────────────────────────────────────────

fn metadata(path: &WireText) -> Result<std::fs::Metadata, FsFailure> {
    let os = os_string(path)?;
    std::fs::metadata(Path::new(&os)).map_err(|error| os_failure(error, path))
}

/// `Path.is_dir()`; an error other than the ignored ones (for example `EACCES`) is raised.
pub fn is_dir(path: &WireText) -> Result<bool, Failure> {
    match metadata(path) {
        Ok(data) => Ok(data.is_dir()),
        Err(failure) if failure.is_ignored_by_stat_predicates() => Ok(false),
        Err(failure) => Err(failure.into_failure()),
    }
}

/// `Path.is_file()`.
pub fn is_file(path: &WireText) -> Result<bool, Failure> {
    match metadata(path) {
        Ok(data) => Ok(data.is_file()),
        Err(failure) if failure.is_ignored_by_stat_predicates() => Ok(false),
        Err(failure) => Err(failure.into_failure()),
    }
}

// ── mkdir ───────────────────────────────────────────────────────────────────────

/// `Path(path).mkdir(parents=True, exist_ok=True)` (CPython 3.12.3 `pathlib.Path.mkdir`): try the directory, create
/// the parent recursively when it is missing, and accept an existing directory.
pub fn mkdir_parents_exist_ok(path: &WireText) -> Result<(), Failure> {
    create_directory(path, true)
}

fn create_directory(path: &WireText, parents: bool) -> Result<(), Failure> {
    let os = os_string(path).map_err(FsFailure::into_failure)?;
    match std::fs::create_dir(Path::new(&os)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let up = parent(path);
            if !parents || up == *path {
                return Err(os_failure(error, path).into_failure());
            }
            create_directory(&up, true)?;
            // `self.mkdir(mode, parents=False, exist_ok=exist_ok)`
            create_directory(path, false).or_else(|raised| existing_directory_is_fine(path, raised))
        }
        Err(error) => existing_directory_is_fine(path, os_failure(error, path).into_failure()),
    }
}

/// `except OSError: if not exist_ok or not self.is_dir(): raise`
fn existing_directory_is_fine(path: &WireText, raised: Failure) -> Result<(), Failure> {
    if is_dir(path)? {
        Ok(())
    } else {
        Err(raised)
    }
}

// ── read and write text ─────────────────────────────────────────────────────────

/// `Path.write_text(text, encoding="utf-8")`: open (create or truncate) first, then encode strictly, then write.
pub fn write_text(path: &WireText, text: &WireText) -> Result<(), Failure> {
    let os = os_string(path).map_err(FsFailure::into_failure)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(Path::new(&os))
        .map_err(|error| os_failure(error, path).into_failure())?;
    let bytes = strict_utf8(text)
        .map_err(|failure| Failure::builtin(ErrorKind::UnicodeEncodeError, &failure.to_string()))?;
    file.write_all(&bytes).map_err(|error| {
        let detail = error.to_string();
        let message = detail
            .split(" (os error")
            .next()
            .unwrap_or(&detail)
            .to_string();
        let text = match error.raw_os_error() {
            Some(errno) => format!("[Errno {errno}] {message}"),
            None => message,
        };
        Failure::builtin(os_error_kind(&error), &text)
    })
}

/// [`strict_utf8`] appended to `out` without a buffer of its own. On failure `out` is left as it was and the error is the
/// one [`strict_utf8`] reports.
pub fn strict_utf8_into(text: &WireText, out: &mut Vec<u8>) -> Result<(), EncodeFailure> {
    if let Some(text) = text.as_str() {
        out.extend_from_slice(text.as_bytes());
        Ok(())
    } else {
        Err(strict_utf8_error(text))
    }
}

/// `text.encode("utf-8")`: any surrogate is a `UnicodeEncodeError`.
pub fn strict_utf8(text: &WireText) -> Result<Vec<u8>, EncodeFailure> {
    text.as_str()
        .map(|text| text.as_bytes().to_vec())
        .ok_or_else(|| strict_utf8_error(text))
}

fn strict_utf8_error(text: &WireText) -> EncodeFailure {
    let mut points = text.code_points().enumerate();
    let (start, first) = points
        .find(|&(_, point)| char::from_u32(point).is_none())
        .expect("wire text contains a non-scalar");
    let following = points
        .take_while(|&(_, point)| (0xD800..=0xDFFF).contains(&point))
        .count();
    EncodeFailure {
        start,
        end: start + 1 + following,
        first,
    }
}

/// The names in a directory in the order the operating system lists them (`os.listdir`).
pub fn list_dir(path: &WireText) -> Result<Vec<WireText>, Failure> {
    let os = os_string(path).map_err(FsFailure::into_failure)?;
    let entries = std::fs::read_dir(Path::new(&os))
        .map_err(|error| os_failure(error, path).into_failure())?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| os_failure(error, path).into_failure())?;
        names.push(os_text(entry.file_name().as_bytes()));
    }
    Ok(names)
}

/// `_load_json`: the JSON document of a file, or `None` for any `OSError` and `ValueError` (unreadable, not UTF-8,
/// not JSON). A document nested beyond the interpreter's recursion limit is a `RecursionError`, which the original
/// does not catch.
pub fn load_json_or_none(path: &WireText) -> Result<Option<Record>, Failure> {
    let Some(bytes) = read_optional_json_bytes(path) else {
        return Ok(None);
    };
    let decoded = agent_runtime_support::encoding::decode_file_utf8(&bytes)
        .map_err(wire::Error::Encoding)
        .and_then(|text| wire::from_str(&text).map(|doc| Record::decode(doc.root())));
    optional_json(decoded)
}

pub(crate) fn read_optional_json_bytes(path: &WireText) -> Option<Vec<u8>> {
    let os = os_string(path).ok()?;
    std::fs::read(Path::new(&os)).ok()
}

pub(crate) fn optional_json<T>(decoded: Result<T, wire::Error>) -> Result<Option<T>, Failure> {
    match decoded {
        Ok(value) => Ok(Some(value)),
        Err(error @ wire::Error::TooDeep { .. }) => {
            let text = error.to_string();
            Err(Failure::builtin(
                ErrorKind::RecursionError,
                text.strip_prefix("RecursionError: ").unwrap_or(&text),
            ))
        }
        Err(_) => Ok(None),
    }
}

/// `Path.read_bytes()`.
pub fn read_bytes(path: &WireText) -> Result<Vec<u8>, Failure> {
    if let Some(path) = path.as_str() {
        return read_bytes_utf8(path);
    }
    let os = os_string(path).map_err(FsFailure::into_failure)?;
    read_bytes_at(Path::new(&os)).map_err(|error| os_failure(error, path).into_failure())
}

pub(crate) fn read_bytes_utf8(path: &str) -> Result<Vec<u8>, Failure> {
    if path.as_bytes().contains(&0) {
        return Err(FsFailure::EmbeddedNul.into_failure());
    }
    read_bytes_at(Path::new(path)).map_err(|error| {
        let repr = agent_runtime_support::repr_text::exact::repr_str(path);
        Failure::builtin(
            os_error_kind(&error),
            &crate::cli::os_error_text_for_repr(&error, &repr),
        )
    })
}

fn read_bytes_at(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    // open, then read until the end: the same errors at the same steps as `std::fs::read`, but without the size query
    // (`statx`, `lseek`) it makes first. A record file is a few hundred bytes, so the first block takes it whole and the
    // next read sees the end; a larger file grows the buffer.
    let mut file = std::fs::File::open(path)?;
    let mut bytes = vec![0_u8; 4096];
    let mut filled = 0;
    loop {
        if filled == bytes.len() {
            bytes.resize(filled * 2, 0);
        }
        match file.read(&mut bytes[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    bytes.truncate(filled);
    Ok(bytes)
}

/// The bytes of a file handed over in blocks, for a reader that folds them (a digest) and does not need them all at
/// once: the open, read and error behaviour is that of [`read_bytes`] (`Path.read_bytes()`), without holding the file.
pub fn read_in_blocks(path: &WireText, mut consume: impl FnMut(&[u8])) -> Result<(), Failure> {
    use std::io::Read;
    let os = os_string(path).map_err(FsFailure::into_failure)?;
    let mut file = std::fs::File::open(Path::new(&os))
        .map_err(|error| os_failure(error, path).into_failure())?;
    let mut block = vec![0_u8; 64 * 1024];
    loop {
        match file.read(&mut block) {
            Ok(0) => return Ok(()),
            Ok(count) => consume(&block[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(os_failure(error, path).into_failure()),
        }
    }
}

/// `Path.write_bytes(data)`: create or truncate, then write.
pub fn write_bytes(path: &WireText, data: &[u8]) -> Result<(), Failure> {
    let os = os_string(path).map_err(FsFailure::into_failure)?;
    std::fs::write(Path::new(&os), data).map_err(|error| os_failure(error, path).into_failure())
}

/// `Path.mkdir()` without parents and without `exist_ok`.
pub fn mkdir_plain(path: &WireText) -> Result<(), Failure> {
    let os = os_string(path).map_err(FsFailure::into_failure)?;
    std::fs::create_dir(Path::new(&os)).map_err(|error| os_failure(error, path).into_failure())
}

/// `Path.unlink()`.
pub fn unlink(path: &WireText) -> Result<(), Failure> {
    let os = os_string(path).map_err(FsFailure::into_failure)?;
    std::fs::remove_file(Path::new(&os)).map_err(|error| os_failure(error, path).into_failure())
}
