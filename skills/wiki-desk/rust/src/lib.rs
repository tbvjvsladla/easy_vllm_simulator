//! Wiki-desk's shelf, search, transport, persisted formats and publication names.
pub mod accessor;
pub mod cli;
pub mod contract;
pub mod doc_naming;
pub mod frontmatter;
pub mod gateway;
mod json_input;
mod markdown;
pub mod okf;
pub mod publication;
pub mod remote;
pub mod search;
pub mod shelf;

use json_input::parse_json;

use agent_runtime_support::serde_json::{self, Map, Number, Value};

pub type Object = Map<String, Value>;

fn whitespace(ch: char) -> bool {
    matches!(ch, '\u{9}'..='\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
        | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}
fn trim(text: &str) -> &str {
    text.trim_matches(whitespace)
}
fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !trim(text).is_empty())
}

// JavaScript enumerates array-index properties ahead of the other insertion-ordered keys.
fn entries(object: &Object) -> Vec<(&String, &Value)> {
    fn index(key: &str) -> u32 {
        key.parse::<u32>()
            .ok()
            .filter(|n| n.to_string() == key)
            .unwrap_or(u32::MAX)
    }
    let mut entries: Vec<_> = object.iter().collect();
    entries.sort_by_key(|(key, _)| index(key));
    entries
}

// serde_json supplies the shortest rounded digits. ECMAScript uses a different
// threshold for switching to exponent notation and omits the trailing .0.
fn number_text(number: &Number) -> String {
    let value = number.as_f64().expect("JSON number");
    if value == 0.0 {
        return "0".into();
    }
    let number = Number::from_f64(value).unwrap().to_string();
    let Some((mantissa, exponent)) = number.split_once('e') else {
        return number.strip_suffix(".0").unwrap_or(&number).into();
    };
    let exponent: i32 = exponent.parse().unwrap();
    let mantissa = mantissa.strip_suffix(".0").unwrap_or(mantissa);
    if !(-6..21).contains(&exponent) {
        return format!("{mantissa}e{exponent:+}");
    }
    let (sign, mantissa) = if let Some(digits) = mantissa.strip_prefix('-') {
        ("-", digits)
    } else {
        ("", mantissa)
    };
    let digits = mantissa.replace('.', "");
    let point = exponent + 1;
    if point <= 0 {
        return format!(
            "{sign}0.{}{}",
            "0".repeat(point.unsigned_abs() as usize),
            digits
        );
    }
    let point = point as usize;
    if point >= digits.len() {
        return format!("{sign}{digits}{}", "0".repeat(point - digits.len()));
    }
    format!("{sign}{}.{}", &digits[..point], &digits[point..])
}

fn json(value: &Value) -> String {
    render_json(value, None)
}

fn render_json(value: &Value, depth: Option<usize>) -> String {
    let join = |open, close, items: Vec<String>| {
        if let Some(depth) = depth.filter(|_| !items.is_empty()) {
            let outer = "  ".repeat(depth);
            let inner = "  ".repeat(depth + 1);
            format!(
                "{open}\n{inner}{}\n{outer}{close}",
                items.join(&format!(",\n{inner}"))
            )
        } else {
            format!("{open}{}{close}", items.join(","))
        }
    };
    let nested = depth.map(|n| n + 1);
    match value {
        Value::Number(n) => number_text(n),
        Value::Array(items) => join(
            '[',
            ']',
            items.iter().map(|v| render_json(v, nested)).collect(),
        ),
        Value::Object(object) => {
            let space = if depth.is_some() { " " } else { "" };
            let pairs = entries(object)
                .into_iter()
                .map(|(key, value)| {
                    format!(
                        "{}:{space}{}",
                        serde_json::to_string(key).unwrap(),
                        render_json(value, nested)
                    )
                })
                .collect();
            join('{', '}', pairs)
        }
        value => value.to_string(),
    }
}
