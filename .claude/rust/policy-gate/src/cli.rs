//! Command-line bodies of the two programs (argument parsing, help texts, exit handling).
//!
//! `completion_gate.sh` is a `clap` command with the subcommands `verify` (`--manifest`, `--repo-root`) and `authorize`
//! (`--manifest`, `--mode`, `--action`, `--repo-root`): `--opt value` and `--opt=value`, options in any order, the last of
//! a repeated option wins, no abbreviations. `-h` prints the help on stdout (exit 0); a usage error is the gate's
//! `CLI_USAGE_ERROR` envelope on stdout with exit 2. The help and message texts are clap's.

use std::path::{Path, PathBuf};

use clap::builder::PossibleValuesParser;
use clap::error::ErrorKind;
use clap::{Arg, Command};

use crate::completion_gate::{self as cg, Env, Schemas};

/// The program name clap shows; the repository is found from argv[0] ([`script_path`]), never from this.
const PROG: &str = "completion_gate.sh";

fn repo_root_arg() -> Arg {
    Arg::new("repo_root")
        .long("repo-root")
        .value_name("REPO_ROOT")
        .help("override repo root detection (bypasses .git lookup -- for hermetic tests)")
}

fn manifest_arg() -> Arg {
    Arg::new("manifest")
        .long("manifest")
        .value_name("MANIFEST")
        .required(true)
        .help("path to a work-manifest JSON file")
}

fn command() -> Command {
    Command::new(PROG)
        .about("manifest-driven 3-state completion gate (runtime-ready | evidence-complete | promotion-ready)")
        .after_help("exit codes: 0=success(promotion-eligible) 1=policy-block 2=invalid-input")
        .disable_help_subcommand(true)
        .subcommand_required(true)
        .args_override_self(true)
        .subcommand(
            Command::new("verify")
                .about("evaluate a work-manifest and print a completion-manifest JSON to stdout")
                .arg(manifest_arg())
                .arg(repo_root_arg()),
        )
        .subcommand(
            Command::new("authorize")
                .about("decide whether ONE side-effect action is authorized for a work-manifest")
                .arg(manifest_arg())
                .arg(
                    Arg::new("mode")
                        .long("mode")
                        .value_name("MODE")
                        .required(true)
                        .value_parser(PossibleValuesParser::new(["experimental", "promotion"])),
                )
                .arg(
                    Arg::new("action")
                        .long("action")
                        .value_name("ACTION")
                        .required(true)
                        .value_parser(PossibleValuesParser::new(cg::ALLOWED_ACTIONS)),
                )
                .arg(repo_root_arg()),
        )
}

/// The first paragraph of a clap error on one line, without its `error: ` prefix (the usage and the `--help` hint stay
/// out of the JSON message; the names of missing arguments, which clap puts on the following lines, stay in).
pub fn usage_message(e: &clap::Error) -> String {
    let rendered = e.render().to_string();
    let first = rendered.split("\n\n").next().unwrap_or_default();
    let words: Vec<&str> = first
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let line = words.join(" ");
    line.strip_prefix("error: ")
        .map(str::to_string)
        .unwrap_or(line)
}

/// `Path(__file__)` of the original script: argv[0] when the launcher set it (`exec -a .../completion_gate.sh`),
/// else the canonical location beside this crate's build output.
pub fn script_path(argv0: &str, script_name: &str) -> PathBuf {
    let p = Path::new(argv0);
    if p.file_name().is_some_and(|n| n == script_name) && p.is_absolute() {
        return cg::resolve_lenient(p);
    }
    if let Ok(exe) = std::env::current_exe().and_then(std::fs::canonicalize) {
        // <repo>/.claude/rust/policy-gate/target/release/<bin>
        let mut repo = exe.clone();
        for _ in 0..6 {
            repo.pop();
        }
        let candidate = repo.join(".claude/policies/runtime").join(script_name);
        if repo.join(".claude/rust/policy-gate").is_dir() {
            return candidate;
        }
    }
    cg::resolve_lenient(p)
}

/// Process outcome: stdout text, stderr text, exit code.
pub struct Outcome {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

fn fatal(text: String) -> Outcome {
    Outcome {
        stdout: String::new(),
        stderr: format!("{text}\n"),
        code: 1,
    }
}

/// The whole `completion_gate.py` command line.
pub fn completion_gate_main(argv: &[String]) -> Outcome {
    let argv0 = argv.first().cloned().unwrap_or_default();
    let env = Env {
        script: script_path(&argv0, "completion_gate.sh"),
        argv0: argv0.clone(),
    };
    let sch = match Schemas::load(&env) {
        Ok(s) => s,
        Err(e) => return fatal(format!("completion_gate: schema load failed: {e}")),
    };
    let args = &argv[argv.len().min(1)..];
    let finish = |r: Result<cg::Exit, String>| match r {
        Ok(e) => Outcome {
            stdout: e.stdout,
            stderr: String::new(),
            code: e.code,
        },
        Err(t) => fatal(format!("completion_gate: {t}")),
    };
    let matches = match command()
        .try_get_matches_from(std::iter::once(PROG).chain(args.iter().map(String::as_str)))
    {
        Ok(m) => m,
        Err(e) if !e.use_stderr() => {
            return Outcome {
                stdout: e.render().to_string(),
                stderr: String::new(),
                code: 0,
            }
        }
        Err(e) => {
            let msg = format!("invalid command-line invocation: {}", usage_message(&e));
            // An unknown argument is the verify-shaped envelope even under `authorize`; every other error after
            // `authorize` is the authorize-shaped one (checks/caller_contract.rs fixes both).
            let in_authorize = args
                .iter()
                .find(|a| !a.starts_with('-'))
                .is_some_and(|a| a == "authorize");
            if in_authorize && e.kind() != ErrorKind::UnknownArgument {
                return finish(cg::emit_with_schema(
                    with_defaults_auth(cg::authorize_bare_result(
                        None,
                        None,
                        "CLI_USAGE_ERROR",
                        &msg,
                    )),
                    2,
                    &sch.side_effect,
                ));
            }
            return finish(cg::emit_with_schema(
                cg::bare_result("CLI_USAGE_ERROR", &msg),
                2,
                &sch.completion,
            ));
        }
    };
    let (cmd, sub) = matches.subcommand().expect("clap requires a subcommand");
    let value = |id: &str| sub.get_one::<String>(id).map(String::as_str);
    let manifest = value("manifest").unwrap_or_default();
    let repo_root = value("repo_root");
    if cmd == "verify" {
        finish(cg::cmd_verify(&sch, &env, manifest, repo_root))
    } else {
        finish(cg::cmd_authorize(
            &sch,
            &env,
            value("mode").unwrap_or_default(),
            value("action").unwrap_or_default(),
            manifest,
            repo_root,
        ))
    }
}

fn with_defaults_auth(
    mut v: agent_runtime_support::serde_json::Value,
) -> agent_runtime_support::serde_json::Value {
    use agent_runtime_support::serde_json::{Map, Value};
    if let Value::Object(d) = &mut v {
        if !d.contains_key("messages") {
            d.insert("messages".to_string(), Value::Object(Map::new()));
        }
        if !d.contains_key("propagation_scope") {
            d.insert("propagation_scope".to_string(), Value::Null);
        }
    }
    v
}

/// Write an outcome and return its exit code.
pub fn finish_process(o: Outcome) -> i32 {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(o.stdout.as_bytes());
    let _ = out.flush();
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(o.stderr.as_bytes());
    o.code
}
