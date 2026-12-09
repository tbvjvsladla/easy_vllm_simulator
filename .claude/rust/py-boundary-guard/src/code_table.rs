//! The exit codes and the verdict/status values of tracked harness sources, against the code table
//! `.claude/rules/codes.tsv` (the one source of their meaning, guide `.claude/rules/codes.md`, h30).
//!
//! The table holds `scope kind field value meaning status owner_cell evidence approval_ref` rows; the allowlist
//! `code_table_allowlist.tsv` holds the per-file counts nobody judges by value (dynamic exits, excluded test and frozen
//! data planes, negative inputs); `code_table_exec_map.tsv` binds a library source to the executable its exits leave
//! through. `judge` turns those and the sites of `sites` into findings; an empty list is a pass.

pub mod selftest;
pub mod sites;

use std::collections::{BTreeMap, BTreeSet};

use sites::{ExitSite, ExitValue, Surface, ValueSite};

pub const DEFAULT_TABLE: &str = ".claude/rules/codes.tsv";
pub const REASON_FAMILIES: &str = ".claude/rules/reason_families.tsv";
pub const DEFAULT_ALLOWLIST: &str = ".claude/rust/py-boundary-guard/code_table_allowlist.tsv";
pub const EXEC_MAP: &str = ".claude/rust/py-boundary-guard/code_table_exec_map.tsv";
/// This checker's planted fixtures (read by `--self-test`, never scanned).
pub const OWN_FIXTURES: &str = ".claude/rust/py-boundary-guard/checks/data/code_table/";
pub const CONSUMERS_TSV: &str = ".claude/rust/runtime-support/contract/consumers.tsv";
pub const CONSUMERS_MD: &str = ".claude/rust/runtime-support/contract/consumers.md";
pub const TYPES_MD: &str = ".claude/rust/runtime-support/contract/types.md";

/// The one line a document keeps where it used to state code meanings.
pub const MARKER: &str =
    "> 종료 코드·판정·상태값의 뜻은 `.claude/rules/codes.tsv`(지침 `.claude/rules/codes.md`)가 유일한 정본이다. 이 절은 뜻을 적지 않는다.";
pub const MARKED_SECTIONS: [(&str, &str); 2] = [
    (TYPES_MD, "## 3. 오류와 종료 코드"),
    (CONSUMERS_MD, "## 종료 코드"),
];
pub const X1_HEADING: &str = "## A2A 와이어 형식";
/// An x1 row cites one of these: the A2A wire table of consumers.md or the sub task report schema.
pub const X1_LOCATIONS: [&str; 2] = ["consumers.md「A2A 와이어 형식」", "task-report.schema.json"];
pub const X1_CELL: &str = "x1-sync-common";
pub const APPROVAL_PREFIX: &str = "evs-rust-261122:h";

pub const TABLE_HEADER: &str =
    "scope\tkind\tfield\tvalue\tmeaning\tstatus\towner_cell\tevidence\tapproval_ref";
pub const ALLOW_HEADER: &str = "path\tform\tcount\treason";
pub const MAP_HEADER: &str = "path\ttarget\treason";
pub const FAMILY_HEADER: &str = "family\texample_codes\tcount\temitted_as\tstatus\tconflict";
pub const STATUSES: [&str; 3] = ["fixed", "clash-pending", "retired"];
pub const KINDS: [&str; 3] = ["exit", "verdict", "status"];
pub const EXIT_SCOPES: [&str; 5] = ["global", "exec", "library", "predicate", "launcher"];
pub const FAMILY_STATUSES: [&str; 6] = [
    "deny",
    "info",
    "fail",
    "input-error",
    "mixed",
    "undetermined",
];
/// Words a consumers.tsv `exit:` expression may use besides codes (their meaning is in codes.md).
pub const CONSUMER_WORDS: [&str; 4] = ["nonzero", "other", "ignored", "passthrough"];
pub const ALLOW_FORMS: [&str; 3] = ["exit-dynamic", "exit-exclude", "value-exclude"];
pub const VALUE_FORM_PREFIX: &str = "value:";

/// The keys whose string values are verdict/status values (closed list, codes.md 「잡는 키」).
pub const KEYS: [&str; 22] = [
    "verdict",
    "status",
    "state",
    "result",
    "outcome",
    "lite_verdict",
    "inference_verdict",
    "cell_outcome",
    "budget_outcome",
    "end_reason",
    "control_status",
    "sweep_status",
    "lite_raw_status",
    "authorization_state",
    "ingest_status",
    "declared_state",
    "rubric_authority",
    "cell_grade",
    "benchmark_mode",
    "grade",
    "stop_reason",
    "report_status",
];

