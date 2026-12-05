//! `sweep-path`: the one place a sweep's output directory is chosen, checked and (for a fresh measurement) claimed.
use crate::error::ErrorKind;

use super::{Console, Context, Done, Stop};
use crate::guidellm::Failure;
use crate::ospath::native as ospath;
use crate::pyfs::native::{check_path, is_dir, mkdir_parents_exist_ok, mkdir_plain, normalize};
use crate::pyfs::FsFailure;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

/// `print("[sweep_bench] ERROR --sweep-dir: " + reason, file=sys.stderr)` and `SystemExit(2)`.
fn refuse(console: &mut Console, reason: &str) -> Stop {
    console.warn(&format!("[sweep_bench] ERROR --sweep-dir: {reason}\n"));
    Stop::Exit(2)
}

/// `Path.is_symlink()`: errors that mean "no such file" are `False`, any other is raised.
fn is_symlink(path: &Path) -> Result<bool, Failure> {
    if check_path(path).is_err() {
        return Ok(false);
    }
    match std::fs::symlink_metadata(path) {
        Ok(data) => Ok(data.file_type().is_symlink()),
        Err(error) if matches!(error.raw_os_error(), Some(2 | 20 | 9 | 40)) => Ok(false),
        Err(error) => Err(FsFailure::Os {
            error,
            path: path.to_path_buf(),
        }
        .into_failure()),
    }
}

/// `Path.resolve()` (non-strict): symbolic links of the existing part followed, the rest kept and normalised.
fn resolve(path: &Path) -> Result<PathBuf, Failure> {
    let absolute = ospath::abspath(path)?;
    let mut existing = absolute.clone();
    let mut rest: Vec<OsString> = Vec::new();
    loop {
        check_path(&existing).map_err(FsFailure::into_failure)?;
        match std::fs::canonicalize(&existing) {
            Ok(mut resolved) => {
                for part in rest.iter().rev() {
                    resolved.push(part);
                }
                return Ok(ospath::normpath(&resolved));
            }
            Err(_) => {
                let (head, tail) = ospath::split(&existing);
                if tail.is_empty() || head == existing {
                    return Ok(absolute);
                }
                rest.push(tail);
                existing = head;
            }
        }
    }
}

fn is_sweep_name(name: &OsStr) -> bool {
    let Some(text) = name.to_str() else {
        return false;
    };
    let Some(tail) = text.strip_prefix("sweep_") else {
        return false;
    };
    let mut chars = tail.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// `sweep-path REPO TOPOLOGY PATH REASSEMBLE ACTION`: prints the checked directory; `claim` creates it atomically.
pub(super) fn sweep_path(context: &Context<'_>, console: &mut Console) -> Done {
    if context.args.len() != 5 {
        let count = context.args.len();
        return Err(Failure::builtin(
            ErrorKind::ValueError,
            &if count > 5 {
                "too many values to unpack (expected 5)".to_string()
            } else {
                format!("not enough values to unpack (expected 5, got {count})")
            },
        )
        .into());
    }
    let (repo, topology, raw, reassemble, action) = (
        context.path(0)?,
        context.argument(1)?,
        context.path(2)?,
        context.argument(3)?,
        context.argument(4)?,
    );
    if !matches!(topology, "single" | "multi") || raw.as_os_str().is_empty() {
        return Err(refuse(
            console,
            "explicit topology single|multi and a nonempty path are required",
        ));
    }
    let repo = resolve(repo)?;
    if raw.components().any(|part| part == Component::ParentDir) {
        return Err(refuse(console, "parent traversal is not allowed"));
    }
    let path = normalize(&repo.join(raw));
    let output = repo.join("output");
    let topology_dir = output.join(topology);
    let parent = topology_dir.join("benchlog");
    let (path_parent, name) = ospath::split(&path);
    if normalize(&path_parent) != normalize(&parent) || !is_sweep_name(&name) {
        return Err(refuse(
            console,
            "choose one sweep_* directory directly under output/<topology>/benchlog",
        ));
    }
    for part in [&output, &topology_dir, &parent, &path] {
        if is_symlink(part)? {
            return Err(refuse(console, "symlink paths are not allowed"));
        }
    }
    let reassembling = reassemble == "1";
    if reassembling {
        if !is_dir(&path)? {
            return Err(refuse(console, "reassembly requires an existing directory"));
        }
    } else if ospath::lexists(&path) {
        return Err(refuse(
            console,
            "fresh measurement requires an absent directory; existing evidence is preserved",
        ));
    }
    if action == "claim" && !reassembling {
        let claimed = (|| -> Result<(), Result<Failure, ()>> {
            mkdir_parents_exist_ok(&parent).map_err(Ok)?;
            if resolve(&parent).map_err(Ok)? != parent {
                return Err(Err(()));
            }
            mkdir_plain(&path).map_err(Ok)
        })();
        match claimed {
            Ok(()) => {}
            Err(Err(())) => return Err(refuse(console, "output parent changed to a symlink")),
            Err(Ok(failure)) if is_os_error(&failure) => {
                return Err(refuse(
                    console,
                    &format!("cannot claim fresh output: {}", failure.message()),
                ));
            }
            Err(Ok(failure)) => return Err(failure.into()),
        }
    }
    console.print_path("", &path, "");
    Ok(())
}

/// Whether the failure is an `OSError` (a subclass of it), the only class the claim step turns into a refusal.
fn is_os_error(failure: &Failure) -> bool {
    matches!(
        failure.kind(),
        Some(
            ErrorKind::OsError
                | ErrorKind::FileNotFoundError
                | ErrorKind::FileExistsError
                | ErrorKind::PermissionError
                | ErrorKind::NotADirectoryError
                | ErrorKind::IsADirectoryError
                | ErrorKind::BlockingIOError
                | ErrorKind::InterruptedError
                | ErrorKind::TimeoutError
                | ErrorKind::BrokenPipeError
                | ErrorKind::ChildProcessError
                | ErrorKind::ConnectionAbortedError
                | ErrorKind::ConnectionResetError
                | ErrorKind::ConnectionRefusedError
                | ErrorKind::ProcessLookupError
        )
    )
}
