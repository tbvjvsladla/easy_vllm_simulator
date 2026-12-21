//! Differential-test transport: JSON lines in, JSON lines out.
//!
//! Each non-blank input line is `{"id": ..., "state": ..., "now_utc": ...}`. `now_utc` may be any JSON value
//! because the original accepts any Python object there and rejects non-strings with its own message. Every
//! input line yields exactly one output line, so a missing result can never be mistaken for a pass.

use crate::campaign_record::{CampaignField, CampaignRecord};
use crate::evaluate::evaluate_record;
use crate::campaign_record::{encode_error_text, record_encode_failure};
use agent_runtime_support::json::wire::EncodeError;
use crate::utc::parse_utc_field;

/// Output lines for all records in `text`, each terminated by a newline.
pub fn evaluate_lines(text: &str) -> String {
    let mut output = String::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let answer = evaluate_line(line);
        match answer.dumps_ascii() {
            Ok(text) => output.push_str(&text),
            Err(error) => output.push_str(&unprintable(&answer, &error)),
        }
        output.push('\n');
    }
    output
}

fn evaluate_line(line: &str) -> CampaignRecord {
    let record = match CampaignRecord::parse(line) {
        Ok(record) if record.value().is_object() => record,
        Ok(other) => {
            return invalid_input(
                CampaignRecord::NULL,
                format!(
                    "record must be a JSON object, got {}",
                    other.value().type_name()
                ),
            )
        }
        Err(error) => return invalid_input(CampaignRecord::NULL, error.to_string()),
    };
    let fields = record.value();
    let id = fields
        .get("id")
        .map_or(CampaignRecord::NULL, CampaignField::to_record);
    let (Some(state), Some(now_utc)) = (fields.get("state"), fields.get("now_utc")) else {
        return invalid_input(id, "record needs both \"state\" and \"now_utc\"".to_owned());
    };

    // The timestamp argument is evaluated first, so its errors win over state errors.
    let verdict =
        parse_utc_field(now_utc, "--now-utc").and_then(|now| evaluate_record(state, &now));
    let mut result = CampaignRecord::object();
    result.set_record("id", id);
    match verdict {
        Ok(evaluation) => {
            result.set("kind", "value".into());
            result.set_record("value", evaluation.to_record());
            result.set("exit_code", evaluation.exit_code().into());
        }
        Err(error) => {
            result.set("kind", "exception".into());
            result.set("type", error.python_type().into());
            result.set("message", error.message().into());
        }
    }
    result
}

fn invalid_input(id: CampaignRecord, message: String) -> CampaignRecord {
    let mut result = CampaignRecord::object();
    result.set_record("id", id);
    result.set("kind", "invalid_input".into());
    result.set("message", message.into());
    result
}

/// A verdict that cannot be encoded (for example an integer beyond 4300 digits) still gets its line.
fn unprintable(answer: &CampaignRecord, error: &EncodeError) -> String {
    let id = answer
        .value()
        .get("id")
        .map_or(CampaignRecord::NULL, CampaignField::to_record);
    let mut result = CampaignRecord::object();
    result.set_record("id", id);
    result.set("kind", "exception".into());
    result.set("type", record_encode_failure(*error).class().into());
    result.set("message", encode_error_text(*error).into());
    result
        .dumps_ascii()
        .unwrap_or_else(|_| "{\"kind\": \"invalid_input\"}".to_owned())
}