#[derive(Clone, Debug)]
pub struct Row {
    pub line: usize,
    pub scope: String,
    pub kind: String,
    pub field: String,
    pub value: String,
    pub status: String,
    pub owner_cell: String,
    pub evidence: String,
    pub approval_ref: String,
    pub empty_cell: bool,
}

impl Row {
    fn key(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}",
            self.scope, self.kind, self.field, self.value
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub tag: &'static str,
    pub text: String,
}

fn finding(tag: &'static str, text: String) -> Finding {
    Finding { tag, text }
}

fn data_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines()
        .enumerate()
        .map(|(no, raw)| (no + 1, raw.trim_end_matches('\r')))
        .filter(|(_, line)| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
}

/// The rows after the header line. A wrong header or column count is an input error (`Err`).
pub fn parse_table(text: &str, name: &str) -> Result<Vec<Row>, String> {
    let mut lines = data_lines(text);
    match lines.next() {
        Some((_, header)) if header == TABLE_HEADER => {}
        _ => {
            return Err(format!(
                "{name}: the first row must be the header {TABLE_HEADER:?}"
            ))
        }
    }
    let mut rows = Vec::new();
    for (no, line) in lines {
        let cells: Vec<&str> = line.split('\t').collect();
        let [scope, kind, field, value, _meaning, status, owner_cell, evidence, approval_ref] =
            cells[..]
        else {
            return Err(format!(
                "{name} line {no}: expected 9 tab-separated cells, got {}",
                cells.len()
            ));
        };
        let own = |s: &str| s.to_string();
        rows.push(Row {
            line: no,
            scope: own(scope),
            kind: own(kind),
            field: own(field),
            value: own(value),
            status: own(status),
            owner_cell: own(owner_cell),
            evidence: own(evidence),
            approval_ref: own(approval_ref),
            empty_cell: cells.iter().any(|c| c.trim().is_empty()),
        });
    }
    Ok(rows)
}

pub fn is_approval_ref(text: &str) -> bool {
    text.strip_prefix(APPROVAL_PREFIX)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The refs a free-text reason carries.
fn has_approval_ref(text: &str) -> bool {
    text.match_indices(APPROVAL_PREFIX).any(|(p, _)| {
        let digits: String = text[p + APPROVAL_PREFIX.len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        !digits.is_empty()
    })
}

fn exit_value_ok(value: &str) -> bool {
    value == "128+N" || value.parse::<u8>().is_ok_and(|n| n.to_string() == value)
}

/// Format rules of the table (codes.md 「표 형식」).
pub fn table_findings(rows: &[Row], consumers_md: Option<&str>) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut keys: BTreeMap<String, usize> = BTreeMap::new();
    let mut value_keys: BTreeMap<String, usize> = BTreeMap::new();
    let x1_section =
        consumers_md.is_none_or(|text| text.lines().any(|l| l.starts_with(X1_HEADING)));
    for row in rows {
        let at = |what: String| {
            finding(
                "TABLE-FORMAT",
                format!("codes.tsv line {}: {what}", row.line),
            )
        };
        if row.empty_cell {
            out.push(at("an empty cell (write `-`)".to_string()));
            continue;
        }
        if !STATUSES.contains(&row.status.as_str()) {
            out.push(at(format!(
                "status {:?} is not one of {STATUSES:?}",
                row.status
            )));
        }
        if !KINDS.contains(&row.kind.as_str()) {
            out.push(at(format!("kind {:?} is not one of {KINDS:?}", row.kind)));
        } else if row.kind == "exit" {
            if !EXIT_SCOPES.contains(&row.scope.as_str()) {
                out.push(at(format!(
                    "exit scope {:?} is not one of {EXIT_SCOPES:?}",
                    row.scope
                )));
            }
            if !exit_value_ok(&row.value) {
                out.push(at(format!(
                    "exit value {:?} is not 0..=255 or 128+N",
                    row.value
                )));
            }
        } else {
            if EXIT_SCOPES.contains(&row.scope.as_str()) || row.scope.contains(' ') {
                out.push(at(format!(
                    "{} scope {:?} must be an owner or schema:<path>",
                    row.kind, row.scope
                )));
            }
            if let Some(first) = value_keys.insert(
                format!("{}\t{}\t{}", row.scope, row.field, row.value),
                row.line,
            ) {
                out.push(at(format!(
                    "value {:?} of {}/{} is already a row at line {first}",
                    row.value, row.scope, row.field
                )));
            }
        }
        if let Some(first) = keys.insert(row.key(), row.line) {
            out.push(at(format!(
                "duplicate key (first at line {first}): {}",
                row.key().replace('\t', " · ")
            )));
        }
        if row.status == "clash-pending" && row.owner_cell == "-" {
            out.push(at("a clash-pending row names no owner cell".to_string()));
        }
        if row.owner_cell == X1_CELL {
            if !X1_LOCATIONS.iter().any(|l| row.evidence.contains(l)) {
                out.push(at(format!(
                    "an x1 row must cite {X1_LOCATIONS:?} in its evidence"
                )));
            } else if !x1_section && row.evidence.contains(X1_LOCATIONS[0]) {
                out.push(at(format!(
                    "consumers.md has no {X1_HEADING:?} section to cite"
                )));
            }
        }
        if row.approval_ref != "-" && !is_approval_ref(&row.approval_ref) {
            out.push(at(format!(
                "approval ref {:?} is not {APPROVAL_PREFIX}<N>",
                row.approval_ref
            )));
        }
    }
    let mut groups: BTreeMap<(String, String), Vec<&Row>> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|r| r.kind != "exit" && r.status == "fixed")
    {
        groups
            .entry((row.scope.clone(), row.field.clone()))
            .or_default()
            .push(row);
    }
    for ((scope, field), group) in groups {
        let mut seen: BTreeMap<String, &Row> = BTreeMap::new();
        for row in group {
            if let Some(other) = seen.insert(row.value.to_ascii_lowercase(), row) {
                out.push(finding(
                    "TABLE-CASE-DUP",
                    format!("{scope}/{field}: fixed {:?} (line {}) and {:?} (line {}) differ only in case", other.value, other.line, row.value, row.line),
                ));
            }
        }
    }
    out
}

