//! The `os.path` operations the classifier performs, with the observable behaviour of CPython 3.12.3's `posixpath`, and the
//! listing of a directory by name tail.
//!
//! Unlike [`crate::pyfs`] (which follows `pathlib`), these keep `os.path` semantics: `normpath` resolves `..` and `abspath`
//! joins the working directory.
use crate::error::ErrorKind;

use crate::guidellm::Failure;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::path::PathBuf;

const SLASH: u8 = b'/';
const DOT: u8 = b'.';

fn bytes(path: &Path) -> &[u8] {
    path.as_os_str().as_bytes()
}

fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    OsString::from_vec(bytes).into()
}

/// Compare paths using the escaped representation of non-UTF-8 bytes only for ordering.
pub(crate) fn compare_os_names(a: &OsStr, b: &OsStr) -> std::cmp::Ordering {
    let a = agent_runtime_support::encoding::surrogateescaped(a.as_bytes());
    let b = agent_runtime_support::encoding::surrogateescaped(b.as_bytes());
    a.cmp(b)
}

/// `posixpath.join(a, *parts)`.
pub fn join(first: &Path, rest: &[&OsStr]) -> PathBuf {
    let mut path = bytes(first).to_vec();
    for part in rest {
        let part = part.as_bytes();
        if part.first() == Some(&SLASH) {
            path = part.to_vec();
        } else if path.is_empty() || path.last() == Some(&SLASH) {
            path.extend_from_slice(part);
        } else {
            path.push(SLASH);
            path.extend_from_slice(part);
        }
    }
    path_from_bytes(path)
}

/// `posixpath.join` of plain text parts.
pub fn join_all(first: &Path, rest: &[&str]) -> PathBuf {
    let refs: Vec<&OsStr> = rest.iter().map(OsStr::new).collect();
    join(first, &refs)
}

/// `posixpath.split(path)` -> `(head, tail)`.
pub fn split(path: &Path) -> (PathBuf, OsString) {
    let all = bytes(path);
    let at = all
        .iter()
        .rposition(|&p| p == SLASH)
        .map_or(0, |index| index + 1);
    let (mut head, tail) = (&all[..at], &all[at..]);
    if !head.is_empty() && !head.iter().all(|&p| p == SLASH) {
        let kept = head.iter().rposition(|&p| p != SLASH).map_or(0, |i| i + 1);
        head = &head[..kept];
    }
    (
        path_from_bytes(head.to_vec()),
        OsString::from_vec(tail.to_vec()),
    )
}

/// `posixpath.basename(path)`.
pub fn basename(path: &Path) -> OsString {
    split(path).1
}

/// `posixpath.dirname(path)`.
pub fn dirname(path: &Path) -> PathBuf {
    split(path).0
}

/// `posixpath.normpath(path)`.
pub fn normpath(path: &Path) -> PathBuf {
    let all = bytes(path);
    if all.is_empty() {
        return PathBuf::from(".");
    }
    let mut initial_slashes = usize::from(all[0] == SLASH);
    if initial_slashes == 1
        && all.len() >= 2
        && all[1] == SLASH
        && !(all.len() >= 3 && all[2] == SLASH)
    {
        initial_slashes = 2;
    }
    let dotdot = [DOT, DOT];
    let mut kept: Vec<&[u8]> = Vec::new();
    for component in all.split(|&p| p == SLASH) {
        if component.is_empty() || component == [DOT] {
            continue;
        }
        let keep = component != dotdot
            || (initial_slashes == 0 && kept.is_empty())
            || kept.last().is_some_and(|last| *last == dotdot);
        if keep {
            kept.push(component);
        } else if !kept.is_empty() {
            kept.pop();
        }
    }
    let mut out: Vec<u8> = vec![SLASH; initial_slashes];
    for (index, component) in kept.iter().enumerate() {
        if index > 0 {
            out.push(SLASH);
        }
        out.extend_from_slice(component);
    }
    if out.is_empty() {
        PathBuf::from(".")
    } else {
        path_from_bytes(out)
    }
}

/// The current working directory, preserving operating-system bytes.
fn current_directory() -> Result<PathBuf, Failure> {
    std::env::current_dir().map_err(|error| {
        Failure::builtin(
            crate::pyfs::os_error_kind(&error),
            &crate::cli::os_error_text_for_repr(&error, "''").replacen(": ''", "", 1),
        )
    })
}

/// `posixpath.abspath(path)`.
pub fn abspath(path: &Path) -> Result<PathBuf, Failure> {
    let absolute = if bytes(path).first() == Some(&SLASH) {
        path.to_path_buf()
    } else {
        join(&current_directory()?, &[path.as_os_str()])
    };
    Ok(normpath(&absolute))
}

