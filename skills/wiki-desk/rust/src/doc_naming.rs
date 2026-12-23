//! Pure document names. The caller supplies UTC time and occupied names.
use crate::contract::compile_pattern;
use crate::json;
use agent_runtime_support::serde_json::{json, Value};
use fancy_regex::Regex;
use std::fmt;
use std::sync::LazyLock;

pub const DATED_DOC_TYPES: [&str; 5] = ["plan", "devlog", "testlog", "request", "checklist"];
pub const TOPIC_PATTERN: &str = r"^[A-Za-z0-9_.가-힣]+$";
// hint-publisher lineage::prose_grammar_matches reads this declaration.
#[rustfmt::skip]
pub const DATED_DOC_PATTERN: &str = r"^(?<type>[a-z]+)_(?<hour>\d{8})(?:_\d{2}_\d{2})?_(?<topic>.+)\.md$";
pub const REPORT_PATTERN: &str = r"^[a-z][a-z0-9]*_\d{8}_.+$";
pub const UTC_PATTERN: &str = r"^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})Z$";

static TOPIC: LazyLock<Regex> = LazyLock::new(|| compile_pattern(TOPIC_PATTERN).unwrap());
static DATED: LazyLock<Regex> = LazyLock::new(|| compile_pattern(DATED_DOC_PATTERN).unwrap());
static REPORT: LazyLock<Regex> = LazyLock::new(|| compile_pattern(REPORT_PATTERN).unwrap());
static UTC: LazyLock<Regex> = LazyLock::new(|| compile_pattern(UTC_PATTERN).unwrap());

#[derive(Debug, PartialEq, Eq)]
pub enum NamingError {
    Invalid(String),
    Collision(String),
}
impl NamingError {
    pub fn name(&self) -> &str {
        match self {
            Self::Invalid(_) => "Error",
            Self::Collision(_) => "NamingCollisionExhausted",
        }
    }
}
impl fmt::Display for NamingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) | Self::Collision(message) => formatter.write_str(message),
        }
    }
}
impl std::error::Error for NamingError {}

fn days(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => 0,
    }
}

pub(crate) fn valid_date(year: u32, month: u32, day: u32) -> bool {
    // Date.UTC treats 0–99 as 1900–1999. The TS round-trip rejects these inputs.
    year >= 100 && (1..=days(year, month)).contains(&day)
}

pub fn kst_tokens(generated_utc: &Value) -> [String; 3] {
    let na = || ["NA".into(), "00".into(), "00".into()];
    let Some(fields) = generated_utc
        .as_str()
        .and_then(|s| UTC.captures(s).unwrap())
    else {
        return na();
    };
    let [mut year, mut mo, mut day, mut hour, minute, second] =
        std::array::from_fn(|i| fields[i + 1].parse::<u32>().unwrap());
    if !valid_date(year, mo, day) || hour >= 24 || minute >= 60 || second >= 60 {
        return na();
    }
    hour += 9;
    if hour >= 24 {
        hour -= 24;
        day += 1;
        if day > days(year, mo) {
            day = 1;
            mo += 1;
            if mo > 12 {
                mo = 1;
                year += 1;
            }
        }
    }
    [
        format!("{:02}{mo:02}{day:02}{hour:02}", year % 100),
        format!("{minute:02}"),
        format!("{second:02}"),
    ]
}

pub fn validate_topic(topic: &Value) -> Result<&str, NamingError> {
    topic.as_str().filter(|s| !matches!(*s, "." | "..") && TOPIC.is_match(s).unwrap())
        .ok_or_else(|| NamingError::Invalid(format!("doc_naming: topic must be a non-empty run of [A-Za-z0-9_. 한글] with no path separators/whitespace, got {}", json(topic))))
}

pub fn is_dated_doc_basename(doc_type: &str, basename: &str) -> bool {
    DATED_DOC_TYPES.contains(&doc_type)
        && !basename.contains('/')
        && DATED
            .captures(basename)
            .unwrap()
            .is_some_and(|m| &m["type"] == doc_type)
}

fn suffixed(
    kind: &str,
    prefix: String,
    suffix: String,
    leaf: &str,
    existing: &[&str],
) -> Result<String, NamingError> {
    let base = format!("{prefix}{leaf}");
    if !existing.iter().any(|name| name.starts_with(&prefix)) {
        return Ok(base);
    }
    let with_suffix = format!("{prefix}{suffix}_{leaf}");
    if existing.contains(&with_suffix.as_str()) {
        return Err(NamingError::Collision(format!(
            "{kind}: both {} and {} are already occupied by another publication -- canon permits only unsuffixed or a single _MM_SS suffix",
            json(&Value::String(base)), json(&Value::String(with_suffix)))));
    }
    Ok(with_suffix)
}

pub fn dated_doc_basename(
    doc_type: &str,
    utc: &Value,
    topic: &Value,
    existing: &[&str],
    ext: &str,
) -> Result<String, NamingError> {
    if !DATED_DOC_TYPES.contains(&doc_type) {
        return Err(NamingError::Invalid(format!(
            "dated_doc_basename: doc_type must be one of {}, got {}",
            json(&json!(DATED_DOC_TYPES)),
            json(&json!(doc_type))
        )));
    }
    let topic = validate_topic(topic)?;
    let [hour, mm, ss] = kst_tokens(utc);
    suffixed(
        "dated_doc_basename",
        format!("{doc_type}_{hour}_"),
        format!("{mm}_{ss}"),
        &format!("{topic}.{ext}"),
        existing,
    )
}

pub fn simlog_dirname(
    utc: &Value,
    topic: &Value,
    existing: &[&str],
) -> Result<String, NamingError> {
    let topic = validate_topic(topic)?;
    let [hour, mm, ss] = kst_tokens(utc);
    suffixed(
        "simlog_dirname",
        format!("{hour}_"),
        format!("{mm}_{ss}"),
        topic,
        existing,
    )
}

pub fn report_basename(name: &Value, ext: &str) -> Result<String, NamingError> {
    let name = name.as_str().filter(|s| !s.contains(['/', '\\']) && REPORT.is_match(s).unwrap())
        .ok_or_else(|| NamingError::Invalid(format!("report_basename: name must be <분류>_<YYMMDDHH>[_MM_SS]_<한글제목> (분류=영문 키워드, 예: perf_26082421_qwen3.8-27b_레시피별_성능), got {}", json(name))))?;
    Ok(format!("{name}.{ext}"))
}

/// The grammar strings are consumed by the naming boundary and lineage checks.
pub fn patterns() -> Value {
    json!({"topic": TOPIC_PATTERN, "dated_doc": DATED_DOC_PATTERN, "report": REPORT_PATTERN,
        "utc": UTC_PATTERN, "dated_doc_types": DATED_DOC_TYPES})
}