/// New clash-pending keys need an approval ref, and a committed table caps the total.
pub fn ratchet_table(rows: &[Row], base: Option<&[Row]>) -> Vec<Finding> {
    let mut before = BTreeSet::new();
    let mut before_count = 0;
    for row in base
        .unwrap_or_default()
        .iter()
        .filter(|r| r.status == "clash-pending")
    {
        before.insert(row.key());
        before_count += 1;
    }
    let mut out = Vec::new();
    let mut after_count = 0;
    for row in rows.iter().filter(|r| r.status == "clash-pending") {
        after_count += 1;
        // table_findings validates the format of any supplied ref.
        if row.approval_ref == "-" && !before.contains(&row.key()) {
            out.push(finding(
                "TABLE-CLASH-NEW-WITHOUT-REF",
                format!(
                    "codes.tsv line {}: new clash-pending row {} has no approval ref",
                    row.line,
                    row.key().replace('\t', " · ")
                ),
            ));
        }
    }
    if base.is_some() && after_count > before_count {
        out.push(finding(
            "TABLE-CLASH-GREW",
            format!("codes.tsv: clash-pending row count grew from {before_count} to {after_count}"),
        ));
    }
    out
}

pub fn family_findings(text: &str) -> Result<Vec<Finding>, String> {
    let mut lines = data_lines(text);
    match lines.next() {
        Some((_, header)) if header == FAMILY_HEADER => {}
        _ => {
            return Err(format!(
                "reason_families.tsv: the first row must be the header {FAMILY_HEADER:?}"
            ))
        }
    }
    let mut out = Vec::new();
    let mut families = BTreeSet::new();
    for (no, line) in lines {
        let cells: Vec<&str> = line.split('\t').collect();
        let [family, _, _, _, status, _] = cells[..] else {
            return Err(format!(
                "reason_families.tsv line {no}: expected 6 tab-separated cells, got {}",
                cells.len()
            ));
        };
        if !FAMILY_STATUSES.contains(&status) {
            out.push(finding("FAMILY-FORMAT", format!("reason_families.tsv line {no}: status {status:?} is not one of {FAMILY_STATUSES:?}")));
        }
        if cells.iter().any(|c| c.trim().is_empty()) || !families.insert(family.to_string()) {
            out.push(finding(
                "FAMILY-FORMAT",
                format!(
                    "reason_families.tsv line {no}: an empty cell or a repeated family {family:?}"
                ),
            ));
        }
    }
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct AllowRow {
    pub line: usize,
    pub path: String,
    pub form: String,
    pub count: usize,
    pub reason: String,
}

pub fn parse_allowlist(text: &str) -> Result<Vec<AllowRow>, String> {
    let mut rows: Vec<AllowRow> = Vec::new();
    for (no, line) in data_lines(text).filter(|(_, line)| *line != ALLOW_HEADER) {
        let at = |what: String| format!("code_table_allowlist.tsv line {no}: {what}");
        let cells: Vec<&str> = line.split('\t').collect();
        let [path, form, count, reason] = cells[..] else {
            return Err(at(
                "expected <path>\\t<form>\\t<count>\\t<reason>".to_string()
            ));
        };
        if path.is_empty() || path.starts_with('/') || path.split('/').any(|c| c == "..") {
            return Err(at(format!("path must be repo-relative: {path:?}")));
        }
        let value_form = form
            .strip_prefix(VALUE_FORM_PREFIX)
            .and_then(|kv| kv.split_once('='))
            .is_some_and(|(k, v)| KEYS.contains(&k) && !v.is_empty());
        if !ALLOW_FORMS.contains(&form) && !value_form {
            return Err(at(format!(
                "form must be one of {ALLOW_FORMS:?} or value:<key>=<value>: {form:?}"
            )));
        }
        if path.ends_with('/') && form != "exit-exclude" && form != "value-exclude" {
            return Err(at(format!(
                "only an exclude row may name a directory: {path:?}"
            )));
        }
        let count = match count.parse::<usize>() {
            Ok(n) if n > 0 => n,
            _ => return Err(at(format!("count must be a positive integer: {count:?}"))),
        };
        if reason.trim().is_empty() {
            return Err(at("empty reason".to_string()));
        }
        if rows.iter().any(|r| r.path == path && r.form == form) {
            return Err(at(format!("duplicate row: {path}\t{form}")));
        }
        rows.push(AllowRow {
            line: no,
            path: path.to_string(),
            form: form.to_string(),
            count,
            reason: reason.to_string(),
        });
    }
    Ok(rows)
}

/// A new row, or a row whose count grew over the committed allowlist, must carry an approval ref in its reason.
pub fn ratchet_allowlist(rows: &[AllowRow], base: &[AllowRow]) -> Vec<Finding> {
    rows.iter()
        .filter(|r| {
            let before = base.iter().find(|b| b.path == r.path && b.form == r.form).map(|b| b.count);
            before.is_none_or(|n| r.count > n) && !has_approval_ref(&r.reason)
        })
        .map(|r| finding("ALLOW-GREW-WITHOUT-REF", format!("code_table_allowlist.tsv line {}: {}\t{} count {} is new or grew without {APPROVAL_PREFIX}<N> in its reason", r.line, r.path, r.form, r.count)))
        .collect()
}

pub fn parse_exec_map(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for (no, line) in data_lines(text).filter(|(_, line)| *line != MAP_HEADER) {
        let cells: Vec<&str> = line.split('\t').collect();
        let [path, target, reason] = cells[..] else {
            return Err(format!("code_table_exec_map.tsv line {no}: expected <path>\\t<executable|library:NAME>\\t<reason>"));
        };
        if path.is_empty()
            || target.is_empty()
            || reason.trim().is_empty()
            || map.insert(path.to_string(), target.to_string()).is_some()
        {
            return Err(format!(
                "code_table_exec_map.tsv line {no}: an empty cell or a repeated path {path:?}"
            ));
        }
    }
    Ok(map)
}

/// `name = "…"` of a TOML line.
fn toml_string(line: &str, key: &str) -> Option<String> {
    let rest = line
        .trim()
        .strip_prefix(key)?
        .trim_start()
        .strip_prefix('=')?
        .trim();
    rest.strip_prefix('"')
        .and_then(|r| r.split_once('"'))
        .map(|(v, _)| v.to_string())
}

/// The bin roots of one Cargo.toml: repo path of the root source → bin name.
pub fn cargo_bins(
    cargo_path: &str,
    text: &str,
    tracked: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let dir = cargo_path.strip_suffix("Cargo.toml").unwrap_or_default();
    let mut package = None;
    let mut bins: Vec<(Option<String>, Option<String>)> = Vec::new();
    let mut section = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed.to_string();
            if section == "[[bin]]" {
                bins.push((None, None));
            }
            continue;
        }
        if section == "[package]" && package.is_none() {
            package = toml_string(trimmed, "name");
        } else if section == "[[bin]]" {
            if let Some(last) = bins.last_mut() {
                if let Some(name) = toml_string(trimmed, "name") {
                    last.0 = Some(name);
                } else if let Some(path) = toml_string(trimmed, "path") {
                    last.1 = Some(path);
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    for (name, path) in bins {
        let Some(name) = name else { continue };
        let path = path.unwrap_or_else(|| {
            if Some(&name) == package.as_ref() {
                "src/main.rs".to_string()
            } else {
                format!("src/bin/{name}.rs")
            }
        });
        out.insert(format!("{dir}{path}"), name);
    }
    let main = format!("{dir}src/main.rs");
    if let (Some(package), true) = (package, tracked.contains(&main)) {
        out.entry(main).or_insert(package);
    }
    let bin_dir = format!("{dir}src/bin/");
    for path in tracked
        .range(bin_dir.clone()..)
        .take_while(|p| p.starts_with(&bin_dir))
    {
        if let Some(stem) = path[bin_dir.len()..]
            .strip_suffix(".rs")
            .filter(|s| !s.contains('/'))
        {
            if !out.values().any(|v| v == stem) {
                out.insert(path.clone(), stem.to_string());
            }
        }
    }
    out
}

/// The owner a verdict/status value binds to: the crate or skill, else the `.claude/` plane or top directory.
pub fn owner_of(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        [".claude", "rust" | "skills", name, _, ..] => name.to_string(),
        [".claude", plane, _, ..] => plane.to_string(),
        [top, _, ..] => top.to_string(),
        _ => path.to_string(),
    }
}

pub struct SourceFile {
    pub path: String,
    pub surface: Surface,
    pub text: String,
}

/// Everything one judgement reads; the bin fills it from a git work tree, `--self-test` from planted fixtures.
pub struct Inputs<'a> {
    pub sources: &'a [SourceFile],
    pub cargo: &'a [(String, String)],
    pub tracked: &'a BTreeSet<String>,
    pub table: &'a str,
    pub base_table: Option<&'a str>,
    pub families: &'a str,
    pub allowlist: &'a str,
    pub base_allowlist: Option<&'a str>,
    pub exec_map: &'a str,
    pub docs: &'a BTreeMap<String, String>,
}

#[derive(Default)]
pub struct Tally {
    pub exit_literal: usize,
    pub exit_dynamic: usize,
    pub exit_excluded: usize,
    pub values: usize,
    pub values_excluded: usize,
    pub rows: usize,
    pub clash_pending: usize,
    pub allow_rows: usize,
}

fn covers(row: &AllowRow, path: &str) -> bool {
    if row.path.ends_with('/') {
        path.starts_with(&row.path)
    } else {
        row.path == path
    }
}

/// The exclude row a path falls under: the file row, else the longest directory row.
fn exclude_row(rows: &[AllowRow], form: &str, path: &str) -> Option<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, r)| r.form == form && covers(r, path))
        .max_by_key(|(_, r)| (!r.path.ends_with('/'), r.path.len()))
        .map(|(i, _)| i)
}

