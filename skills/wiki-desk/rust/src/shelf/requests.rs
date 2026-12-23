use super::{digest, files, parse_json, sort_paths, utf16_cmp, Result};
use agent_runtime_support::serde_json::{self, Value};
use fancy_regex::Regex;
use serde::Serialize;
use std::fs;
use std::sync::LazyLock;

pub(super) const LEDGER_DIR: &str = ".requests";
pub(crate) const INTAKE_MANIFEST: &str = ".wiki-desk-intake.json";
pub const RETENTION_DAYS: i64 = 30;
const DAY_MS: i64 = 86_400_000;

pub(crate) fn check_owner(owner: &str) -> Result<()> {
    let mut bytes = owner.bytes();
    let lower_or_digit = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if owner.len() <= 63
        && bytes.next().is_some_and(lower_or_digit)
        && bytes.all(|b| lower_or_digit(b) || matches!(b, b'_' | b'-'))
    {
        Ok(())
    } else {
        Err(format!(
            "node_id 형식 오류(또는 예약어 main): {}",
            crate::json(&owner.into())
        ))
    }
}

pub(crate) fn check_id(id: &str) -> Result<()> {
    if (8..=80).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        Ok(())
    } else {
        Err(format!("--request-id 형식 오류: {id}"))
    }
}

pub(super) fn path(wiki: &str, node: &str, id: &str) -> String {
    format!("{wiki}/{LEDGER_DIR}/{node}/{id}.json")
}

#[derive(Serialize)]
pub(super) struct Record<'a> {
    pub node: &'a str,
    pub request_id: &'a str,
    pub payload_sha256: &'a str,
    pub recorded_at: &'a str,
    pub result: &'a Value,
}

pub(super) fn replay(
    files: &files::Files,
    rel: &str,
    id: &str,
    payload: &str,
) -> Result<Option<Value>> {
    if !files.exists(rel)? {
        return Ok(None);
    }
    let prior = parse_json(&files.read(rel)?, rel)?;
    if prior["payload_sha256"] != payload {
        return Err(format!(
            "멱등 키 충돌: 같은 request_id({id})에 다른 payload — 재전송이 아니라 다른 요청이다(거부)"
        ));
    }
    let mut result = prior["result"]
        .as_object()
        .cloned()
        .ok_or_else(|| format!("요청 원장 result 객체 필요: {rel}"))?;
    result.insert("replayed".into(), true.into());
    Ok(Some(result.into()))
}

pub(super) fn expired(files: &files::Files, wiki: &str, now: &str) -> Result<Vec<String>> {
    let base = format!("{wiki}/{LEDGER_DIR}");
    let dir = files.resolve(&base)?;
    let Some(cutoff) = epoch_ms(now).map(|ms| ms - RETENTION_DAYS * DAY_MS) else {
        return Ok(Vec::new());
    };
    if files::metadata(&dir)?.is_none() {
        return Ok(Vec::new());
    }
    let mut expired = Vec::new();
    for node in files::at(&dir, fs::read_dir(&dir))? {
        let node = files::at(&dir, node)?;
        if !files::at(&node.path(), node.file_type())?.is_dir() {
            continue;
        }
        for entry in files::at(&node.path(), fs::read_dir(node.path()))? {
            let entry = files::at(&node.path(), entry)?;
            let rel = format!(
                "{base}/{}/{}",
                node.file_name().to_string_lossy(),
                entry.file_name().to_string_lossy()
            );
            // A malformed record is retained for inspection.
            let is_expired = files
                .read(&rel)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|record| epoch_ms(record["recorded_at"].as_str()?))
                .is_some_and(|ms| ms < cutoff);
            if is_expired {
                expired.push(rel);
            }
        }
    }
    sort_paths(&mut expired);
    Ok(expired)
}

// Records from TS use Date.toISOString(). Offset and date-only forms also occur in imported records.
fn epoch_ms(timestamp: &str) -> Option<i64> {
    static ISO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"\A([0-9]{4}|[+-][0-9]{6})(?:-([0-9]{2})(?:-([0-9]{2}))?)?(?:[Tt ]([0-9]{2}):([0-9]{2})(?::([0-9]{2})(?:\.([0-9]+))?)?([Zz]|[+-][0-9]{2}:?[0-9]{2})?)?\z",
    ).unwrap()
    });
    let captures = ISO.captures(crate::trim(timestamp)).ok()??;
    let field = |i| captures.get(i).map(|m| m.as_str());
    let integer = |i, default| field(i).map_or(Some(default), |s| s.parse::<i64>().ok());
    let year = integer(1, 0)?;
    let month = integer(2, 1)?;
    let day = integer(3, 1)?;
    let hour = integer(4, 0)?;
    let minute = integer(5, 0)?;
    let second = integer(6, 0)?;
    let fraction = field(7)
        .unwrap_or("")
        .bytes()
        .take(3)
        .chain(std::iter::repeat(b'0'))
        .take(3)
        .fold(0, |n, digit| n * 10 + i64::from(digit - b'0'));
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 24
        || minute > 59
        || second > 59
        || (hour == 24 && minute + second + fraction > 0)
        || field(1) == Some("-000000")
    {
        return None;
    }
    let offset = match field(8) {
        None | Some("Z" | "z") => 0,
        Some(value) => {
            let hours = value[1..3].parse::<i64>().ok()?;
            let minutes = value[value.len() - 2..].parse::<i64>().ok()?;
            if hours > 23 || minutes > 59 {
                return None;
            }
            (hours * 60 + minutes) * if value.starts_with('-') { -1 } else { 1 }
        }
    };
    // Shift the start of the Gregorian year to March to count leap days by era.
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_in_era = year.rem_euclid(400);
    let march_month = if month > 2 { month - 3 } else { month + 9 };
    let days = era * 146_097 + year_in_era * 365 + year_in_era / 4 - year_in_era / 100
        + (153 * march_month + 2) / 5
        + day
        - 1
        - 719_468;
    let millis = days * DAY_MS + ((hour * 60 + minute - offset) * 60 + second) * 1000 + fraction;
    (millis.abs() <= 8_640_000_000_000_000).then_some(millis)
}

pub(super) fn mirror_payload(files: &files::Files, mirror: &str, owner: &str) -> Result<String> {
    check_owner(owner)?;
    let base = format!("{mirror}/{owner}");
    let rel = format!("{base}/{INTAKE_MANIFEST}");
    if !files.exists(&rel)? {
        return Err(format!("반입 목록 없음({rel}) — 반입이 끝나지 않았다"));
    }
    let document = parse_json(&files.read(&rel)?, &rel)?;
    let entries: Vec<(String, String)> = serde_json::from_value(document["entries"].clone())
        .map_err(|_| format!("반입 목록 형식 오류: {rel}"))?;
    for (path, want) in &entries {
        files::safe(path)?;
        let source = format!("{base}/{path}");
        if !files.exists(&source)? || digest(&files.read(&source)?) != *want {
            return Err(format!(
                "미러 payload 불일치(반입 미완 또는 손상): {source}"
            ));
        }
    }
    Ok(payload_sha(entries))
}

pub(crate) fn payload_sha(mut entries: Vec<(String, String)>) -> String {
    entries.sort_by(|a, b| utf16_cmp(&a.0, &b.0));
    digest(
        crate::json(&serde_json::to_value(entries).expect("string pairs are serializable"))
            .as_bytes(),
    )
}
