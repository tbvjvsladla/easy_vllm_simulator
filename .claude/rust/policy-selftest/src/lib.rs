//! Rust port of the policies runtime self-checks (`.claude/policies/runtime/`):
//! `runtime_selftest.py` (pre-commit tripwires and the regression suite), `antipattern_scan.py` and
//! `constitution_lint.py`. No Python is started; git, node (wiki-desk TS scanner) and bash children are the
//! originals' own.
pub mod antipattern;
pub mod certkey;
pub mod constitution_lint;
pub mod gitx;
pub mod hint_suite;
pub mod pjson;
pub mod pytext;
pub mod selftest;
pub mod suite;
pub mod tempdir;
pub mod tripwires;

use std::path::PathBuf;

/// The repository root the original derived from `__file__` (`.claude/policies/runtime/<x>.sh` -> three parents up).
///
/// The launcher execs the binary with argv[0] = `<repo>/.claude/policies/runtime/<x>.sh` (the launcher itself); a direct start of the
/// binary (`<repo>/.claude/rust/policy-selftest/target/<profile>/<bin>`) is resolved from the executable path.
pub fn repo_root() -> PathBuf {
    if let Some(a0) = std::env::args_os().next() {
        let p = PathBuf::from(&a0);
        if p.extension().is_some_and(|e| e == "sh") {
            let abs = if p.is_absolute() {
                p
            } else {
                std::env::current_dir().unwrap_or_default().join(p)
            };
            if let Some(r) = abs
                .parent()
                .and_then(|d| d.parent())
                .and_then(|d| d.parent())
                .and_then(|d| d.parent())
            {
                return std::fs::canonicalize(r).unwrap_or_else(|_| r.to_path_buf());
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
        let mut cur = exe.as_path();
        while let Some(parent) = cur.parent() {
            if parent.ends_with(".claude/rust") {
                if let Some(root) = parent.parent().and_then(|c| c.parent()) {
                    return root.to_path_buf();
                }
            }
            cur = parent;
        }
    }
    PathBuf::from(".")
}

/// Parse `argv` (without the program name) with `cmd`. Help is printed on stdout (`Err(0)`); a usage error is clap's
/// message on stderr (`Err(2)`).
pub fn parse(cmd: clap::Command, argv: &[String]) -> Result<clap::ArgMatches, i32> {
    let name = cmd.get_name().to_string();
    match cmd
        .try_get_matches_from(std::iter::once(name.as_str()).chain(argv.iter().map(String::as_str)))
    {
        Ok(m) => Ok(m),
        Err(e) if !e.use_stderr() => {
            print!("{}", e.render());
            Err(0)
        }
        Err(e) => {
            eprint!("{}", e.render());
            Err(2)
        }
    }
}

pub fn args() -> Vec<String> {
    std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}
