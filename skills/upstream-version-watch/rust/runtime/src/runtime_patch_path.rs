//! The path semantics `validate_runtime_patch.py` gets from CPython 3.12.3's `pathlib` and `posixpath`, and the file-system calls it makes
//! through them. The POSIX lexical operations inspect the bytes of native paths so components and root spelling are preserved.
//!
//! What is modelled, with the line ranges of the pinned standard library it follows:
//! - `PurePosixPath` text (`str(Path(raw))`): the root (`/` or exactly two slashes), empty and `.` components dropped, `..` kept;
//! - `posixpath.join` / `split` / `normpath` / `abspath` and the non-strict `realpath` (`posixpath.py:428-505`, `_joinrealpath`), including the
//!   `seen` cache, the unresolved-loop return and the recursion through link targets;
//! - `Path.resolve()` (`pathlib.py:1230-1255`): the realpath, then a `stat` whose `ELOOP` becomes `RuntimeError("Symlink loop from ...")`;
//! - `Path.is_file/is_dir` (the ignored errors `ENOENT`, `ENOTDIR`, `EBADF`, `ELOOP`), `Path.mkdir(parents=True, exist_ok=True)`
//!   (`pathlib.py:1308-1323`) and `os.path.exists`.
//!
//! The recursion of `_joinrealpath` through link targets is bounded ([`MAX_LINK_DEPTH`]); the interpreter's own limit is a stack depth, so a
//! chain beyond the bound is named ([`PathFailure::TooDeep`]) and not decided.

use recipe_runtime::stdio::os_failure;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

/// `errno` values `Path.is_file` / `is_dir` treat as "not there": `ENOENT`, `ENOTDIR`, `EBADF`, `ELOOP`.
const IGNORED_ERRNOS: [i32; 4] = [2, 20, 9, 40];
const ENOENT: i32 = 2;
const ELOOP: i32 = 40;
/// How many link targets one `realpath` follows through nested calls before the port stops deciding (the interpreter's bound is its stack).
pub const MAX_LINK_DEPTH: usize = 400;

fn path_buf(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes))
}

/// An `OSError` with the file names the failing call was given (`[Errno N] reason: 'a' -> 'b'`).
#[derive(Debug)]
pub struct OsFault {
    pub error: io::Error,
    pub files: Vec<PathBuf>,
}

impl OsFault {
    pub fn on(error: io::Error, files: &[&Path]) -> OsFault {
        OsFault {
            error,
            files: files.iter().map(|file| file.to_path_buf()).collect(),
        }
    }

    pub fn errno(&self) -> Option<i32> {
        self.error.raw_os_error()
    }

    /// `str(exc)`.
    pub fn message(&self) -> String {
        let mut text = os_failure(&self.error).message().into_owned();
        for (index, file) in self.files.iter().enumerate() {
            text.push_str(if index == 0 { ": " } else { " -> " });
            text.push_str(&crate::py_errors::path_repr(file));
        }
        text
    }
}

/// Why a path operation did not produce a path.
#[derive(Debug)]
pub enum PathFailure {
    /// An `OSError` the caller reports (its `str`).
    Os(OsFault),
    /// `Path.resolve` raised `RuntimeError("Symlink loop from <filename>")`.
    SymlinkLoop { filename: PathBuf },
    /// A chain of link targets deeper than [`MAX_LINK_DEPTH`].
    TooDeep,
}

impl From<OsFault> for PathFailure {
    fn from(fault: OsFault) -> PathFailure {
        PathFailure::Os(fault)
    }
}

fn root_length(raw: &[u8]) -> usize {
    if !raw.starts_with(b"/") {
        0
    } else if raw.starts_with(b"//") && !raw.starts_with(b"///") {
        2
    } else {
        1
    }
}

/// `str(PurePosixPath(raw))`.
pub fn lexical_path(path: &Path) -> PathBuf {
    let raw = path.as_os_str().as_bytes();
    let root = root_length(raw);
    let mut text = vec![b'/'; root];
    let parts: Vec<&[u8]> = raw[root..]
        .split(|byte| *byte == b'/')
        .filter(|part| !part.is_empty() && *part != b".")
        .collect();
    text.extend(parts.join(&b'/'));
    if text.is_empty() {
        text.push(b'.');
    }
    path_buf(text)
}

