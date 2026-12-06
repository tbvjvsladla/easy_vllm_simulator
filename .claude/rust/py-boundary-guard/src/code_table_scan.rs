//! code_table_scan — 종료 코드·판정·상태값의 뜻은 `.claude/rules/codes.tsv` 하나가 정본이다(h30 · 지침
//! `.claude/rules/codes.md`).
//!
//! Tracked `.rs`, shell, `.ts` and `.json` sources (this checker's planted fixtures `checks/data/code_table/`
//! excepted): every literal exit code resolves through its executable to a table row or a global row, every
//! verdict/status value bound to a key of the closed key list (and every string enum of a tracked `*.schema.json`
//! under such a key) is a row of its owner, and the counts nobody judges by value (dynamic exits, excluded test and
//! frozen data planes, negative inputs) match `code_table_allowlist.tsv` exactly. A new clash-pending row and a new
//! or grown allowlist count need an approval ref against the committed (`HEAD`) table and allowlist. The marker lines
//! of `types.md` §3 and consumers.md 「종료 코드」 and the `exit:` expressions of consumers.tsv are checked too.
//!
//! Usage:
//!   code_table_scan check [--repo DIR] [--table FILE] [--allowlist FILE]
//!   code_table_scan --self-test
//!
//! exit: 0 pass · 1 a finding, or a `--self-test` mismatch · 2 usage or input error (fail-closed): the table, the
//! allowlist, the exec map or reason_families.tsv cannot be read or has a malformed row, `git ls-files` fails, a
//! tracked path is not UTF-8, a tracked source cannot be read or tokenized, or a schema is not JSON.

mod code_table;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use code_table::{
    SourceFile, CONSUMERS_MD, CONSUMERS_TSV, DEFAULT_ALLOWLIST, DEFAULT_TABLE, EXEC_MAP,
    REASON_FAMILIES, TYPES_MD,
};

const USAGE: &str = "Usage: code_table_scan check [--repo DIR] [--table FILE] [--allowlist FILE]\n\
     \x20      code_table_scan --self-test\n\
     \x20 tracked .rs, shell, .ts and .json sources: exit codes and verdict/status values against --table\n\
     \x20 (default .claude/rules/codes.tsv) and counts against --allowlist\n\
     \x20 (default .claude/rust/py-boundary-guard/code_table_allowlist.tsv)";

const GITLINK_MODE: &str = "160000";
const SYMLINK_MODE: &str = "120000";

fn git(repo: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|e| format!("git spawn failed: {e}"))
}