fn global_covers(rows: &[Row], value: i64) -> bool {
    rows.iter().any(|r| {
        r.kind == "exit"
            && r.scope == "global"
            && r.status != "retired"
            && (r.value == value.to_string()
                || (r.value == "128+N" && (129..=255).contains(&value)))
    })
}

fn target_rows<'r>(rows: &'r [Row], target: &str, value: i64) -> Option<&'r Row> {
    let (scopes, field): (&[&str], &str) = match target.strip_prefix("library:") {
        Some(name) => (&["library"], name),
        None => (&["exec", "predicate"], target),
    };
    rows.iter().find(|r| {
        r.kind == "exit"
            && scopes.contains(&r.scope.as_str())
            && r.field == field
            && r.value == value.to_string()
    })
}

fn is_shell_script(text: &str) -> bool {
    let Some(first) = text.lines().next().and_then(|l| l.strip_prefix("#!")) else {
        return false;
    };
    let mut words = first.split_whitespace();
    let mut interpreter = words
        .next()
        .map(|w| w.rsplit('/').next().unwrap_or(w))
        .unwrap_or_default();
    if interpreter == "env" {
        interpreter = words
            .find(|w| !w.starts_with('-') && !w.contains('='))
            .unwrap_or_default();
    }
    interpreter.ends_with("sh")
}

