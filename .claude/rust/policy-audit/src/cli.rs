//! The `policy_registry.sh` command line, a `clap` command: `verify`, `check-removal --policy-id <ID>` (both with
//! `--registry`, `--schema`, `--claim-bindings`, `--repo-root`) and the program option `--self-test`. `--opt value` and
//! `--opt=value`, the last of a repeated option wins, no abbreviations. Every outcome but help is one stable JSON
//! envelope on stdout with the envelope's own exit code; a usage error is the `CLI_USAGE_ERROR` envelope with exit 2.
//! `-h`/`--help` print clap's help on stdout (exit 0).

use crate::pathutil;
use crate::registry::*;
use agent_runtime_support::json;
use agent_runtime_support::serde_json::{Map, Value};
use clap::{Arg, ArgAction, ArgMatches, Command};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const DOC: &str = include_str!("policy_registry_doc.txt");

/// The program name clap shows; the repository is found from argv[0] ([`repo_root_from`]), never from this.
const PROG: &str = "policy_registry.sh";

/// The repository root: the launcher execs this program with argv0 = `<repo>/.claude/policies/runtime/<script>`; a
/// direct start falls back to the executable's place in `<repo>/.claude/rust/policy-audit/target/<profile>/`.
pub fn repo_root_from(argv0: &str, script: &str) -> PathBuf {
    let p = Path::new(argv0);
    if p.file_name().is_some_and(|n| n == script) {
        let resolved = pathutil::resolve(p);
        if let Some(root) = resolved.ancestors().nth(4) {
            return root.to_path_buf();
        }
    }
    let exe = std::env::current_exe()
        .map(|e| pathutil::resolve(&e))
        .unwrap_or_default();
    exe.ancestors()
        .nth(6)
        .map(|x| x.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn input_args(cmd: Command) -> Command {
    cmd.arg(Arg::new("registry").long("registry").value_name("REGISTRY").help("registry document [default: <checkout>/.claude/policies/registry.yaml]"))
        .arg(Arg::new("schema").long("schema").value_name("SCHEMA").help("registry schema [default: <checkout>/.claude/schemas/policy-registry.schema.json]"))
        .arg(
            Arg::new("claim_bindings")
                .long("claim-bindings")
                .value_name("CLAIM_BINDINGS")
                .help("clause-to-predicate ledger [default: <repo-root>/.claude/policies/claim_bindings.json]"),
        )
        .arg(Arg::new("repo_root").long("repo-root").value_name("REPO_ROOT").help("repository the evidence paths are resolved in [default: <checkout>]"))
}

pub fn command() -> Command {
    Command::new(PROG)
        .about("validator/auditor for .claude/policies/registry.yaml")
        .long_about(DOC)
        .disable_help_subcommand(true)
        .args_override_self(true)
        .arg(Arg::new("self_test").long("self-test").action(ArgAction::SetTrue).help("run the built-in fixture self-test (before any subcommand)"))
        .subcommand(input_args(Command::new("verify").about("schema-shape, lifecycle, evidence and claim-binding check of the whole registry")))
        .subcommand(input_args(
            Command::new("check-removal")
                .about("whether one retired policy may be removed (the whole registry is verified first)")
                .arg(Arg::new("policy_id").long("policy-id").value_name("POLICY_ID").required(true).help("policy to judge")),
        ))
}

/// The first paragraph of a clap error on one line, without its `error: ` prefix (the usage and the `--help` hint stay
/// out of the envelope message). Same shape as policy-gate's `cli::usage_message`, which this package does not depend on.
pub fn usage_message(e: &clap::Error) -> String {
    let rendered = e.render().to_string();
    let first = rendered.split("\n\n").next().unwrap_or_default();
    let line = first
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    line.strip_prefix("error: ")
        .map(str::to_string)
        .unwrap_or(line)
}

fn usage_error(message: String) -> i32 {
    emit(&[Violation::new("CLI_USAGE_ERROR", message)], 2)
}

/// The stable envelope, indent 2, keys in this (sorted) order. Non-ASCII text is written as UTF-8.
pub fn envelope(violations: &[Violation], exit_code: i64) -> String {
    let mut d = Map::new();
    d.insert("exit_code".into(), Value::from(exit_code));
    d.insert(
        "schema_version".into(),
        Value::from(ENVELOPE_SCHEMA_VERSION),
    );
    d.insert("violation_count".into(), Value::from(violations.len()));
    d.insert(
        "violations".into(),
        Value::Array(violations.iter().map(|v| v.to_dict()).collect()),
    );
    json::pretty(&Value::Object(d))
}

fn emit(violations: &[Violation], exit_code: i64) -> i32 {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", envelope(violations, exit_code));
    let _ = out.flush();
    exit_code as i32
}

fn resolve_arg(v: Option<&str>) -> Option<PathBuf> {
    v.filter(|x| !x.is_empty())
        .map(|x| pathutil::resolve(Path::new(x)))
}

struct Inputs {
    repo_root: PathBuf,
    doc: Value,
    schema: Value,
    claim_bindings: Value,
}

fn load_inputs(sub: &ArgMatches, repo: &Path) -> Result<Inputs, i32> {
    let value = |id: &str| sub.get_one::<String>(id).map(String::as_str);
    let repo_root = resolve_arg(value("repo_root")).unwrap_or_else(|| repo.to_path_buf());
    let registry = resolve_arg(value("registry"))
        .unwrap_or_else(|| repo.join(".claude/policies/registry.yaml"));
    let schema = resolve_arg(value("schema"))
        .unwrap_or_else(|| repo.join(".claude/schemas/policy-registry.schema.json"));
    let cb =
        resolve_arg(value("claim_bindings")).unwrap_or_else(|| repo_root.join(CLAIM_BINDINGS_REL));
    let doc = safe_load_json_object(&registry, "REGISTRY").map_err(|e| emit(&[e], 2))?;
    let schema = safe_load_json_object(&schema, "SCHEMA").map_err(|e| emit(&[e], 2))?;
    let claim_bindings = safe_load_json_object(&cb, "CLAIM_BINDINGS").map_err(|e| emit(&[e], 2))?;
    Ok(Inputs {
        repo_root,
        doc,
        schema,
        claim_bindings,
    })
}

pub fn main_with(args: &[String], repo: &Path) -> i32 {
    let matches = match command()
        .try_get_matches_from(std::iter::once(PROG).chain(args.iter().map(String::as_str)))
    {
        Ok(m) => m,
        Err(e) if !e.use_stderr() => {
            let mut out = std::io::stdout().lock();
            let _ = write!(out, "{}", e.render());
            let _ = out.flush();
            return 0;
        }
        Err(e) => {
            return usage_error(format!(
                "invalid command-line invocation: {}",
                usage_message(&e)
            ))
        }
    };
    if matches.get_flag("self_test") {
        return crate::selftest::self_test(repo);
    }
    match matches.subcommand() {
        Some(("verify", sub)) => {
            let inp = match load_inputs(sub, repo) {
                Ok(i) => i,
                Err(code) => return code,
            };
            let shape = schema_violations(&inp.doc, &inp.schema);
            if !shape.is_empty() {
                return emit(&shape, 2);
            }
            let lifecycle = evaluate_lifecycle(&inp.doc, &inp.repo_root, Some(&inp.claim_bindings));
            let code = if lifecycle.is_empty() { 0 } else { 1 };
            emit(&lifecycle, code)
        }
        Some(("check-removal", sub)) => {
            let inp = match load_inputs(sub, repo) {
                Ok(i) => i,
                Err(code) => return code,
            };
            let pid = sub
                .get_one::<String>("policy_id")
                .map(String::as_str)
                .unwrap_or_default();
            let v = check_removal_full(
                &inp.doc,
                pid,
                &inp.schema,
                &inp.repo_root,
                &inp.claim_bindings,
            );
            if v.iter().any(|x| x.reason_code == "UNKNOWN_POLICY_ID") {
                return emit(&v, 2);
            }
            let code = if v.is_empty() { 0 } else { 1 };
            emit(&v, code)
        }
        _ => usage_error("no subcommand given -- expected 'verify' or 'check-removal'".to_string()),
    }
}
