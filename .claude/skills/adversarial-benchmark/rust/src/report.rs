//! Replacements for the three one-line `python3 -c` snippets in `broad_search.sh` that print values from JSON
//! files. Each function returns the exact text the snippet printed (without the trailing newline); the files are
//! opened as the snippets opened them, with strict UTF-8.

use crate::campaign_record::{CampaignField, CampaignRecord};
use crate::cli::read_path;
use crate::report_support::ReportValue;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::Value;
use std::fmt;
use std::path::Path;

#[derive(Debug)]
pub enum ReportError {
    Read(String),
    Load(String),
    Shape(String),
}

impl fmt::Display for ReportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReportError::Read(message)
            | ReportError::Load(message)
            | ReportError::Shape(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ReportError {}

fn load_json(path: &Path) -> Result<CampaignRecord, ReportError> {
    let bytes = read_path(path).map_err(ReportError::Read)?;
    CampaignRecord::parse_file(&bytes).map_err(|err| ReportError::Load(err.to_string()))
}

fn field<'a>(document: CampaignField<'a>, key: &str) -> Result<CampaignField<'a>, ReportError> {
    if !document.is_object() {
        return Err(ReportError::Shape(format!(
            "TypeError: {} indices must be strings, not str",
            document.type_name()
        )));
    }
    document
        .get(key)
        .ok_or_else(|| ReportError::Shape(format!("KeyError: '{key}'")))
}

fn display(field: CampaignField<'_>) -> Result<String, ReportError> {
    match field {
        CampaignField::Open(Record::String(text)) => {
            text.as_str().map(str::to_owned).ok_or_else(|| {
                ReportError::Shape("UnicodeEncodeError: report field is not valid UTF-8".to_owned())
            })
        }
        _ => Ok(field.display_text().to_string()),
    }
}

/// `print('  stopped_by:', d['stopped_by'])` on the stop-judgement file.
pub fn stopped_by_line(stop_json_path: &Path) -> Result<String, ReportError> {
    let document = load_json(stop_json_path)?;
    let stopped_by = display(field(document.value(), "stopped_by")?)?;
    Ok(format!("  stopped_by: {stopped_by}"))
}

/// `print('[broad_search] stop=%s by=%s 남은셀=%d' % (d['stop'], d['stopped_by'], len(d['cells_remaining'])))`.
pub fn status_line(stop_json_path: &Path) -> Result<String, ReportError> {
    let document = load_json(stop_json_path)?;
    let stop = display(field(document.value(), "stop")?)?;
    let stopped_by = display(field(document.value(), "stopped_by")?)?;
    let remaining = field(document.value(), "cells_remaining")?;
    let length = remaining.length().ok_or_else(|| {
        ReportError::Shape(format!(
            "TypeError: object of type '{}' has no len()",
            remaining.type_name()
        ))
    })?;
    Ok(format!(
        "[broad_search] stop={stop} by={stopped_by} 남은셀={length}"
    ))
}

/// The repeat count and its source from a state file's `declared_budget`, joined by `\x1f`:
/// `print("%s\x1f%s" % (b.get("repeats", ""), b.get("repeats_source") or "출처 미기재"))`.
pub fn declared_repeats_line(state_path: &Path) -> Result<String, ReportError> {
    let document = load_json(state_path)?;
    let top = document.value();
    if !top.is_object() {
        return Err(ReportError::Shape(format!(
            "AttributeError: '{}' object has no attribute 'get'",
            top.type_name()
        )));
    }
    let budget = top
        .get("declared_budget")
        .filter(|value| value.truthy())
        .unwrap_or(CampaignField::Native(Value::empty_object()));
    if !budget.is_object() {
        return Err(ReportError::Shape(format!(
            "AttributeError: '{}' object has no attribute 'get'",
            budget.type_name()
        )));
    }
    let repeats = budget
        .get("repeats")
        .map(display)
        .transpose()?
        .unwrap_or_default();
    let source = budget
        .get("repeats_source")
        .filter(|value| value.truthy())
        .map(display)
        .transpose()?
        .unwrap_or_else(|| "출처 미기재".to_owned());
    Ok(format!("{repeats}\u{1f}{source}"))
}
