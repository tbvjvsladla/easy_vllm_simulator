//! The command line of `verify_distribution.sh`: a `clap` command with `--json-out PATH` (`--json-out=PATH`, the last
//! repeat wins), then `verify()`, the indented JSON on stdout, the optional `--json-out` copy and the exit code (0 PASS ·
//! 1 FAIL · 2 usage, clap's message on stderr). `-h` prints clap's help on stdout (exit 0).
use crate::checks::verify;
use clap::{Arg, Command};
use std::io::Write;
use std::path::{Path, PathBuf};

fn command() -> Command {
    Command::new("verify_distribution.sh")
        .about("Fail-closed acceptance of the self-contained distribution: one JSON report on stdout (exit 0 PASS, 1 FAIL, 2 usage)")
        .args_override_self(true)
        .arg(Arg::new("json_out").long("json-out").value_name("JSON_OUT").help("also write the report to this file"))
}

/// The repository root: the fourth ancestor of the launcher path `verify_distribution.sh` the launcher passes as argv[0]
/// (`exec -a`), else the ancestor of the native executable that holds `.claude/policies/runtime`.
pub fn repo_root(argv0: &str) -> PathBuf {
    let p = Path::new(argv0);
    if p.file_name()
        .map(|n| n == "verify_distribution.sh")
        .unwrap_or(false)
    {
        let abs = std::fs::canonicalize(p).unwrap_or_else(|_| {
            std::env::current_dir()
                .map(|d| d.join(p))
                .unwrap_or_else(|_| p.to_path_buf())
        });
        if let Some(r) = abs.ancestors().nth(4) {
            return r.to_path_buf();
        }
    }
    if let Ok(exe) = std::env::current_exe().and_then(std::fs::canonicalize) {
        for a in exe.ancestors() {
            if a.join(".claude/policies/runtime").is_dir() {
                return a.to_path_buf();
            }
        }
    }
    std::env::current_dir().unwrap_or_default()
}

pub fn main_with(argv: Vec<String>) -> i32 {
    let argv0 = argv
        .first()
        .cloned()
        .unwrap_or_else(|| "verify_distribution.sh".into());
    let args = argv.iter().skip(1).map(String::as_str);
    let matches = match command()
        .try_get_matches_from(std::iter::once("verify_distribution.sh").chain(args))
    {
        Ok(m) => m,
        Err(e) if !e.use_stderr() => {
            print!("{}", e.render());
            let _ = std::io::stdout().flush();
            return 0;
        }
        Err(e) => {
            eprint!("{}", e.render());
            return 2;
        }
    };
    let json_out = matches.get_one::<String>("json_out").cloned();
    let repo = repo_root(&argv0);
    let result = match verify(&repo) {
        Err(uncaught) => {
            eprintln!("verify_distribution: verify failed: {}", uncaught.0);
            return 1;
        }
        Ok(v) => v,
    };
    let text = agent_runtime_support::json::pretty(&result);
    println!("{text}");
    let _ = std::io::stdout().flush();
    if let Some(path) = json_out {
        if let Err(e) = std::fs::write(&path, format!("{text}\n")) {
            let pe = crate::pytext::os_error(&e, &path);
            eprintln!(
                "verify_distribution: cannot write --json-out: {}",
                pe.message
            );
            return 1;
        }
    }
    let pass = crate::get(&result, "verdict")
        .map(|v| matches!(v, crate::Value::String(s) if s == "PASS"))
        .unwrap_or(false);
    if pass {
        0
    } else {
        1
    }
}