/// `Path(base) / name` for a base already in [`lexical_path`] form and a single component.
pub fn child(base: &Path, name: &OsStr) -> PathBuf {
    if base.as_os_str() == "." {
        return lexical_path(Path::new(name));
    }
    lexical_path(&base.join(name))
}

/// `Path(path).parent` for a path in [`lexical_path`] form.
pub fn parent(path: &Path) -> PathBuf {
    let text = path.as_os_str().as_bytes();
    let root = root_length(text);
    let rest = &text[root..];
    let parent = rest
        .iter()
        .rposition(|byte| *byte == b'/')
        .map_or(&text[..root], |at| &text[..root + at]);
    if parent.is_empty() {
        PathBuf::from(".")
    } else {
        PathBuf::from(OsStr::from_bytes(parent))
    }
}

/// The components of a path in [`lexical_path`] form, root first when there is one (`PurePath.parts`).
fn components(path: &Path) -> Vec<&OsStr> {
    let text = path.as_os_str().as_bytes();
    let root = root_length(text);
    let mut parts = Vec::new();
    if root > 0 {
        parts.push(OsStr::from_bytes(&text[..root]));
    }
    if text != b"." {
        parts.extend(
            text[root..]
                .split(|byte| *byte == b'/')
                .filter(|part| !part.is_empty())
                .map(OsStr::from_bytes),
        );
    }
    parts
}

/// `Path.name`: the last component (empty for a root and for `.`).
pub fn name_of(path: &Path) -> &OsStr {
    match components(path).pop() {
        Some(last) if !last.as_bytes().starts_with(b"/") => last,
        _ => OsStr::new(""),
    }
}

/// `PurePath.is_relative_to(base)` for two paths in [`lexical_path`] form: `base` is `path` or one of its parents.
pub fn is_relative_to(path: &Path, base: &Path) -> bool {
    let (path, base) = (components(path), components(base));
    path.starts_with(&base)
}

/// `posixpath.join(a, b)`.
fn join(first: &Path, second: &[u8]) -> PathBuf {
    if second.starts_with(b"/") {
        return PathBuf::from(OsStr::from_bytes(second));
    }
    let mut joined = first.as_os_str().as_bytes().to_vec();
    if !joined.is_empty() && !joined.ends_with(b"/") {
        joined.push(b'/');
    }
    joined.extend_from_slice(second);
    path_buf(joined)
}

/// `posixpath.split(path)`.
fn split(path: &[u8]) -> (Vec<u8>, &[u8]) {
    let at = path
        .iter()
        .rposition(|byte| *byte == b'/')
        .map_or(0, |at| at + 1);
    let (head, tail) = (&path[..at], &path[at..]);
    let mut head = head.to_vec();
    if !head.is_empty() && head.iter().any(|byte| *byte != b'/') {
        while head.ends_with(b"/") {
            head.pop();
        }
    }
    (head, tail)
}

/// `posixpath.normpath(path)`.
fn normpath(path: &Path) -> PathBuf {
    let path = path.as_os_str().as_bytes();
    if path.is_empty() {
        return PathBuf::from(".");
    }
    let root = root_length(path);
    let mut kept: Vec<&[u8]> = Vec::new();
    for part in path[root..].split(|byte| *byte == b'/') {
        if part.is_empty() || part == b"." {
            continue;
        }
        let keeps = part != b".."
            || (root == 0 && kept.is_empty())
            || kept.last().is_some_and(|last| *last == b"..");
        if keeps {
            kept.push(part);
        } else {
            kept.pop();
        }
    }
    let mut text = vec![b'/'; root];
    text.extend(kept.join(&b'/'));
    if text.is_empty() {
        text.push(b'.');
    }
    path_buf(text)
}