/// The surface of a tracked file by name, else by a shell shebang; `None` = not a source this check reads.
pub fn surface_of(path: &str, head: &str) -> Option<Surface> {
    sites::surface_by_name(path).or_else(|| is_shell_script(head).then_some(Surface::Shell))
}

pub fn in_own_fixtures(path: &str) -> bool {
    path.starts_with(OWN_FIXTURES)
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// The arguments of one `grep` command: the text up to the first `|`, `;` or `&` outside quotes (a backslash escapes
/// the next character), so a later command on the same line (`grep -q x f || fail=1`) is not read as its pattern.
fn grep_arguments(rest: &str) -> &str {
    let (mut single, mut double, mut escaped) = (false, false, false);
    for (i, c) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' if !single => escaped = true,
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '|' | ';' | '&' if !single && !double => return &rest[..i],
            _ => {}
        }
    }
    rest
}

/// A retired value left in a shell `case` pattern or `grep` argument of its owner.
fn retired_in_patterns(text: &str, value: &str) -> Vec<usize> {
    let word = |s: &str| {
        s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .any(|w| w == value)
    };
    let mut hits = Vec::new();
    for (no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.starts_with('#') {
            continue;
        }
        let pattern = line
            .split_once(')')
            .filter(|(head, _)| !head.contains('(') && !head.contains(' ') || head.contains('|'))
            .map(|(head, _)| head);
        let in_case = pattern.is_some_and(|head| {
            head.split('|')
                .any(|alt| alt.trim().trim_matches(|c| c == '"' || c == '\'') == value)
        });
        let in_grep =
            py_boundary_guard::verdict_clock::shell_reads::command_matches(line, "grep", &|rest| {
                word(grep_arguments(rest))
            });
        if in_case || in_grep {
            hits.push(no + 1);
        }
    }
    hits
}