/// `posixpath.relpath(path, start)` for text arguments.
pub fn relpath(path: &Path, start: &Path) -> Result<PathBuf, Failure> {
    if path.as_os_str().is_empty() {
        return Err(Failure::builtin(ErrorKind::ValueError, "no path specified"));
    }
    let start_abs = abspath(start)?;
    let path_abs = abspath(path)?;
    fn pieces(path: &Path) -> Vec<&[u8]> {
        bytes(path)
            .split(|&p| p == SLASH)
            .filter(|piece| !piece.is_empty())
            .collect()
    }
    let (start_list, path_list) = (pieces(&start_abs), pieces(&path_abs));
    let common = start_list
        .iter()
        .zip(path_list.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts = vec![b"..".as_slice(); start_list.len() - common];
    parts.extend_from_slice(&path_list[common..]);
    if parts.is_empty() {
        return Ok(PathBuf::from("."));
    }
    let mut out: Vec<u8> = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push(SLASH);
        }
        out.extend_from_slice(part);
    }
    Ok(path_from_bytes(out))
}

fn stat_of(path: &Path, follow: bool) -> Option<std::fs::Metadata> {
    if follow {
        std::fs::metadata(path).ok()
    } else {
        std::fs::symlink_metadata(path).ok()
    }
}

/// `os.path.isfile(path)`: any failure to stat is `False`.
pub fn isfile(path: &Path) -> bool {
    stat_of(path, true).is_some_and(|data| data.is_file())
}

/// `os.path.isdir(path)`.
pub fn isdir(path: &Path) -> bool {
    stat_of(path, true).is_some_and(|data| data.is_dir())
}

/// `os.path.lexists(path)`.
pub fn lexists(path: &Path) -> bool {
    stat_of(path, false).is_some()
}

// ── directory listing ───────────────────────────────────────────────────────────

/// The entries of `directory` whose name ends with `suffix` and does not start with a dot, each joined to `directory`, in the
/// operating system's listing order (callers that need an order sort the result). A missing or unreadable directory has none.
pub fn entries_ending_with(directory: &Path, suffix: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.file_name())
        .filter(|name| {
            let name = name.as_bytes();
            name.first() != Some(&DOT) && name.ends_with(suffix.as_bytes())
        })
        .map(|name| join(directory, &[&name]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normpath_follows_posixpath() {
        for (input, expected) in [
            ("", "."),
            ("a//b/./c/..", "a/b"),
            ("/../a", "/a"),
            ("//a", "//a"),
            ("///a", "/a"),
            ("../../a", "../../a"),
            ("a/../..", ".."),
            ("/", "/"),
        ] {
            assert_eq!(
                normpath(Path::new(input)).to_str().unwrap(),
                expected,
                "{input}"
            );
        }
    }

    #[test]
    fn split_and_join_follow_posixpath() {
        let (head, tail) = split(Path::new("/a/b//c"));
        assert_eq!(
            (head.to_str().unwrap(), tail.to_str().unwrap()),
            ("/a/b", "c")
        );
        let (head, tail) = split(Path::new("//x"));
        assert_eq!(
            (head.to_str().unwrap(), tail.to_str().unwrap()),
            ("//", "x")
        );
        assert_eq!(
            join_all(Path::new("a"), &["b", "/c", "d"])
                .to_str()
                .unwrap(),
            "/c/d"
        );
        assert_eq!(join_all(Path::new(""), &["b"]).to_str().unwrap(), "b");
    }

    #[test]
    fn relpath_counts_parents() {
        let r = |a: &str, b: &str| relpath(Path::new(a), Path::new(b)).unwrap();
        assert_eq!(r("/a/b/c", "/a/x"), Path::new("../b/c"));
        assert_eq!(r("/a/b", "/a/b"), Path::new("."));
        assert!(relpath(Path::new(""), Path::new("/a")).is_err());
    }

    #[test]
    fn entries_are_found_by_name_tail_without_hidden_names() {
        let dir = std::env::temp_dir().join(format!("ospath-entries-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.jsonl", "b.jsonl", ".c.jsonl", "d.json", "e.jsonl.tmp"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let mut found: Vec<String> = entries_ending_with(&dir, ".jsonl")
            .iter()
            .map(|path| {
                path.to_str()
                    .unwrap()
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .to_string()
            })
            .collect();
        found.sort();
        assert_eq!(found, ["a.jsonl", "b.jsonl"]);
        assert!(entries_ending_with(&dir.join("absent"), ".jsonl").is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