/// `posixpath.abspath(path)`.
pub fn abspath(path: &Path) -> Result<PathBuf, OsFault> {
    if path.is_absolute() {
        return Ok(normpath(path));
    }
    let dir = std::env::current_dir().map_err(|error| OsFault::on(error, &[]))?;
    Ok(normpath(&join(&dir, path.as_os_str().as_bytes())))
}

type Seen = HashMap<OsString, Option<PathBuf>>;

/// `posixpath._joinrealpath(path, rest, strict=False, seen)`: the path and whether every link was resolved.
fn join_realpath(
    mut path: PathBuf,
    rest: &[u8],
    seen: &mut Seen,
    depth: usize,
) -> Result<(PathBuf, bool), PathFailure> {
    if depth > MAX_LINK_DEPTH {
        return Err(PathFailure::TooDeep);
    }
    let mut rest: &[u8] = rest;
    if rest.starts_with(b"/") {
        rest = &rest[1..];
        path = PathBuf::from("/");
    }
    while !rest.is_empty() {
        let (name, after) = match rest.iter().position(|byte| *byte == b'/') {
            Some(at) => (&rest[..at], &rest[at + 1..]),
            None => (rest, &rest[rest.len()..]),
        };
        rest = after;
        if name.is_empty() || name == b"." {
            continue;
        }
        if name == b".." {
            if path.as_os_str().is_empty() {
                path = PathBuf::from("..");
            } else {
                let (head, tail) = split(path.as_os_str().as_bytes());
                let parent_relative = tail == b"..";
                path = path_buf(head);
                if parent_relative {
                    path = join(&join(&path, b".."), b"..");
                }
            }
            continue;
        }
        let newpath = join(&path, name);
        // `os.lstat` failing is "not a link" (the error is ignored in non-strict mode)
        let is_link = std::fs::symlink_metadata(&newpath)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false);
        if !is_link {
            path = newpath;
            continue;
        }
        if let Some(known) = seen.get(newpath.as_os_str()) {
            match known {
                Some(resolved) => {
                    path = resolved.clone();
                    continue;
                }
                None => return Ok((join(&newpath, rest), false)),
            }
        }
        seen.insert(newpath.as_os_str().to_owned(), None);
        let target =
            std::fs::read_link(&newpath).map_err(|error| OsFault::on(error, &[&newpath]))?;
        let (resolved, ok) = join_realpath(path, target.as_os_str().as_bytes(), seen, depth + 1)?;
        path = resolved;
        if !ok {
            return Ok((join(&path, rest), false));
        }
        seen.insert(newpath.into_os_string(), Some(path.clone()));
    }
    Ok((path, true))
}

/// `posixpath.realpath(filename)` (non-strict).
fn realpath(filename: &Path) -> Result<PathBuf, PathFailure> {
    let (path, _) = join_realpath(
        PathBuf::new(),
        filename.as_os_str().as_bytes(),
        &mut Seen::new(),
        0,
    )?;
    Ok(abspath(&path)?)
}

/// `Path(path).resolve()` for a path in [`lexical_path`] form; the result is again in that form.
pub fn resolve(path: &Path) -> Result<PathBuf, PathFailure> {
    let resolved = lexical_path(&realpath(path)?);
    // non-strict `realpath` returns on a loop; the `stat` is what turns it into an exception
    if let Err(error) = std::fs::metadata(&resolved) {
        if error.raw_os_error() == Some(ELOOP) {
            return Err(PathFailure::SymlinkLoop { filename: resolved });
        }
    }
    Ok(resolved)
}

fn stat_kind(path: &Path, wants: fn(&std::fs::Metadata) -> bool) -> Result<bool, OsFault> {
    match std::fs::metadata(path) {
        Ok(metadata) => Ok(wants(&metadata)),
        Err(error)
            if error
                .raw_os_error()
                .is_some_and(|errno| IGNORED_ERRNOS.contains(&errno)) =>
        {
            Ok(false)
        }
        Err(error) => Err(OsFault::on(error, &[path])),
    }
}

/// `Path.is_file()`.
pub fn is_file(path: &Path) -> Result<bool, OsFault> {
    stat_kind(path, std::fs::Metadata::is_file)
}

