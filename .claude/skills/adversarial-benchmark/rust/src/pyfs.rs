//! The file-system operations the repeat axis performs, with the observable behaviour of CPython 3.12.3's
//! `pathlib` and `open()`: path text normalisation, `Path.mkdir(parents=True, exist_ok=True)`, `Path.is_dir()`,
//! `Path.write_text()` and `Path.read_text()`.
//!
//! Failures are returned as [`Failure`]s carrying the exception class and `str(exception)` the original raises.
//! Mutation order matters and is kept: `write_text` creates or truncates the file *before* it encodes the text, so
//! text that cannot be encoded leaves an empty file behind, exactly as the original does.
use crate::error::ErrorKind;

use crate::cli::{os_error_text_for_repr, path_repr};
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
        path: std::path::PathBuf,
    },
    /// `ValueError: embedded null byte`.
    EmbeddedNul,
    /// The path text holds a lone surrogate that `os.fsencode` cannot encode.
    Encode(EncodeFailure),
}

impl FsFailure {
    pub fn into_failure(self) -> Failure {
        match self {
            FsFailure::Os { error, path } => Failure::Builtin(
                os_error_kind(&error),
                os_error_text_for_repr(&error, &path_repr(&path)),
            ),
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

pub(crate) fn native_path(path: &WireText) -> Result<std::path::PathBuf, Failure> {
    os_string(path)
        .map(std::path::PathBuf::from)
        .map_err(FsFailure::into_failure)
}

/// `os.fsencode(path)`: UTF-8 with `surrogateescape`; an embedded NUL is a `ValueError`.
pub fn os_string(path: &WireText) -> Result<OsString, FsFailure> {
    let bytes = path.os_bytes().map_err(FsFailure::Encode)?;
    if bytes.contains(&0) {
        return Err(FsFailure::EmbeddedNul);
    }
    Ok(OsString::from_vec(bytes))
}

// ── pathlib text ────────────────────────────────────────────────────────────────

/// `str(PurePosixPath(text))`: empty and `.` components dropped, `..` kept, a leading `//` (exactly two slashes)
/// preserved, an empty result spelled `.`.
pub fn normalize(text: &WireText) -> WireText {
    if let Ok(path) = os_string(text) {
        return crate::wire_text::path_text(&native::normalize(Path::new(&path)));
    }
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
    if !base.is_empty() {
        if let Ok(base) = os_string(base) {
            return crate::wire_text::path_text(&native::join(Path::new(&base), name));
        }
    }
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

/// `Path.is_dir()`; an error other than the ignored ones (for example `EACCES`) is raised.
pub fn is_dir(path: &WireText) -> Result<bool, Failure> {
    native_path(path).map_or(Ok(false), |path| native::is_dir(&path))
}

/// `Path.is_file()`.
pub fn is_file(path: &WireText) -> Result<bool, Failure> {
    native_path(path).map_or(Ok(false), |path| native::is_file(&path))
}

// ── mkdir ───────────────────────────────────────────────────────────────────────

/// `Path(path).mkdir(parents=True, exist_ok=True)` (CPython 3.12.3 `pathlib.Path.mkdir`): try the directory, create
/// the parent recursively when it is missing, and accept an existing directory.
pub fn mkdir_parents_exist_ok(path: &WireText) -> Result<(), Failure> {
    native::mkdir_parents_exist_ok(&native_path(path)?)
}

/// `Path.write_text(text, encoding="utf-8")`: open (create or truncate) first, then encode strictly, then write.
pub fn write_text(path: &WireText, text: &WireText) -> Result<(), Failure> {
    native::write_json_text(&native_path(path)?, text)
}

/// [`strict_utf8`] appended to `out` without a buffer of its own. On failure `out` is left as it was and the error is the
/// one [`strict_utf8`] reports.
pub fn strict_utf8_into(text: &wire::Text<'_>, out: &mut Vec<u8>) -> Result<(), EncodeFailure> {
    if let Some(text) = text.as_str() {
        out.extend_from_slice(text.as_bytes());
        Ok(())
    } else {
        Err(strict_utf8_error(text))
    }
}

/// `text.encode("utf-8")`: any surrogate is a `UnicodeEncodeError`.
pub fn strict_utf8(text: &wire::Text<'_>) -> Result<Vec<u8>, EncodeFailure> {
    text.as_str()
        .map(|text| text.as_bytes().to_vec())
        .ok_or_else(|| strict_utf8_error(text))
}

fn strict_utf8_error(text: &wire::Text<'_>) -> EncodeFailure {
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
    native::list_dir(&native_path(path)?).map(|names| {
        names
            .into_iter()
            .map(|name| os_text(name.as_bytes()))
            .collect()
    })
}

/// `_load_json`: the JSON document of a file, or `None` for any `OSError` and `ValueError` (unreadable, not UTF-8,
/// not JSON). A document nested beyond the interpreter's recursion limit is a `RecursionError`, which the original
/// does not catch.
pub fn load_json_or_none(path: &WireText) -> Result<Option<Record>, Failure> {
    native::load_json_or_none(&native_path(path)?)
}

pub(crate) fn read_optional_json_bytes(path: &WireText) -> Option<Vec<u8>> {
    native::read_optional_json_bytes(&native_path(path).ok()?)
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
    native::read_bytes(&native_path(path)?)
}

pub(crate) fn read_bytes_utf8(path: &str) -> Result<Vec<u8>, Failure> {
    native::read_bytes(Path::new(path))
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
pub fn read_in_blocks(path: &WireText, consume: impl FnMut(&[u8])) -> Result<(), Failure> {
    native::read_in_blocks(&native_path(path)?, consume)
}

/// `Path.write_bytes(data)`: create or truncate, then write.
pub fn write_bytes(path: &WireText, data: &[u8]) -> Result<(), Failure> {
    native::write_bytes(&native_path(path)?, data)
}

/// `Path.mkdir()` without parents and without `exist_ok`.
pub fn mkdir_plain(path: &WireText) -> Result<(), Failure> {
    native::mkdir_plain(&native_path(path)?)
}

/// `Path.unlink()`.
pub fn unlink(path: &WireText) -> Result<(), Failure> {
    native::unlink(&native_path(path)?)
}

pub(crate) mod native {
    use super::{
        os_error_kind, wire, ErrorKind, Failure, OsStrExt, OsString, OsStringExt, Path, Record,
        Write,
    };
    use agent_runtime_support::json::wire::Text;
    use std::path::PathBuf;

    fn check_path(path: &Path) -> Result<(), super::FsFailure> {
        if path.as_os_str().as_bytes().contains(&0) {
            Err(super::FsFailure::EmbeddedNul)
        } else {
            Ok(())
        }
    }
    fn os_failure(error: std::io::Error, path: &Path) -> super::FsFailure {
        super::FsFailure::Os {
            error,
            path: path.to_path_buf(),
        }
    }

    // ── pathlib text ────────────────────────────────────────────────────────────────

    /// `str(PurePosixPath(text))`: empty and `.` components dropped, `..` kept, a leading `//` (exactly two slashes)
    /// preserved, an empty result spelled `.`.
    pub fn normalize(path: &Path) -> PathBuf {
        let bytes = path.as_os_str().as_bytes();
        let leading = bytes.iter().take_while(|&&byte| byte == b'/').count();
        let root: &[u8] = match leading {
            0 => b"",
            2 => b"//",
            _ => b"/",
        };
        let mut out = root.to_vec();
        for (index, part) in bytes[leading..]
            .split(|&byte| byte == b'/')
            .filter(|part| !part.is_empty() && *part != b".")
            .enumerate()
        {
            if index > 0 {
                out.push(b'/');
            }
            out.extend_from_slice(part);
        }
        if out.is_empty() {
            PathBuf::from(".")
        } else {
            PathBuf::from(OsString::from_vec(out))
        }
    }

    /// Join a child path and normalize the result without resolving parent components.
    pub fn join(base: &Path, child: impl AsRef<Path>) -> PathBuf {
        normalize(&base.join(child))
    }

    /// The parent of a normalized path.
    pub fn parent(path: &Path) -> PathBuf {
        let bytes = path.as_os_str().as_bytes();
        let parent = match bytes.iter().rposition(|&byte| byte == b'/') {
            None => b".",
            Some(0) => b"/",
            Some(index) => &bytes[..index],
        };
        OsString::from_vec(parent.to_vec()).into()
    }

    // ── stat predicates ─────────────────────────────────────────────────────────────

    fn metadata(path: &Path) -> Result<std::fs::Metadata, super::FsFailure> {
        check_path(path)?;
        std::fs::metadata(path).map_err(|error| os_failure(error, path))
    }

    /// `Path.is_dir()`; an error other than the ignored ones (for example `EACCES`) is raised.
    pub fn is_dir(path: &Path) -> Result<bool, Failure> {
        match metadata(path) {
            Ok(data) => Ok(data.is_dir()),
            Err(failure) if failure.is_ignored_by_stat_predicates() => Ok(false),
            Err(failure) => Err(failure.into_failure()),
        }
    }

    /// `Path.is_file()`.
    pub fn is_file(path: &Path) -> Result<bool, Failure> {
        match metadata(path) {
            Ok(data) => Ok(data.is_file()),
            Err(failure) if failure.is_ignored_by_stat_predicates() => Ok(false),
            Err(failure) => Err(failure.into_failure()),
        }
    }

    // ── mkdir ───────────────────────────────────────────────────────────────────────

    /// `Path(path).mkdir(parents=True, exist_ok=True)` (CPython 3.12.3 `pathlib.Path.mkdir`): try the directory, create
    /// the parent recursively when it is missing, and accept an existing directory.
    pub fn mkdir_parents_exist_ok(path: &Path) -> Result<(), Failure> {
        create_directory(path, true)
    }

    fn create_directory(path: &Path, parents: bool) -> Result<(), Failure> {
        check_path(path).map_err(super::FsFailure::into_failure)?;
        match std::fs::create_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let up = parent(path);
                if !parents || up.as_os_str() == path.as_os_str() {
                    return Err(os_failure(error, path).into_failure());
                }
                create_directory(&up, true)?;
                // `self.mkdir(mode, parents=False, exist_ok=exist_ok)`
                create_directory(path, false)
                    .or_else(|raised| existing_directory_is_fine(path, raised))
            }
            Err(error) => existing_directory_is_fine(path, os_failure(error, path).into_failure()),
        }
    }

    /// `except OSError: if not exist_ok or not self.is_dir(): raise`
    fn existing_directory_is_fine(path: &Path, raised: Failure) -> Result<(), Failure> {
        if is_dir(path)? {
            Ok(())
        } else {
            Err(raised)
        }
    }

    // ── read and write text ─────────────────────────────────────────────────────────

    /// Write text to a file, creating or truncating it.
    pub fn write_text(path: &Path, text: &str) -> Result<(), Failure> {
        write_encoded(path, || Ok(text.as_bytes()))
    }

    /// Create or truncate the output file before encoding an open JSON record.
    pub fn write_json_text(path: &Path, text: &Text<'_>) -> Result<(), Failure> {
        write_encoded(path, || {
            super::strict_utf8(text).map_err(|failure| {
                Failure::Builtin(ErrorKind::UnicodeEncodeError, failure.to_string())
            })
        })
    }

    fn write_encoded<B: AsRef<[u8]>>(
        path: &Path,
        encode: impl FnOnce() -> Result<B, Failure>,
    ) -> Result<(), Failure> {
        check_path(path).map_err(super::FsFailure::into_failure)?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .map_err(|error| os_failure(error, path).into_failure())?;
        let bytes = encode()?;
        file.write_all(bytes.as_ref()).map_err(|error| {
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

    /// The names in a directory in the order the operating system lists them (`os.listdir`).
    pub fn list_dir(path: &Path) -> Result<Vec<OsString>, Failure> {
        check_path(path).map_err(super::FsFailure::into_failure)?;
        let entries =
            std::fs::read_dir(path).map_err(|error| os_failure(error, path).into_failure())?;
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| os_failure(error, path).into_failure())?;
            names.push(entry.file_name());
        }
        Ok(names)
    }

    pub fn load_json_or_none(path: &Path) -> Result<Option<Record>, Failure> {
        let Some(bytes) = read_optional_json_bytes(path) else {
            return Ok(None);
        };
        let decoded = agent_runtime_support::encoding::decode_file_utf8(&bytes)
            .map_err(wire::Error::Encoding)
            .and_then(|text| wire::from_str(&text).map(|doc| Record::decode(doc.root())));
        super::optional_json(decoded)
    }

    pub(crate) fn read_optional_json_bytes(path: &Path) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }

    /// `Path.read_bytes()`.
    pub fn read_bytes(path: &Path) -> Result<Vec<u8>, Failure> {
        check_path(path).map_err(super::FsFailure::into_failure)?;
        super::read_bytes_at(path).map_err(|error| os_failure(error, path).into_failure())
    }

    /// The bytes of a file handed over in blocks, for a reader that folds them (a digest) and does not need them all at
    /// once: the open, read and error behaviour is that of [`read_bytes`] (`Path.read_bytes()`), without holding the file.
    pub fn read_in_blocks(path: &Path, mut consume: impl FnMut(&[u8])) -> Result<(), Failure> {
        use std::io::Read;
        check_path(path).map_err(super::FsFailure::into_failure)?;
        let mut file =
            std::fs::File::open(path).map_err(|error| os_failure(error, path).into_failure())?;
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
    pub fn write_bytes(path: &Path, data: &[u8]) -> Result<(), Failure> {
        check_path(path).map_err(super::FsFailure::into_failure)?;
        std::fs::write(path, data).map_err(|error| os_failure(error, path).into_failure())
    }

    /// `Path.mkdir()` without parents and without `exist_ok`.
    pub fn mkdir_plain(path: &Path) -> Result<(), Failure> {
        check_path(path).map_err(super::FsFailure::into_failure)?;
        std::fs::create_dir(path).map_err(|error| os_failure(error, path).into_failure())
    }

    /// `Path.unlink()`.
    pub fn unlink(path: &Path) -> Result<(), Failure> {
        check_path(path).map_err(super::FsFailure::into_failure)?;
        std::fs::remove_file(path).map_err(|error| os_failure(error, path).into_failure())
    }
}
