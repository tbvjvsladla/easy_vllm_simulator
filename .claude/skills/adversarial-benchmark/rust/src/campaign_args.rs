//! The whole `campaign_init.py` command line, parsed the way CPython 3.12.3 `argparse` parses it.
//!
//! The parser of the original (`main`'s `ArgumentParser`, 109 actions) has only optionals: `-h/--help`, `store_true` flags,
//! `store` options (five with `choices`), `append` options and one `nargs="?"` option with `const="*"` (`--lifecycle`). Long-option
//! abbreviations are accepted (`allow_abbrev=True`), `--opt=value` is accepted, an option value may not look like an option, and
//! a word no option consumes is an unrecognized argument. Messages are argparse's own (`expected one argument`, `invalid choice`,
//! `ambiguous option`, `ignored explicit argument`, `unrecognized arguments`), printed after the usage block with status 2.
//!
//! The usage block is the first paragraph of the help text captured at argparse's default width (stdout not a terminal, COLUMNS
//! unset = 80 columns, `campaign_init_help::HELP`); another terminal width re-wraps argparse's text and that layout is not
//! reproduced (documented residual, the same one as the other ported parsers).

use crate::campaign_write::Args;
use agent_runtime_support::repr_text::exact::repr_str;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum K {
    Help,
    Flag,
    Value,
    Path,
    Append,
    AppendPath,
    /// `nargs="?"`, `const="*"`.
    Optional,
}