/// `Path.is_dir()`.
fn is_dir(path: &Path) -> Result<bool, OsFault> {
    stat_kind(path, std::fs::Metadata::is_dir)
}

/// `os.path.exists(path)`: any failure to `stat` is "no".
pub fn exists(path: &Path) -> bool {
    std::fs::metadata(path).is_ok()
}

/// `Path.read_bytes()`.
pub fn read_bytes(path: &Path) -> Result<Vec<u8>, OsFault> {
    std::fs::read(path).map_err(|error| OsFault::on(error, &[path]))
}

/// `Path(text).mkdir(parents=True, exist_ok=True)`: the recursion through the parent on `FileNotFoundError`, and the `is_dir` test of any other
/// failure (the parent chain is the text's own, `..` components included).
pub fn make_directories(path: &Path) -> Result<(), OsFault> {
    make_directory(path, true, true)
}

fn make_directory(path: &Path, parents: bool, exist_ok: bool) -> Result<(), OsFault> {
    match std::fs::DirBuilder::new().mode(0o777).create(path) {
        Ok(()) => Ok(()),
        Err(error) if error.raw_os_error() == Some(ENOENT) => {
            let parent = parent(path);
            if !parents || parent.as_os_str() == path.as_os_str() {
                return Err(OsFault::on(error, &[path]));
            }
            make_directory(&parent, true, true)?;
            make_directory(path, false, exist_ok)
        }
        Err(error) => {
            if !exist_ok || !is_dir(path)? {
                return Err(OsFault::on(error, &[path]));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_text_drops_empty_and_dot_components_keeps_dotdot_and_two_leading_slashes() {
        for (raw, expected) in [
            ("a//b/./c/", "a/b/c"),
            ("", "."),
            ("./", "."),
            ("configs/../configs", "configs/../configs"),
            ("//a", "//a"),
            ("///a", "/a"),
            ("/", "/"),
        ] {
            assert_eq!(lexical_path(Path::new(raw)).as_os_str(), expected);
        }
    }

    #[test]
    fn child_and_parent_follow_the_path_class() {
        for (base, expected) in [(".", "x"), ("/", "/x"), ("a/b", "a/b/x")] {
            assert_eq!(
                child(Path::new(base), OsStr::new("x")).as_os_str(),
                expected
            );
        }
        for (raw, expected) in [
            ("a/b", "a"),
            ("a", "."),
            ("/a", "/"),
            ("//a", "//"),
            ("/", "/"),
            (".", "."),
        ] {
            assert_eq!(parent(Path::new(raw)).as_os_str(), expected);
        }
        assert_eq!(name_of(Path::new("/a/b.py")), "b.py");
        assert_eq!(name_of(Path::new("/")), "");
    }

    #[test]
    fn normpath_collapses_dotdot_lexically_and_keeps_leading_ones_of_a_relative_path() {
        for (raw, expected) in [
            ("/a/b/../c", "/a/c"),
            ("../../a", "../../a"),
            ("/..", "/"),
            ("//a/..", "//"),
            ("///a", "/a"),
            ("", "."),
        ] {
            assert_eq!(normpath(Path::new(raw)).as_os_str(), expected);
        }
    }

    #[test]
    fn relative_to_compares_components_not_text_prefixes() {
        assert!(is_relative_to(Path::new("/a/bc/d"), Path::new("/a/bc")));
        assert!(!is_relative_to(Path::new("/a/bcd"), Path::new("/a/bc")));
        assert!(is_relative_to(Path::new("/a"), Path::new("/a")));
        assert!(is_relative_to(Path::new("/a"), Path::new("/")));
    }

    #[test]
    fn split_keeps_a_root_head() {
        assert_eq!(split(b"/a"), (b"/".to_vec(), b"a".as_slice()));
        assert_eq!(split(b"a/b"), (b"a".to_vec(), b"b".as_slice()));
        assert_eq!(split(b"a"), (Vec::new(), b"a".as_slice()));
        assert_eq!(split(b"/"), (b"/".to_vec(), b"".as_slice()));
    }
}
