//! Lexical paths relative to the deployed recipe skill.

use crate::pyexpr::Res;
use crate::stdio::os_failure;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The executable lives at <skill>/rust/runtime/target/release/<program>.
pub fn skill_root_of(executable: &Path) -> PathBuf {
    let mut root = executable;
    for _ in 0..5 {
        root = root.parent().unwrap_or(root);
    }
    root.to_path_buf()
}

/// Find the installed skill from the launch path if supplied, otherwise the running executable.
pub fn process_skill_root() -> Res<PathBuf> {
    let started_by = std::env::args_os().next();
    let executable = match started_by {
        Some(name) if name.as_bytes().contains(&b'/') => {
            let path = PathBuf::from(name);
            let absolute = if path.is_absolute() {
                path
            } else {
                std::env::current_dir()
                    .map_err(|error| os_failure(&error))?
                    .join(path)
            };
            lexical_path(&absolute)
        }
        _ => std::env::current_exe().map_err(|error| os_failure(&error))?,
    };
    Ok(skill_root_of(&executable))
}

fn lexical_path(path: &Path) -> PathBuf {
    let bytes = path.as_os_str().as_bytes();
    let leading = bytes.iter().take_while(|&&byte| byte == b'/').count();
    let mut components = Vec::new();
    for component in bytes.split(|&byte| byte == b'/') {
        match component {
            b"" | b"." => (),
            b".." => {
                components.pop();
            }
            name => components.push(name),
        }
    }
    let mut normalized = vec![b'/'; if leading == 2 { 2 } else { 1 }];
    normalized.extend(components.join(&b'/'));
    PathBuf::from(OsStr::from_bytes(&normalized))
}

/// The default feedback log for the installed skill.
pub fn default_log_path(skill_root: &Path) -> PathBuf {
    skill_root.join("feedback/recipe_feedback.jsonl")
}

/// The sources that define which serving knobs the trial consumes, in reading order.
pub fn trial_source_paths(skill_root: &Path) -> [PathBuf; 2] {
    let sources = skill_root.join("rust/runtime/src");
    ["run_trial.rs", "run_trial_session.rs"].map(|name| sources.join(name))
}
