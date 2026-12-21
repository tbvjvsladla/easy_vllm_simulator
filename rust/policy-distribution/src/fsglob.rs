//! `Path.glob`/`rglob`-style listings for the single-component name patterns the callers use: hidden names match, the
//! recursive walk does not descend into symlinked directories, entries of any type (broken symlinks included) are
//! yielded when their name matches, unreadable directories are skipped silently (pathlib swallows PermissionError).
use std::fs;
use std::path::{Path, PathBuf};

/// The name pattern the callers write in their own source (a fixed string, so a bad one is a programming error).
fn compile(pattern: &str) -> glob::Pattern {
    glob::Pattern::new(pattern).unwrap_or_else(|error| panic!("name pattern {pattern:?}: {error}"))
}

fn name_matches(path: &Path, pattern: &glob::Pattern) -> bool {
    path.file_name()
        .is_some_and(|name| pattern.matches(&name.to_string_lossy()))
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    match fs::read_dir(dir) {
        Ok(rd) => rd.flatten().map(|e| e.path()).collect(),
        Err(_) => Vec::new(),
    }
}

/// `dir.glob(pattern)` for a single-component `*` pattern.
pub fn glob(dir: &Path, pattern: &str) -> Vec<PathBuf> {
    let pattern = compile(pattern);
    entries(dir)
        .into_iter()
        .filter(|p| name_matches(p, &pattern))
        .collect()
}

/// `dir.glob("*/<literal>")`: children (directories, symlinks followed) holding an existing `<literal>`.
pub fn glob_child_literal(dir: &Path, literal: &str) -> Vec<PathBuf> {
    entries(dir)
        .into_iter()
        .filter(|p| p.is_dir())
        .map(|p| p.join(literal))
        .filter(|p| p.exists())
        .collect()
}

/// `dir.rglob(pattern)`.
pub fn rglob(dir: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if !dir.is_dir() {
        return out;
    }
    let pattern = compile(pattern);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for p in entries(&d) {
            if name_matches(&p, &pattern) {
                out.push(p.clone());
            }
            let is_link = fs::symlink_metadata(&p)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            if !is_link && p.is_dir() {
                stack.push(p);
            }
        }
    }
    out
}
