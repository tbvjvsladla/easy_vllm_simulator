use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub use crate::shelf::{digest, utf16_cmp};

pub fn joined_path(path: &Path) -> String {
    use std::path::Component;
    let mut joined = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if joined.file_name().is_some_and(|name| name != "..") => {
                joined.pop();
            }
            Component::ParentDir if joined.parent().is_none() && joined.is_absolute() => {}
            part => joined.push(part),
        }
    }
    joined.display().to_string()
}

pub fn trim(text: &str) -> &str {
    crate::trim(text)
}

pub fn compact_json(value: &crate::Value) -> String {
    crate::json(value)
}

pub fn package_root() -> Result<PathBuf, String> {
    std::env::current_exe()
        .map_err(|e| e.to_string())?
        .ancestors()
        .nth(4)
        .map(Path::to_path_buf)
        .ok_or_else(|| "wiki-desk package root is unavailable".into())
}

pub enum FileEntry {
    Regular,
    Other,
}

pub fn walk(
    root: &Path,
    excludes: &[&str],
    visit: &mut impl FnMut(FileEntry, &Path) -> Result<(), String>,
) -> Result<(), String> {
    let entries = fs::read_dir(root).map_err(|e| node_io("scandir", &root.to_string_lossy(), e))?;
    let mut entries = entries
        .collect::<io::Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        if excludes.contains(&entry.file_name().to_string_lossy().as_ref()) {
            continue;
        }
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let path = entry.path();
        if kind.is_dir() {
            walk(&path, excludes, visit)?;
        } else {
            visit(
                if kind.is_file() {
                    FileEntry::Regular
                } else {
                    FileEntry::Other
                },
                &path,
            )?;
        }
    }
    Ok(())
}

pub fn node_io(operation: &str, path: &str, error: io::Error) -> String {
    let (code, message) = match error.raw_os_error() {
        Some(libc::ENOENT) => ("ENOENT", "no such file or directory"),
        Some(libc::EACCES) => ("EACCES", "permission denied"),
        Some(libc::ENOTDIR) => ("ENOTDIR", "not a directory"),
        Some(libc::EISDIR) => ("EISDIR", "illegal operation on a directory"),
        Some(libc::ELOOP) => ("ELOOP", "too many symbolic links encountered"),
        Some(libc::ENAMETOOLONG) => ("ENAMETOOLONG", "name too long"),
        _ => return format!("{operation} '{path}': {error}"),
    };
    format!("{code}: {message}, {operation} '{path}'")
}

pub fn exit(result: Result<i32, String>) -> ! {
    std::process::exit(result.unwrap_or_else(|error| {
        eprintln!("{error}");
        1
    }))
}
