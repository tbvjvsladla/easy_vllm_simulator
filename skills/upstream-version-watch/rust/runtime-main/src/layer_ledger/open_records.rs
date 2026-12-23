//! Ordered branch-layer ledger records. Unknown keys are part of the persisted document.

use super::{load_exc, os_exc, Exc, LEDGER_REL};
use crate::shell_json::{Field, ShellJson};
use agent_runtime_support::serde_json::json;
use std::path::Path;

pub(super) fn read_entry(path: &Path) -> Result<ShellJson, Exc> {
    let bytes = std::fs::read(path).map_err(|error| os_exc(&error, &path.to_string_lossy()))?;
    ShellJson::file(&bytes).map_err(|error| load_exc(&error))
}

pub(super) fn validate_shape(doc: ShellJson) -> Result<ShellJson, String> {
    let wrong_shape = || "최상위가 {entries: [...]} 모양이 아니다".to_owned();
    if let Some(entries) = doc.root().member("entries").ok_or_else(wrong_shape)? {
        let mut rows = entries.array().ok_or_else(wrong_shape)?;
        if rows.any(|row| row.member("entry_id").is_none()) {
            return Err("entries 에 객체가 아닌 항목이 있다".to_owned());
        }
    }
    Ok(doc)
}

pub(super) fn load(repo: &Path) -> Result<ShellJson, String> {
    let path = repo.join(LEDGER_REL);
    if !path.is_file() {
        return Ok(ShellJson::Native(
            json!({"schema_version": 1, "entries": []}),
        ));
    }
    let bytes = std::fs::read(&path).map_err(|error| {
        format!(
            "{LEDGER_REL}: {}",
            os_exc(&error, &path.to_string_lossy()).msg
        )
    })?;
    // Load failures historically distinguish a file decode error from a JSON syntax error.
    if let Err(error) = agent_runtime_support::encoding::decode_utf8(&bytes) {
        return Err(format!("{LEDGER_REL}: {error}"));
    }
    ShellJson::file(&bytes)
        .map_err(|error| format!("JSON 파싱 실패: {error}"))
        .and_then(validate_shape)
        .map_err(|error| format!("{LEDGER_REL}: {error}"))
}

pub(super) fn rows(doc: &ShellJson) -> Vec<ShellJson> {
    doc.root()
        .member("entries")
        .flatten()
        .and_then(Field::array)
        .into_iter()
        .flatten()
        .map(Field::to_owned_json)
        .collect()
}

pub(super) fn save(repo: &Path, mut doc: ShellJson, rows: Vec<ShellJson>) -> Result<(), Exc> {
    doc.insert("entries", ShellJson::array(rows));
    doc.insert("schema_version", ShellJson::Native(json!(1)));
    let text = doc.pretty();
    let path = repo.join(LEDGER_REL);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| os_exc(&error, &parent.to_string_lossy()))?;
    }
    std::fs::write(&path, text + "\n").map_err(|error| os_exc(&error, &path.to_string_lossy()))
}

pub(super) fn entry_id(row: &ShellJson) -> Option<Field<'_>> {
    row.root().member("entry_id").flatten()
}

pub(super) fn ordered_key(row: &ShellJson) -> (String, String) {
    let key = |name| {
        row.root()
            .member(name)
            .flatten()
            .filter(|field| field.truthy())
            .map_or_else(String::new, display)
    };
    (key("utc"), key("entry_id"))
}

pub(super) fn display(field: Field<'_>) -> String {
    field.display_utf8()
}

// Missing and null IDs were both compared as None.
pub(super) fn same(left: Option<Field<'_>>, right: Option<Field<'_>>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left.same_ledger(right),
        (Some(field), None) | (None, Some(field)) => field.is_null(),
        (None, None) => true,
    }
}
