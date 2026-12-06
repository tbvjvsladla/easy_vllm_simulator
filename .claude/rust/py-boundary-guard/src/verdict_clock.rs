//! Calendar-dependent harness switches in tracked Rust, shell and TypeScript (h20·h77).
//!
//! The readers track calendar sources and fixed operands through local bindings. They look for
//! comparisons, date patterns and the retired policy-date selectors. This is a syntactic check,
//! with no cross-file call tracing. Clock reads alone do not produce findings.
//!
//! Allowlist keys are path + finding text. An unlisted finding, an excess count or a stale row fails.
//! Classes document the reason for a retained match. Measurement and plain stamps need no row.

pub mod rust_reads;
pub mod selftest;
pub mod shell_reads;
pub mod ts_reads;

use std::collections::{BTreeMap, HashMap};

pub const DEFAULT_ALLOWLIST: &str = ".claude/rust/py-boundary-guard/verdict_clock_allowlist.tsv";
pub const CLASSES: [&str; 3] = ["runtime-fact", "record-only", "not-time"];

const PLANTED_FIXTURES: &str = ".claude/rust/py-boundary-guard/checks/data/verdict_clock/";
const DATE_COMPARISON: &str = "calendar comparison with fixed date or period";
const DATE_SWITCH: &str = "calendar switch with fixed date";

type Bindings = HashMap<String, Time>;

#[derive(Clone, Copy)]
enum DateFormat {
    Year,
    YearMonth,
}

impl DateFormat {
    fn matches(self, text: &str) -> bool {
        match self {
            Self::Year => calendar_year(text),
            Self::YearMonth => {
                let Some(year) = text.get(..4) else {
                    return false;
                };
                let month = text[4..].strip_prefix('-').unwrap_or(&text[4..]);
                calendar_year(year)
                    && month.len() == 2
                    && month.bytes().all(|b| b.is_ascii_digit())
                    && month
                        .parse::<u8>()
                        .is_ok_and(|month| (1..=12).contains(&month))
            }
        }
    }
}

#[derive(Clone, Copy)]
enum RustClock {
    Instant,
    SystemTime,
}

#[derive(Clone, Copy, Default)]
struct Time {
    calendar: bool,
    fixed: bool,
    period: bool,
    elapsed: bool,
    format: Option<DateFormat>,
    year: bool,
    year_month: bool,
    rust_clock: Option<RustClock>,
}

impl Time {
    fn merge(self, other: Self) -> Self {
        Self {
            calendar: self.calendar || other.calendar,
            fixed: self.fixed || other.fixed,
            period: self.period || other.period,
            elapsed: self.elapsed || other.elapsed,
            format: self.format.or(other.format),
            year: self.year || other.year,
            year_month: self.year_month || other.year_month,
            rust_clock: self.rust_clock.or(other.rust_clock),
        }
    }

    fn elapsed(self) -> Self {
        Self {
            elapsed: true,
            ..Self::default()
        }
    }

    fn scaled(self, other: Self) -> Self {
        match (self.calendar, other.calendar) {
            (true, false) => self,
            (false, true) => other,
            _ => self.merge(other),
        }
    }

    fn add_offset(self, other: Self) -> Self {
        Self {
            period: self.period || other.period,
            ..self.scaled(other)
        }
    }

    fn is_calendar(self) -> bool {
        self.calendar && !self.elapsed
    }

    fn crosses(self, other: Self) -> bool {
        let partial_date = match self.format {
            Some(DateFormat::Year) => other.year,
            Some(DateFormat::YearMonth) => other.year_month,
            None => false,
        };
        self.is_calendar()
            && !other.calendar
            && (other.fixed || other.period || self.fixed || self.period || partial_date)
    }

    fn with_date_literal(mut self, text: &str) -> Self {
        self.fixed |= date_literal(text) || epoch_literal(text);
        self.year |= DateFormat::Year.matches(text);
        self.year_month |= DateFormat::YearMonth.matches(text);
        self
    }

    fn matches_date(self, text: &str) -> bool {
        self.is_calendar()
            && (date_literal(text)
                || epoch_literal(text)
                || self.format.is_some_and(|format| format.matches(text)))
    }
}

fn calendar_year(text: &str) -> bool {
    text.len() == 4
        && (text.starts_with("19") || text.starts_with("20"))
        && text.bytes().all(|b| b.is_ascii_digit())
}

fn date_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() >= 10 && bytes[4] == b'-' && bytes[7] == b'-' {
        let digits = [0, 1, 2, 3, 5, 6, 8, 9];
        return digits.into_iter().all(|i| bytes[i].is_ascii_digit())
            && (bytes.len() == 10 || matches!(bytes[10], b'T' | b' '));
    }
    bytes.len() == 8
        && (bytes.starts_with(b"19") || bytes.starts_with(b"20"))
        && bytes.iter().all(u8::is_ascii_digit)
        && ("01"..="12").contains(&&text[4..6])
        && ("01"..="31").contains(&&text[6..8])
}