/// Every option string of the original parser in `add_argument` order (the order argparse lists ambiguous matches in).
pub type Table = [(&'static str, K, &'static [&'static str])];

pub const ACTIONS: [(&str, K, &[&str]); 135] = [
    ("-h", K::Help, &[]),
    ("--help", K::Help, &[]),
    ("--active", K::Flag, &[]),
    ("--derive", K::Value, &[]),
    ("--cell", K::Value, &[]),
    ("--sweep", K::Value, &[]),
    ("--context", K::Value, &[]),
    ("--campaign-id", K::Value, &[]),
    ("--verify-purge-gate", K::Value, &[]),
    ("--close", K::Value, &[]),
    ("--residue-scan", K::Flag, &[]),
    ("--init", K::Value, &[]),
    ("--plan-ref", K::Value, &[]),
    ("--purge-previous", K::Append, &[]),
    ("--from-slice", K::Path, &[]),
    ("--ground", K::Flag, &[]),
    ("--terms", K::Value, &[]),
    ("--no-warm-start", K::Flag, &[]),
    ("--grounding-check", K::Flag, &[]),
    ("--lockset-precheck", K::Flag, &[]),
    ("--escalation-summary", K::Flag, &[]),
    ("--warm-start-library", K::Flag, &[]),
    ("--backfill-from-docs", K::Flag, &[]),
    ("--assigned-cells", K::Value, &[]),
    ("--emit-slice", K::Value, &[]),
    ("--out", K::Path, &[]),
    ("--import-sub", K::Path, &[]),
    ("--write-brief", K::Flag, &[]),
    ("--apply", K::Flag, &[]),
    ("--selftest", K::Flag, &[]),
    ("--suspend-current", K::Flag, &[]),
    ("--derived-from", K::Value, &[]),
    ("--preempt", K::Flag, &[]),
    ("--release", K::Append, &[]),
    ("--dispose", K::Append, &[]),
    ("--target-topology", K::Value, &["single", "multi"]),
    ("--reason", K::Value, &[]),
    ("--suspend", K::Value, &[]),
    ("--resume-campaign", K::Value, &[]),
    ("--accept-drift", K::Flag, &[]),
    ("--abandon", K::Value, &[]),
    ("--summary-testlog", K::Value, &[]),
    ("--answer-query", K::Value, &[]),
    ("--query-decision", K::Value, &["keep"]),
    ("--sub-echo", K::Value, &[]),
    ("--echo-rev", K::Value, &[]),
    (
        "--control",
        K::Value,
        &["suspend", "resume", "close", "abandon", "reslice"],
    ),
    ("--sub-unconverged-accept", K::Value, &[]),
    ("--lifecycle", K::Optional, &[]),
    ("--phase-set", K::Value, &[]),
    ("--node", K::Value, &[]),
    ("--state", K::Value, &[]),
    ("--proof-predicate", K::Value, &[]),
    ("--proof-ok", K::Flag, &[]),
    ("--proof-source", K::Value, &[]),
    ("--started-utc", K::Value, &[]),
    ("--ended-utc", K::Value, &[]),
    ("--cell-set", K::Value, &[]),
    ("--cell-materialize", K::Value, &[]),
    ("--set", K::Append, &[]),
    ("--outcome", K::Value, &[]),
    ("--version", K::Value, &[]),
    ("--model", K::Value, &[]),
    ("--measurement-decode-tps", K::Value, &[]),
    ("--measurement-source", K::Value, &[]),
    ("--sweep-state", K::Path, &[]),
    ("--escalation-add", K::Flag, &[]),
    ("--symptom", K::Append, &[]),
    ("--events", K::AppendPath, &[]),
    ("--window-start-utc", K::Value, &[]),
    ("--window-end-utc", K::Value, &[]),
    ("--image-digest", K::Value, &[]),
    ("--image-tag", K::Value, &[]),
    ("--authored-by", K::Value, &[]),
    ("--void-reason", K::Value, &[]),
    ("--void-reason-source", K::Value, &[]),
    ("--lite-raw", K::Path, &[]),
    ("--reentry-decide", K::Value, &[]),
    ("--decision", K::Value, &["approve", "decline"]),
    ("--route", K::Value, &["explorer", "upstream"]),
    ("--axis-citation", K::Value, &[]),
    ("--next-intent", K::Value, &[]),
    ("--evidence-add", K::Flag, &[]),
    ("--kind", K::Value, &[]),
    ("--path", K::Value, &[]),
    ("--unfreeze", K::Flag, &[]),
    ("--evidence-untag", K::Flag, &[]),
    ("--untag-reason", K::Value, &[]),
    ("--evidence-relocate", K::Flag, &[]),
    ("--to", K::Value, &[]),
    ("--relocate-reason", K::Value, &[]),
    ("--correct-reference", K::Flag, &[]),
    ("--evidence-prune-stubs", K::Flag, &[]),
    ("--freeze-evidence", K::Flag, &[]),
    ("--assign-set", K::Value, &[]),
    ("--assign-cells", K::Value, &[]),
    ("--assign-reason", K::Value, &[]),
    ("--assign-evidence", K::Value, &[]),
    ("--assign-approved-by", K::Value, &[]),
    ("--slice-update", K::Path, &[]),
    ("--revise", K::Flag, &[]),
    ("--revise-set", K::Append, &[]),
    ("--revise-reason", K::Value, &[]),
    ("--revise-evidence", K::Value, &[]),
    ("--revise-approved-by", K::Value, &[]),
    ("--hint-approve", K::Flag, &[]),
    ("--cells", K::Value, &[]),
    ("--approved-by", K::Value, &[]),
    ("--source", K::Value, &[]),
    ("--utc", K::Value, &[]),
    ("--resume-brief", K::Flag, &[]),
    ("--identity", K::Value, &[]),
    (
        "--identity-op",
        K::Value,
        &[
            "show",
            "dispatch",
            "receipt",
            "result",
            "report",
            "reject-axis",
            "checkpoint",
            "resume",
            "invalidate",
            "heartbeat",
            "blocked",
        ],
    ),
    ("--dispatch-kind", K::Value, &["initial", "rotation", "approval"]),
    ("--receipt-inputs", K::Value, &[]),
    ("--receipt-serve", K::Value, &[]),
    ("--receipt-harness", K::Append, &[]),
    ("--receipt-key", K::Value, &[]),
    ("--result", K::Value, &["PASS", "FAIL"]),
    ("--failure-class", K::Value, &[]),
    ("--attempt", K::Value, &[]),
    ("--dispatch", K::Value, &[]),
    ("--axis", K::Value, &[]),
    ("--direction", K::Value, &["up", "down"]),
    ("--stop-reason", K::Value, &[]),
    ("--best-so-far", K::Value, &[]),
    ("--declared-input", K::Value, &[]),
    ("--digest", K::Value, &[]),
    ("--migrate", K::Flag, &[]),
    ("--concurrent-set", K::Value, &[]),
    ("--concurrent-decl", K::Value, &[]),
    ("--concurrent-node", K::Value, &[]),
    ("--concurrent-reason", K::Value, &[]),
    ("--concurrent-evidence", K::Value, &[]),
    ("--concurrent-approved-by", K::Value, &[]),
];

pub const PROG: &str = "campaign_init.sh";

/// `parser.format_usage()`: the first paragraph of the captured help.
pub fn usage() -> &'static str {
    let help = crate::campaign_init_help::HELP;
    match help.find("\n\n") {
        Some(at) => &help[..=at],
        None => help,
    }
}

/// How the command line ended.
pub enum Parsed {
    Args(Args),
    /// `-h`/`--help` was reached: print the help, status 0.
    Help,
    /// `parser.error(message)`: usage + `campaign_init.py: error: MESSAGE`, status 2.
    Error(String),
}

fn repr(text: &str) -> String {
    repr_str(text)
}

/// `_negative_number_matcher` = `^-\d+$|^-\d*\.\d+$`.
fn is_negative_number(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('-') else {
        return false;
    };
    let digits = |t: &str| t.chars().all(|c| c.is_ascii_digit());
    if !rest.is_empty() && digits(rest) {
        return true;
    }
    match rest.split_once('.') {
        Some((a, b)) => digits(a) && !b.is_empty() && digits(b),
        None => false,
    }
}

enum Class {
    /// An argument (`A`).
    Arg,
    /// An option: (action index or `None` for an unknown option, explicit argument).
    Opt(Option<usize>, Option<OsString>),
}

/// `_parse_optional` (3.12.3).
fn classify(table: &Table, word: &OsStr) -> Result<Class, String> {
    let Some(s) = word.to_str() else {
        let bytes = word.as_bytes();
        if let Some(at) = bytes.iter().position(|&byte| byte == b'=') {
            let (flag, value) = bytes.split_at(at);
            if let Class::Opt(Some(index), None) = classify(table, OsStr::from_bytes(flag))? {
                return Ok(Class::Opt(
                    Some(index),
                    Some(OsStr::from_bytes(&value[1..]).to_owned()),
                ));
            }
        }
        return if bytes.starts_with(b"-") && !bytes.contains(&b' ') {
            Ok(Class::Opt(None, None))
        } else {
            Ok(Class::Arg)
        };
    };
    if s.is_empty() || !s.starts_with('-') {
        return Ok(Class::Arg);
    }
    if let Some(i) = table.iter().position(|a| a.0 == s) {
        return Ok(Class::Opt(Some(i), None));
    }
    if s.chars().count() == 1 {
        return Ok(Class::Arg);
    }
    if let Some((o, v)) = s.split_once('=') {
        if let Some(i) = table.iter().position(|a| a.0 == o) {
            return Ok(Class::Opt(Some(i), Some(v.into())));
        }
    }
    let mut matches: Vec<(usize, Option<OsString>)> = Vec::new();
    if s.starts_with("--") {
        let (prefix, explicit) = match s.split_once('=') {
            Some((p, v)) => (p, Some(v.into())),
            None => (s, None),
        };
        for (i, a) in table.iter().enumerate() {
            if a.0.starts_with(prefix) {
                matches.push((i, explicit.clone()));
            }
        }
    } else {
        let short: String = s.chars().take(2).collect();
        let short_explicit: String = s.chars().skip(2).collect();
        for (i, a) in table.iter().enumerate() {
            if a.0 == short {
                matches.push((i, Some(OsString::from(&short_explicit))));
            } else if a.0.starts_with(s) {
                matches.push((i, None));
            }
        }
    }
    if matches.len() > 1 {
        let names: Vec<&str> = matches.iter().map(|m| table[m.0].0).collect();
        return Err(format!(
            "ambiguous option: {} could match {}",
            s,
            names.join(", ")
        ));
    }
    if let Some((i, e)) = matches.pop() {
        return Ok(Class::Opt(Some(i), e));
    }
    if is_negative_number(s) || s.contains(' ') {
        return Ok(Class::Arg);
    }
    Ok(Class::Opt(None, None))
}

/// `argument NAME`: argparse names an optional by its option strings joined with `/`.
fn name(table: &Table, i: usize) -> String {
    match table[i].1 {
        K::Help => "-h/--help".to_string(),
        _ => table[i].0.to_string(),
    }
}

/// `parser.parse_args(argv)` of the original.
pub fn parse(argv: &[String]) -> Parsed {
    let argv: Vec<_> = argv.iter().map(OsString::from).collect();
    parse_os(&argv)
}

pub fn parse_os(argv: &[OsString]) -> Parsed {
    match parse_table(&ACTIONS, argv) {
        Ok(Some(namespace)) => Parsed::Args(Args::from_native(namespace)),
        Ok(None) => Parsed::Help,
        Err(message) => Parsed::Error(message),
    }
}

/// The validated text options and the options that name filesystem paths.
#[derive(Default)]
pub struct Namespace {
    pub(crate) values: BTreeMap<&'static str, Vec<String>>,
    pub(crate) paths: BTreeMap<&'static str, Vec<PathBuf>>,
}

impl Namespace {
    pub fn flag(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.values
            .get(name)
            .and_then(|values| values.last())
            .map(String::as_str)
    }

    pub fn path(&self, name: &str) -> Option<&std::path::Path> {
        self.paths
            .get(name)
            .and_then(|paths| paths.last())
            .map(PathBuf::as_path)
    }
}

/// `parse_args` of a parser made only of the optionals in `table` (each action one option string, `-h`/`--help` as two rows):
/// `Ok(Some(namespace))` (a flag holds one empty value, an option given twice keeps the last, an append option every value),
/// `Ok(None)` when the help action was reached, `Err(message)` for `parser.error(message)`.
pub fn parse_table(table: &'static Table, argv: &[OsString]) -> Result<Option<Namespace>, String> {
    let mut namespace = Namespace::default();
    let mut extras: Vec<String> = Vec::new();
    let mut dashdash = false;
    let mut at = 0;
    let show_word = |word: &OsStr, index: usize| {
        word.to_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("argument {} is not valid UTF-8", index + 1))
    };
    while at < argv.len() {
        let word = &argv[at];
        if dashdash {
            extras.push(show_word(word, at)?);
            at += 1;
            continue;
        }
        if word == "--" {
            dashdash = true;
            extras.push(show_word(word, at)?);
            at += 1;
            continue;
        }
        let long_option = word.as_bytes().starts_with(b"--");
        let class = classify(table, word)?;
        let (index, explicit) = match class {
            Class::Arg | Class::Opt(None, _) => {
                extras.push(show_word(word, at)?);
                at += 1;
                continue;
            }
            Class::Opt(Some(i), e) => (i, e),
        };
        let (_, kind, choices) = table[index];
        let next_is_arg = |at: usize| match argv.get(at + 1) {
            None => false,
            Some(nx) if nx == "--" => false,
            Some(nx) => matches!(classify(table, nx), Ok(Class::Arg)),
        };
        let value: Option<OsString> = match kind {
            // `-hX` (a single-dash help with attached characters): CPython 3.12.3 runs the help.
            K::Help if !long_option => return Ok(None),
            K::Help | K::Flag => {
                if let Some(e) = explicit {
                    if !e.is_empty() || long_option {
                        return Err(format!(
                            "argument {}: ignored explicit argument {}",
                            name(table, index),
                            repr(&show_word(&e, at)?)
                        ));
                    }
                }
                at += 1;
                None
            }
            K::Value | K::Path | K::Append | K::AppendPath => {
                if let Some(e) = explicit {
                    at += 1;
                    Some(e)
                } else if next_is_arg(at) {
                    let v = argv[at + 1].clone();
                    at += 2;
                    Some(v)
                } else {
                    return Err(format!(
                        "argument {}: expected one argument",
                        name(table, index)
                    ));
                }
            }
            K::Optional => {
                if let Some(e) = explicit {
                    at += 1;
                    Some(e)
                } else if next_is_arg(at) {
                    let v = argv[at + 1].clone();
                    at += 2;
                    Some(v)
                } else {
                    at += 1;
                    Some("*".into())
                }
            }
        };
        if matches!(kind, K::Path | K::AppendPath) {
            let path = PathBuf::from(value.expect("path argument"));
            if kind == K::Path {
                namespace.paths.insert(table[index].0, vec![path]);
            } else {
                namespace
                    .paths
                    .entry(table[index].0)
                    .or_default()
                    .push(path);
            }
            continue;
        }
        let value = value
            .map(|value| {
                value
                    .into_string()
                    .map_err(|_| format!("argument {} is not valid UTF-8", name(table, index)))
            })
            .transpose()?;
        if let Some(v) = &value {
            if !choices.is_empty() && !choices.contains(&v.as_str()) {
                let listed: Vec<String> = choices.iter().map(|c| repr(c)).collect();
                return Err(format!(
                    "argument {}: invalid choice: {} (choose from {})",
                    name(table, index),
                    repr(v),
                    listed.join(", ")
                ));
            }
        }
        match kind {
            K::Help => return Ok(None),
            K::Flag => {
                namespace.values.insert(table[index].0, vec![String::new()]);
            }
            K::Value | K::Optional => {
                namespace
                    .values
                    .insert(table[index].0, vec![value.unwrap_or_default()]);
            }
            K::Append => namespace
                .values
                .entry(table[index].0)
                .or_default()
                .push(value.unwrap_or_default()),
            K::Path | K::AppendPath => unreachable!("path options were handled above"),
        }
    }
    if !extras.is_empty() {
        return Err(format!("unrecognized arguments: {}", extras.join(" ")));
    }
    Ok(Some(namespace))
}