pub fn judge(inputs: &Inputs) -> Result<(Vec<Finding>, Tally), String> {
    let rows = parse_table(inputs.table, "codes.tsv")?;
    let base_rows = inputs
        .base_table
        .map(|text| parse_table(text, "committed codes.tsv"))
        .transpose()?;
    let allow = parse_allowlist(inputs.allowlist)?;
    let base_allow = match inputs.base_allowlist {
        Some(text) => parse_allowlist(text)?,
        None => Vec::new(),
    };
    let map = parse_exec_map(inputs.exec_map)?;
    let mut findings = table_findings(&rows, inputs.docs.get(CONSUMERS_MD).map(String::as_str));
    findings.extend(ratchet_table(&rows, base_rows.as_deref()));
    findings.extend(family_findings(inputs.families)?);
    findings.extend(ratchet_allowlist(&allow, &base_allow));

    let mut bins: BTreeMap<String, String> = BTreeMap::new();
    for (path, text) in inputs.cargo {
        bins.extend(cargo_bins(path, text, inputs.tracked));
    }
    let mut tally = Tally {
        rows: rows.len(),
        allow_rows: allow.len(),
        ..Tally::default()
    };
    tally.clash_pending = rows.iter().filter(|r| r.status == "clash-pending").count();
    let mut used = vec![0usize; allow.len()];
    let mut dynamic: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut literal_files: BTreeSet<String> = BTreeSet::new();
    let mut named: Vec<(String, String, i64)> = Vec::new();
    let mut values: Vec<(String, ValueSite, String)> = Vec::new();

    for file in inputs.sources {
        let path = &file.path;
        let exits: Vec<ExitSite> = sites::exits(file.surface, &file.text)
            .map_err(|e| format!("cannot read {path}: {e}"))?;
        if let Some(i) = exclude_row(&allow, "exit-exclude", path) {
            used[i] += exits.len();
            tally.exit_excluded += exits.len();
        } else {
            for site in exits {
                let ExitValue::Literal(value) = site.value else {
                    dynamic.entry(path.clone()).or_default().push(site.line);
                    tally.exit_dynamic += 1;
                    continue;
                };
                tally.exit_literal += 1;
                literal_files.insert(path.clone());
                let script = matches!(file.surface, Surface::Shell | Surface::TypeScript);
                let target = map
                    .get(path)
                    .cloned()
                    .or_else(|| bins.get(path).cloned())
                    .or_else(|| script.then(|| file_name(path)));
                let Some(target) = target else {
                    findings.push(finding("EXIT-UNMAPPED", format!("{path}:{}\t{} {value}: no executable (exec map, Cargo bin, shell or TypeScript file)", site.line, site.form)));
                    continue;
                };
                if let Some(name) = &site.name {
                    named.push((target.clone(), name.clone(), value));
                }
                match target_rows(&rows, &target, value) {
                    Some(row) if row.status != "retired" => {}
                    Some(row) if !global_covers(&rows, value) => findings.push(finding(
                        "EXIT-RETIRED",
                        format!("{path}:{}\t{} {value}: {target} {value} is retired (codes.tsv line {})", site.line, site.form, row.line),
                    )),
                    Some(_) => {}
                    None if global_covers(&rows, value) => {}
                    None => findings.push(finding("EXIT-NOT-IN-TABLE", format!("{path}:{}\t{} {value}: no row for {target} {value} and no global row", site.line, site.form))),
                }
            }
        }
        if let Some(i) = exclude_row(&allow, "value-exclude", path) {
            let counted = sites::values(file.surface, &file.text, &KEYS).len();
            used[i] += counted;
            tally.values_excluded += counted;
            continue;
        }
        let found: Vec<ValueSite> =
            if file.surface == Surface::Json && path.ends_with(".schema.json") {
                sites::schema_enums(&file.text, &KEYS)
                    .map_err(|e| format!("cannot read {path}: {e}"))?
                    .into_iter()
                    .map(|(key, value)| ValueSite {
                        line: 0,
                        key,
                        value,
                    })
                    .collect()
            } else {
                sites::values(file.surface, &file.text, &KEYS)
            };
        let scope = if path.ends_with(".schema.json") {
            format!("schema:{path}")
        } else {
            owner_of(path)
        };
        for site in found {
            let form = format!("{VALUE_FORM_PREFIX}{}={}", site.key, site.value);
            if let Some(i) = allow.iter().position(|r| r.path == *path && r.form == form) {
                used[i] += 1;
                tally.values_excluded += 1;
                continue;
            }
            tally.values += 1;
            values.push((path.clone(), site, scope.clone()));
        }
    }

    for (path, site, scope) in &values {
        let at = if site.line == 0 {
            path.clone()
        } else {
            format!("{path}:{}", site.line)
        };
        match rows.iter().find(|r| {
            r.kind != "exit" && r.scope == *scope && r.field == site.key && r.value == site.value
        }) {
            Some(row) if row.status == "retired" => findings.push(finding(
                "VALUE-RETIRED",
                format!(
                    "{at}\t{}={}: retired in codes.tsv line {}",
                    site.key, site.value, row.line
                ),
            )),
            Some(_) => {}
            None => findings.push(finding(
                "VALUE-NOT-IN-TABLE",
                format!(
                    "{at}\t{}={}: no row for {scope} {} {:?}",
                    site.key, site.value, site.key, site.value
                ),
            )),
        }
    }
    for retired in rows
        .iter()
        .filter(|r| r.kind != "exit" && r.status == "retired" && !r.scope.starts_with("schema:"))
    {
        if rows.iter().any(|r| {
            r.kind != "exit"
                && r.scope == retired.scope
                && r.value == retired.value
                && r.status != "retired"
        }) {
            continue;
        }
        for file in inputs
            .sources
            .iter()
            .filter(|f| f.surface == Surface::Shell && owner_of(&f.path) == retired.scope)
        {
            if exclude_row(&allow, "value-exclude", &file.path).is_some() {
                continue;
            }
            for line in retired_in_patterns(&file.text, &retired.value) {
                findings.push(finding(
                    "RETIRED-IN-PATTERN",
                    format!(
                        "{}:{line}\t{:?} (retired, codes.tsv line {}) in a case/grep pattern",
                        file.path, retired.value, retired.line
                    ),
                ));
            }
        }
    }

    for (i, row) in allow.iter().enumerate() {
        if row.form == "exit-dynamic" {
            used[i] = dynamic.remove(&row.path).map_or(0, |lines| {
                if lines.len() > row.count {
                    findings.push(finding(
                        "ALLOW-OVER",
                        format!(
                            "{}: {} dynamic exits, row allows {} (line {}): {:?}",
                            row.path,
                            lines.len(),
                            row.count,
                            row.line,
                            lines
                        ),
                    ));
                }
                lines.len()
            });
        }
        if used[i] < row.count {
            findings.push(finding(
                "ALLOW-STALE",
                format!(
                    "code_table_allowlist.tsv line {}: {}\t{} listed {}, found {}",
                    row.line, row.path, row.form, row.count, used[i]
                ),
            ));
        } else if used[i] > row.count && row.form != "exit-dynamic" {
            findings.push(finding(
                "ALLOW-OVER",
                format!(
                    "code_table_allowlist.tsv line {}: {}\t{} listed {}, found {}",
                    row.line, row.path, row.form, row.count, used[i]
                ),
            ));
        }
    }
    for (path, lines) in dynamic {
        findings.push(finding(
            "ALLOW-OVER",
            format!(
                "{path}: {} dynamic exit(s) with no exit-dynamic row: lines {lines:?}",
                lines.len()
            ),
        ));
    }
    for path in map.keys().filter(|p| !literal_files.contains(*p)) {
        findings.push(finding(
            "MAP-STALE",
            format!("code_table_exec_map.tsv: {path} has no judged literal exit"),
        ));
    }

    for (doc, heading) in MARKED_SECTIONS {
        let Some(text) = inputs.docs.get(doc) else {
            findings.push(finding("DOC-MARKER-MISSING", format!("{doc}: missing")));
            continue;
        };
        let section: Vec<&str> = text
            .lines()
            .skip_while(|l| !l.starts_with(heading))
            .skip(1)
            .take_while(|l| !l.starts_with("## "))
            .collect();
        if !text.lines().any(|l| l.starts_with(heading))
            || !section.iter().any(|l| l.trim() == MARKER)
        {
            findings.push(finding(
                "DOC-MARKER-MISSING",
                format!("{doc}: section {heading:?} must keep the marker line {MARKER:?}"),
            ));
        }
    }
    match inputs.docs.get(CONSUMERS_TSV) {
        Some(text) => findings.extend(consumer_exit_findings(text, &rows, &named)?),
        None => findings.push(finding(
            "CONSUMER-EXIT-UNRESOLVED",
            format!("{CONSUMERS_TSV}: missing"),
        )),
    }
    findings.sort();
    findings.dedup();
    Ok((findings, tally))
}