fn epoch_literal(text: &str) -> bool {
    let text = text.trim_start_matches('@').replace('_', "");
    matches!(text.len(), 10 | 13) && text.parse::<u64>().is_ok()
}

fn policy_date_option(text: &str) -> bool {
    matches!(text.trim_start_matches("--"), "as-of" | "policy-as-of")
}

fn option_finding(line: usize, option: &str) -> Finding {
    Finding {
        line,
        text: format!("policy date switch --{}", option.trim_start_matches("--")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub line: usize,
    pub text: String,
}

pub fn is_period_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    let Some((prefix, suffix)) = upper.rsplit_once('_') else {
        return false;
    };
    if !prefix.is_empty() && matches!(suffix, "DAYS" | "WEEKS" | "MONTHS" | "YEARS") {
        return true;
    }
    let singular = upper
        .split('_')
        .any(|unit| matches!(unit, "DAY" | "WEEK" | "MONTH" | "YEAR"));
    singular
        && (upper.starts_with("ONE_")
            || upper.split('_').any(|unit| {
                matches!(
                    unit,
                    "PER"
                        | "MS"
                        | "US"
                        | "NS"
                        | "MILLIS"
                        | "MICROS"
                        | "NANOS"
                        | "SEC"
                        | "SECS"
                        | "SECOND"
                        | "SECONDS"
                        | "MILLISECONDS"
                        | "MICROSECONDS"
                        | "NANOSECONDS"
                )
            }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Rust,
    Shell,
    TypeScript,
}

impl Surface {
    pub fn reader_name(self) -> &'static str {
        match self {
            Surface::Rust => "Rust tokens",
            Surface::Shell => "shell",
            Surface::TypeScript => "TypeScript",
        }
    }
}

pub fn in_data_plane(path: &str) -> bool {
    path.starts_with(PLANTED_FIXTURES)
}

pub fn surface_by_name(path: &str) -> Option<Surface> {
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.ends_with(".rs") {
        Some(Surface::Rust)
    } else if name.ends_with(".ts") {
        Some(Surface::TypeScript)
    } else if name.ends_with(".sh") || name.ends_with(".bash") {
        Some(Surface::Shell)
    } else {
        None
    }
}

pub fn is_shell_script(head: &[u8]) -> bool {
    let Some(first) = head
        .split(|b| *b == b'\n')
        .next()
        .and_then(|l| l.strip_prefix(b"#!"))
    else {
        return false;
    };
    let first = String::from_utf8_lossy(first.strip_suffix(b"\r").unwrap_or(first)).into_owned();
    let mut words = first.split_whitespace();
    let Some(mut interpreter) = words.next().map(|w| w.rsplit('/').next().unwrap_or(w)) else {
        return false;
    };
    if interpreter == "env" {
        let mut skip_value = false;
        interpreter = "";
        for word in words {
            if std::mem::take(&mut skip_value) || word.contains('=') {
                continue;
            }
            if let Some(option) = word.strip_prefix('-') {
                skip_value = matches!(option, "u" | "-unset" | "C" | "-chdir");
                continue;
            }
            interpreter = word.rsplit('/').next().unwrap_or(word);
            break;
        }
    }
    interpreter.ends_with("sh")
}

pub fn find(surface: Surface, source: &str) -> Result<Vec<Finding>, String> {
    match surface {
        Surface::Rust => rust_reads::find(source),
        Surface::TypeScript => ts_reads::find(source),
        Surface::Shell => Ok(shell_reads::source_reads(source)
            .into_iter()
            .map(|(index, text)| Finding {
                line: index + 1,
                text,
            })
            .collect()),
    }
}

pub struct Row {
    pub path: String,
    pub text: String,
    pub count: usize,
}

pub fn parse_allowlist(text: &str) -> Result<Vec<Row>, String> {
    let mut rows: Vec<Row> = Vec::new();
    for (no, raw) in text.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let at = |what: String| format!("allowlist line {}: {what}", no + 1);
        let fields: Vec<&str> = line.split('\t').collect();
        let [path, read, count, class, reason] = fields[..] else {
            return Err(at(
                "expected <path>\\t<text>\\t<count>\\t<class>\\t<reason>".to_string(),
            ));
        };
        if path.is_empty() || read.is_empty() || reason.trim().is_empty() {
            return Err(at("empty path, text or reason".to_string()));
        }
        if path.starts_with('/') || path.split('/').any(|c| c == "..") {
            return Err(at(format!("path must be repo-relative: {path}")));
        }
        let count: usize = match count.parse() {
            Ok(n) if n > 0 => n,
            _ => return Err(at(format!("count must be a positive integer: {count}"))),
        };
        if !CLASSES.contains(&class) {
            return Err(at(format!("class must be one of {CLASSES:?}: {class}")));
        }
        if rows.iter().any(|row| row.path == path && row.text == read) {
            return Err(at(format!("duplicate row: {path}\t{read}")));
        }
        rows.push(Row {
            path: path.to_string(),
            text: read.to_string(),
            count,
        });
    }
    Ok(rows)
}

pub type Found = BTreeMap<(String, String), Vec<usize>>;

pub struct Verdict {
    pub allowed: usize,
    pub rows: usize,
    pub violations: Vec<String>,
    pub stale: Vec<String>,
}

impl Verdict {
    pub fn passed(&self) -> bool {
        self.violations.is_empty() && self.stale.is_empty()
    }
}

pub fn judge(found: &Found, rows: &[Row]) -> Verdict {
    let mut verdict = Verdict {
        allowed: 0,
        rows: rows.len(),
        violations: Vec::new(),
        stale: Vec::new(),
    };
    let mut violations: Vec<(&str, usize, String)> = Vec::new();
    for ((path, text), lines) in found {
        let listed = rows
            .iter()
            .find(|row| &row.path == path && &row.text == text)
            .map_or(0, |row| row.count);
        if lines.len() <= listed {
            verdict.allowed += lines.len();
            continue;
        }
        let beyond = if listed == 0 {
            String::new()
        } else {
            format!(" (row allows {listed}, found {})", lines.len())
        };
        for line in lines {
            violations.push((path, *line, format!("{path}:{line}\t{text}{beyond}")));
        }
    }
    violations.sort();
    verdict.violations = violations.into_iter().map(|(_, _, text)| text).collect();
    for row in rows {
        let present = found
            .get(&(row.path.clone(), row.text.clone()))
            .map_or(0, Vec::len);
        if present < row.count {
            verdict.stale.push(format!(
                "{}\t{}: listed {}, found {present}",
                row.path, row.text, row.count
            ));
        }
    }
    verdict
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface(path: &str, head: &[u8]) -> Option<Surface> {
        if in_data_plane(path) {
            return None;
        }
        surface_by_name(path).or_else(|| is_shell_script(head).then_some(Surface::Shell))
    }

    #[test]
    fn rows_are_checked_field_by_field() {
        let good = "# c\na/x.rs\tInstant::now()\t2\truntime-fact\tCK-001 watchdog\n";
        assert_eq!(parse_allowlist(good).map(|rows| rows.len()), Ok(1));
        for bad in [
            "a/x.rs\tInstant::now()\t2\truntime-fact\n",
            "a/x.rs\tInstant::now()\t0\truntime-fact\twhy\n",
            "a/x.rs\tInstant::now()\ttwo\truntime-fact\twhy\n",
            "a/x.rs\tInstant::now()\t1\tbomb\twhy\n",
            "a/x.rs\tInstant::now()\t1\ttransitional\twhy\n",
            "/a/x.rs\tInstant::now()\t1\truntime-fact\twhy\n",
            "a/../x.rs\tInstant::now()\t1\truntime-fact\twhy\n",
            "a/x.rs\t\t1\truntime-fact\twhy\n",
            "a/x.rs\tt\t1\trecord-only\twhy\na/x.rs\tt\t1\trecord-only\twhy\n",
        ] {
            assert!(parse_allowlist(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn surfaces() {
        assert_eq!(surface("a/src/x.rs", b""), Some(Surface::Rust));
        assert_eq!(
            surface("a/checks/data/cli/X/case.sh", b""),
            Some(Surface::Shell)
        );
        assert_eq!(
            surface(
                ".claude/rust/py-boundary-guard/checks/data/verdict_clock/planted.rs",
                b""
            ),
            None
        );
        assert_eq!(
            surface(
                "x/.claude/rust/py-boundary-guard/checks/data/verdict_clock/planted.rs",
                b""
            ),
            Some(Surface::Rust)
        );
        assert_eq!(surface("s/run.sh", b""), Some(Surface::Shell));
        assert_eq!(
            surface(".claude/hooks/pre-commit", b"#!/bin/bash\nset -e\n"),
            Some(Surface::Shell)
        );
        assert_eq!(surface("w/src/cli.ts", b""), Some(Surface::TypeScript));
        assert_eq!(surface("README.md", b""), None);
    }

    #[test]
    fn shebangs_name_their_interpreter() {
        for shell in [
            &b"#!/bin/bash\n"[..],
            b"#!/bin/bash -e\n",
            b"#!/usr/bin/env bash\r\n",
            b"#!/usr/bin/env -S bash -eu\n",
            b"#!/usr/bin/env -u X LC_ALL=C dash\n",
            b"#!/bin/sh",
            b"#!/usr/bin/zsh -f\n",
        ] {
            assert!(
                is_shell_script(shell),
                "{:?}",
                String::from_utf8_lossy(shell)
            );
        }
        for other in [
            &b"#!/usr/bin/env python3\n"[..],
            b"#!/usr/bin/env -S node --x\n",
            b"# bash\n",
            b"echo\n",
        ] {
            assert!(
                !is_shell_script(other),
                "{:?}",
                String::from_utf8_lossy(other)
            );
        }
        assert_eq!(
            surface("s/tool.v2", b"#!/usr/bin/env bash\n"),
            Some(Surface::Shell)
        );
    }
}
