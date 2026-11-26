//! Ordered branch-layer ledger records. Unknown keys are part of the persisted document.

use super::{dumps, jeq, load_exc, os_exc, Exc, LEDGER_REL};
use crate::shell_json::{same_native, Field, ShellJson};
use agent_runtime_support::json;
use agent_runtime_support::pyvalue::PyValue;
use agent_runtime_support::serde_json::{json, Value};
use std::path::Path;

pub(super) fn read_entry(path: &str) -> Result<ShellJson, Exc> {
    let bytes = std::fs::read(path).map_err(|error| os_exc(&error, path))?;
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
    if let Err(error) = std::str::from_utf8(&bytes) {
        let error = agent_runtime_support::pyjson::utf8_error_text(&bytes, &error);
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
        .map(|row| match row {
            Field::Native(row) => ShellJson::Native(row.clone()),
            Field::Historical(row) => ShellJson::Historical(row.clone()),
        })
        .collect()
}

pub(super) fn save(repo: &Path, doc: ShellJson, rows: Vec<ShellJson>) -> Result<(), Exc> {
    let text = match doc {
        ShellJson::Native(Value::Object(mut fields))
            if rows.iter().all(|row| matches!(row, ShellJson::Native(_))) =>
        {
            let entries = rows.into_iter().map(|row| match row {
                ShellJson::Native(row) => row,
                ShellJson::Historical(_) => unreachable!("entries fit native JSON"),
            });
            fields.insert("entries".into(), Value::Array(entries.collect()));
            fields.insert("schema_version".into(), json!(1));
            json::pretty(&Value::Object(fields))
        }
        doc => {
            // A historical field can carry a Python-sized integer, a float with exact
            // legacy spelling, or a surrogate. Keep it when rewriting an open record.
            let mut doc = doc.into_historical();
            let PyValue::Dict(fields) = &mut doc else {
                unreachable!("validated ledger root")
            };
            fields.set(
                "entries",
                PyValue::List(rows.into_iter().map(ShellJson::into_historical).collect()),
            );
            fields.set("schema_version", PyValue::int(1));
            dumps(&doc)
        }
    };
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
    match field {
        Field::Native(Value::String(text)) => text.clone(),
        Field::Native(value) => super::text_of(&PyValue::from(value)),
        Field::Historical(value) => super::text_of(value),
    }
}

pub(super) fn output_value(field: Option<Field<'_>>) -> PyValue {
    match field {
        Some(Field::Native(value)) => PyValue::from(value),
        Some(Field::Historical(value)) => value.clone(),
        None => PyValue::None,
    }
}

// Missing and null IDs were both compared as None. Object equality ignores key
// order; a bool and its matching integer also compare equal in the existing ledger.
pub(super) fn same(left: Option<Field<'_>>, right: Option<Field<'_>>) -> bool {
    let null = Value::Null;
    match (
        left.unwrap_or(Field::Native(&null)),
        right.unwrap_or(Field::Native(&null)),
    ) {
        (Field::Native(a), Field::Native(b)) => same_native(a, b),
        (Field::Historical(a), Field::Historical(b)) => jeq(a, b),
        (Field::Historical(a), Field::Native(b)) | (Field::Native(b), Field::Historical(a)) => {
            jeq(a, &PyValue::from(b))
        }
    }
}
