//! The frozen post-quality measurement of the two transform functions: preflight, measured loops and the buffered report (the generic
//! harness of [`crate::bench`]).
//!
//! A fixture row is `{metric, operation, args, kwargs, expected}` with `operation` one of `rope_scaling_translate.translate` and
//! `parse_vllm_log.parse_log`, and `expected` the **whole value** of a saved original result. Before any timer every row is called once
//! and its complete value (types, key order) is compared with the expected one; a failing call or a difference ends the run. Inside a
//! measured loop each call creates its complete result and drops it (nothing accumulates); a failing call ends the run. The measured
//! unit is the public function, argument binding included; the fixture's arguments are parsed once, before any timer, and every call
//! is handed the same decoded arguments (translation never changes them). Nothing is reported unless every series succeeded.

use crate::bench::Case;
use agent_runtime_support::json::wire::Record;
use crate::pyexpr::Res;
use crate::rope_translate::Profile;
use crate::transform_api::{call, resolve};
use agent_runtime_support::text::Failure;
use crate::operation_record::{self, Members, ObjectFields};
use agent_runtime_support::text::CodePointString as PyStr;

pub use crate::bench::run_cases;

fn benchmark_error(message: String) -> Failure {
    Failure::new("BenchmarkError", &message)
}

fn text_of(members: &Members, key: &str) -> Res<String> {
    match members.field(key) {
        Some(Record::String(own)) => own
            .as_str().map(str::to_owned)
            .ok_or_else(|| benchmark_error(format!("{key} is not text"))),
        _ => Err(benchmark_error(format!(
            "a fixture row has no text member {key}"
        ))),
    }
}

/// Reads the fixture: a JSON array of `{metric, operation, args, kwargs, expected}`, parsed once.
pub fn load(source: &str) -> Res<Vec<Case<Record>>> {
    let Record::Array(rows) =
        operation_record::parse(&PyStr::new(source)).map_err(|error| benchmark_error(format!("fixture is not JSON: {}", error.message.to_utf8().unwrap_or_default())))?
    else {
        return Err(benchmark_error("the fixture is not an array".to_string()));
    };
    let mut cases = Vec::new();
    for row in rows {
        let Record::Object(members) = row else {
            return Err(benchmark_error(
                "a fixture row is not an object".to_string(),
            ));
        };
        let metric = text_of(&members, "metric")?;
        let function = resolve(&text_of(&members, "operation")?).map_err(|raised| {
            benchmark_error(format!(
                "{metric}: {}",
                raised.report().to_utf8().unwrap_or_default().trim_end()
            ))
        })?;
        let args = match members.field("args") {
            Some(Record::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        let kwargs = match members.field("kwargs") {
            Some(Record::Object(fields)) => fields.clone(),
            _ => Vec::new(),
        };
        let Some(expected) = members.field("expected").cloned() else {
            return Err(benchmark_error(format!(
                "{metric}: the row has no expected value"
            )));
        };
        let profile = Profile::canonical();
        cases.push(Case {
            metric,
            call: Box::new(move || {
                call(function, &profile, &args, &kwargs)
                    .map(Record::Object)
                    .map_err(|raised| Failure::with_message("BenchmarkError", raised.report()))
            }),
            expected,
        });
    }
    Ok(cases)
}
