use agent_runtime_support::serde_json::{self, json, Value};
use wiki_desk::{
    doc_naming as naming,
    publication::{compact_json, exit},
};

fn run() -> Result<i32, String> {
    let mut args = std::env::args().skip(1);
    let function = args.next();
    let function = match function.as_deref() {
        Some("--patterns") => {
            println!("{}", compact_json(&naming::patterns()));
            return Ok(0);
        }
        Some("--self-test") => {
            use naming::*;
            let utc = json!("2026-07-25T06:58:29Z");
            let topic = json!("구조개선");
            let existing = [
                "testlog_26072515_구조개선.md",
                "testlog_26072515_58_29_구조개선.md",
            ];
            if kst_tokens(&utc) != ["26072515", "58", "29"]
                || dated_doc_basename("testlog", &utc, &topic, &existing[..1], "md").as_deref()
                    != Ok(existing[1])
                || !matches!(
                    dated_doc_basename("testlog", &utc, &topic, &existing, "md"),
                    Err(NamingError::Collision(_))
                )
            {
                return Err("[doc_naming] self-test FAIL".into());
            }
            println!("[doc_naming] self-test PASS");
            return Ok(0);
        }
        Some(
            f @ ("kst_tokens"
            | "validate_topic"
            | "is_dated_doc_basename"
            | "dated_doc_basename"
            | "simlog_dirname"
            | "report_basename"),
        ) => f,
        _ => {
            eprintln!("사용: wiki-doc-naming <kst_tokens|validate_topic|is_dated_doc_basename|dated_doc_basename|simlog_dirname|report_basename> '<JSON 인자 배열>' | --patterns | --self-test");
            return Ok(2);
        }
    };
    let values: Vec<Value> = serde_json::from_str(&args.next().unwrap_or_else(|| "[]".into()))
        .map_err(|e| e.to_string())?;
    let arg = |i| values.get(i).unwrap_or(&Value::Null);
    let text = |i| arg(i).as_str().unwrap_or_default();
    let existing = |i| {
        arg(i)
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
    };
    let ext = |i: usize, default: &'static str| {
        values
            .get(i)
            .map_or(default, |value| value.as_str().unwrap_or("null"))
    };
    let answer = match function {
        "kst_tokens" => Ok(json!(naming::kst_tokens(arg(0)))),
        "validate_topic" => naming::validate_topic(arg(0)).map(|_| Value::Null),
        "is_dated_doc_basename" => Ok(json!(naming::is_dated_doc_basename(text(0), text(1)))),
        "dated_doc_basename" => {
            naming::dated_doc_basename(text(0), arg(1), arg(2), &existing(3), ext(4, "md"))
                .map(Value::String)
        }
        "simlog_dirname" => naming::simlog_dirname(arg(0), arg(1), &existing(2)).map(Value::String),
        _ => naming::report_basename(arg(0), ext(1, "html")).map(Value::String),
    };
    let (value, status) = match answer {
        Ok(value) => (json!({"ok": true, "value": value}), 0),
        Err(e) => (
            json!({"ok": false, "error": e.name(), "message": e.to_string()}),
            3,
        ),
    };
    println!("{}", compact_json(&value));
    Ok(status)
}

fn main() {
    exit(run());
}
