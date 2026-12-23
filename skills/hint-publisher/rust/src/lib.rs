//! Hint tags: make a draft from serving records, check it, push it, and derive the catalog.

pub mod catalog;
pub mod check;
pub mod cli;
pub mod compose;
pub mod git;
pub mod name;
pub mod payload;
pub mod pii;
pub mod record;
pub mod scrub;
pub mod snapshot;
pub mod tag;

use std::path::Path;

pub use agent_runtime_support::serde_json::{self, Value};

/// A user-facing failure message.
#[derive(Debug)]
pub struct Fail(pub String);

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Fail {}

pub type Result<T> = std::result::Result<T, Fail>;

/// Builds a [`Fail`] as an `Err`.
///
/// # Errors
/// Always.
pub fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(Fail(message.into()))
}

/// Reads a UTF-8 file.
///
/// # Errors
/// When the file cannot be read.
pub fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path)
        .map_err(|e| Fail(format!("읽을 수 없습니다: {} ({e})", path.display())))
}

/// Writes a file, creating its parent folders.
///
/// # Errors
/// When the folder or file cannot be written.
pub fn write(path: &Path, content: impl AsRef<[u8]>) -> Result<()> {
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, content));
    written.map_err(|e| Fail(format!("쓸 수 없습니다: {} ({e})", path.display())))
}

/// Parses a JSON file.
///
/// # Errors
/// When the file cannot be read or is not JSON.
pub fn read_json(path: &Path) -> Result<Value> {
    serde_json::from_str(&read(path)?)
        .map_err(|e| Fail(format!("JSON이 아닙니다: {} ({e})", path.display())))
}

/// Pretty JSON with sorted keys and a final newline.
pub fn json_text(value: &Value) -> String {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                Value::Object(
                    keys.into_iter()
                        .map(|k| (k.clone(), sorted(&map[k])))
                        .collect(),
                )
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    agent_runtime_support::json::pretty(&sorted(value)) + "\n"
}

/// The value of an env line as compose reads it: quoted text stays as written, and `#` after a blank
/// starts a comment.
fn env_line_value(raw: &str) -> &str {
    let value = raw.trim();
    if let Some(quote @ ('"' | '\'')) = value.chars().next() {
        let inner = &value[1..];
        let closed = inner.match_indices(quote).find(|(at, _)| {
            let after = &inner[at + 1..];
            after.is_empty() || after.starts_with(char::is_whitespace)
        });
        if let Some((end, _)) = closed {
            return &inner[..end];
        }
    }
    let comment = raw
        .match_indices('#')
        .find(|(at, _)| raw[..*at].ends_with([' ', '\t']));
    let end = comment.map_or(raw.len(), |(at, _)| at);
    raw[..end].trim().trim_matches(['"', '\''])
}

/// `KEY=value` lines of an env file. A missing file is empty; bytes that are not UTF-8 are replaced.
///
/// # Errors
/// When an existing file cannot be read.
pub fn read_env(path: &Path) -> std::io::Result<Vec<(String, String)>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let pairs = String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let (key, value) = line
                .strip_prefix("export ")
                .unwrap_or(line)
                .split_once('=')?;
            (!key.starts_with('#'))
                .then(|| (key.trim().to_owned(), env_line_value(value).to_owned()))
        })
        .collect();
    Ok(pairs)
}

/// The variables a serving env file expands to; an unreadable file defines none, as for compose.
pub fn env_file(path: &Path) -> Vec<(String, String)> {
    read_env(path).unwrap_or_default()
}

/// Seconds since the Unix epoch.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// `(year, month, day, hour, minute, second)` of an epoch second in UTC.
pub fn civil(epoch: i64) -> (i64, i64, i64, i64, i64, i64) {
    let (days, secs) = (epoch.div_euclid(86_400), epoch.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day, secs / 3600, secs / 60 % 60, secs % 60)
}

/// KST time as `YYMMDDHHMM` plus seconds, for names and folders.
pub fn kst_stamp(epoch: i64) -> String {
    let (y, mo, d, h, mi, s) = civil(epoch + 9 * 3600);
    format!("{:02}{mo:02}{d:02}{h:02}{mi:02}{s:02}", y % 100)
}