/// Every `exit:` expression of consumers.tsv `reads` resolves to a table key, a named constant or a closed word.
pub fn consumer_exit_findings(
    text: &str,
    rows: &[Row],
    named: &[(String, String, i64)],
) -> Result<Vec<Finding>, String> {
    let mut lines = data_lines(text);
    let header: Vec<&str> = lines
        .next()
        .map(|(_, h)| h.split('\t').collect())
        .unwrap_or_default();
    let (Some(bin_at), Some(reads_at)) = (
        header.iter().position(|h| *h == "bin"),
        header.iter().position(|h| *h == "reads"),
    ) else {
        return Err("consumers.tsv: no bin/reads header".to_string());
    };
    let mut out = Vec::new();
    for (no, line) in lines {
        let cells: Vec<&str> = line.split('\t').collect();
        let (Some(bin), Some(reads)) = (cells.get(bin_at), cells.get(reads_at)) else {
            continue;
        };
        for (p, _) in reads.match_indices("exit:") {
            let expression: String = reads[p + 5..]
                .chars()
                .take_while(|c| *c != ',' && *c != ' ')
                .collect();
            let resolved = !expression.is_empty()
                && expression.split(['/', '|']).all(|part| {
                    if let Ok(value) = part.parse::<i64>() {
                        target_rows(rows, bin, value).is_some_and(|r| r.status != "retired")
                            || global_covers(rows, value)
                    } else if part.starts_with("EXIT_") {
                        named.iter().any(|(target, name, value)| {
                            name == part
                                && target == bin
                                && (target_rows(rows, target, *value).is_some()
                                    || global_covers(rows, *value))
                        })
                    } else {
                        CONSUMER_WORDS.contains(&part)
                    }
                });
            if !resolved {
                out.push(finding("CONSUMER-EXIT-UNRESOLVED", format!("consumers.tsv line {no}: {bin} exit:{expression} does not resolve to a codes.tsv key")));
            }
        }
    }
    Ok(out)
}