fn tracked_regular_files(repo: &Path) -> Result<Vec<String>, String> {
    let out = git(repo, &["ls-files", "-s", "-z"])?;
    if !out.status.success() {
        return Err(format!(
            "git ls-files failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let mut files = Vec::new();
    for entry in out.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let entry = std::str::from_utf8(entry).map_err(|_| {
            format!(
                "a tracked path is not UTF-8: {}",
                String::from_utf8_lossy(entry)
            )
        })?;
        let Some((stage, path)) = entry.split_once('\t') else {
            return Err(format!("git ls-files -s: unexpected entry {entry:?}"));
        };
        let mode = stage.split(' ').next().unwrap_or_default();
        if mode != GITLINK_MODE && mode != SYMLINK_MODE {
            files.push(path.to_string());
        }
    }
    files.dedup();
    Ok(files)
}

/// The committed text of a repo path (`None` = no commit or no such path at `HEAD`).
fn committed(repo: &Path, rel: &str) -> Option<String> {
    let out = git(repo, &["show", &format!("HEAD:{rel}")]).ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

fn check(repo: &Path, table: Option<PathBuf>, allowlist: Option<PathBuf>) -> Result<bool, String> {
    let table_text = read(&table.unwrap_or_else(|| repo.join(DEFAULT_TABLE)))?;
    let allow_text = read(&allowlist.unwrap_or_else(|| repo.join(DEFAULT_ALLOWLIST)))?;
    let families = read(&repo.join(REASON_FAMILIES))?;
    let exec_map = read(&repo.join(EXEC_MAP))?;
    let files = tracked_regular_files(repo)?;
    let tracked: BTreeSet<String> = files.iter().cloned().collect();
    let mut sources = Vec::new();
    let mut cargo = Vec::new();
    let mut deleted = 0;
    for rel in &files {
        if code_table::in_own_fixtures(rel) {
            continue;
        }
        let path = repo.join(rel);
        let name = rel.rsplit('/').next().unwrap_or(rel);
        let is_cargo = name == "Cargo.toml";
        let may_have_shebang = !name.chars().skip(1).any(|c| c == '.');
        if !is_cargo && code_table::sites::surface_by_name(rel).is_none() && !may_have_shebang {
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                deleted += 1;
                continue;
            }
            other => other.map_err(|e| format!("cannot read tracked file {rel}: {e}"))?,
        };
        if is_cargo {
            cargo.push((rel.clone(), String::from_utf8_lossy(&bytes).into_owned()));
            continue;
        }
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(128)]).into_owned();
        let Some(surface) = code_table::surface_of(rel, &head) else {
            continue;
        };
        let text = match surface {
            code_table::sites::Surface::Rust => {
                String::from_utf8(bytes).map_err(|_| format!("{rel}: not UTF-8"))?
            }
            _ => String::from_utf8_lossy(&bytes).into_owned(),
        };
        sources.push(SourceFile {
            path: rel.clone(),
            surface,
            text,
        });
    }
    if sources.is_empty() {
        return Err(format!("no tracked source to scan in {}", repo.display()));
    }
    let mut docs = BTreeMap::new();
    for rel in [TYPES_MD, CONSUMERS_MD, CONSUMERS_TSV] {
        if let Ok(text) = std::fs::read_to_string(repo.join(rel)) {
            docs.insert(rel.to_string(), text);
        }
    }
    let base_table = committed(repo, DEFAULT_TABLE);
    let base_allow = committed(repo, DEFAULT_ALLOWLIST);
    let inputs = code_table::Inputs {
        sources: &sources,
        cargo: &cargo,
        tracked: &tracked,
        table: &table_text,
        base_table: base_table.as_deref(),
        families: &families,
        allowlist: &allow_text,
        base_allowlist: base_allow.as_deref(),
        exec_map: &exec_map,
        docs: &docs,
    };
    let (findings, tally) = code_table::judge(&inputs)?;
    let coverage = format!(
        "{} sources · exits {} literal, {} dynamic, {} excluded · values {} judged, {} excluded · {} table rows ({} clash-pending) · {} allowlist rows · {deleted} deleted from the work tree",
        sources.len(), tally.exit_literal, tally.exit_dynamic, tally.exit_excluded, tally.values, tally.values_excluded, tally.rows, tally.clash_pending, tally.allow_rows
    );
    if findings.is_empty() {
        println!("[code_table_scan] PASS {coverage}");
        return Ok(true);
    }
    for f in &findings {
        println!("{} {}", f.tag, f.text);
    }
    eprintln!("[code_table_scan] FAIL {} finding(s) · {coverage}. 뜻의 정본은 .claude/rules/codes.tsv 다 — 값은 표를 따르고, 늘리는 행은 승인 ref 와 함께.", findings.len());
    Ok(false)
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut it = argv.iter();
    match it.next().map(String::as_str) {
        Some("check") => {}
        Some("--help") | Some("-h") if argv.len() == 1 => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Some("--self-test") if argv.len() == 1 => {
            return match code_table::selftest::run() {
                Ok(lines) => {
                    for line in &lines {
                        println!("{line}");
                    }
                    println!("[code_table_scan] --self-test PASS {} cases", lines.len());
                    ExitCode::SUCCESS
                }
                Err(failures) => {
                    for failure in failures {
                        println!("SELF-TEST-MISMATCH {failure}");
                    }
                    eprintln!("[code_table_scan] --self-test FAIL");
                    ExitCode::from(1)
                }
            };
        }
        other => {
            let what = other.map_or("missing command".to_string(), |o| {
                format!("unknown command or argument: {o}")
            });
            eprintln!("[code_table_scan] {what}\n{USAGE}");
            return ExitCode::from(2);
        }
    }
    let (mut repo, mut table, mut allowlist) = (PathBuf::from("."), None, None);
    while let Some(a) = it.next() {
        match (a.as_str(), it.next()) {
            ("--repo", Some(v)) => repo = PathBuf::from(v),
            ("--table", Some(v)) => table = Some(PathBuf::from(v)),
            ("--allowlist", Some(v)) => allowlist = Some(PathBuf::from(v)),
            _ => {
                eprintln!("[code_table_scan] bad argument: {a}\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    match check(&repo, table, allowlist) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("[code_table_scan] ERROR {e}");
            ExitCode::from(2)
        }
    }
}
