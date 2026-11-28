//! The frozen post-quality measurement of the numeric functions: preflight, measured loops and the buffered report.
//!
//! The fixture rows carry the operation, its arguments and the **expected whole value** taken from a saved original result.
//! Before any loop runs, every case is called once outside the timer and its complete value is compared (types, key order,
//! contents) with the expected one; a failure or a difference ends the run. In a measured loop each call's complete value is
//! kept alive with `black_box`, and a failing call ends the run. All series and the header are buffered: nothing is
//! reported unless every series succeeded, so a later failure leaves no timing from an earlier series.

use crate::observe::{same_record, same_value};
use agent_runtime_support::pyvalue::PyValue;
use crate::operations::resolve;
use crate::pyexpr::Res;
use agent_runtime_support::text::Failure;
use crate::operation_record::{self, Members, ObjectFields};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::text::CodePointString as PyStr;
use std::hint::black_box;
use std::time::Instant;

/// One measured function call with the value it must produce.
pub struct Case<T = PyValue> {
    pub metric: String,
    pub call: Box<dyn Fn() -> Res<T>>,
    pub expected: T,
}

pub trait Observation {
    fn matches(&self, value: &Self) -> bool;
    fn repr(&self) -> String;
}

impl Observation for Record {
    fn matches(&self, value: &Self) -> bool {
        same_record(self, value)
    }

    fn repr(&self) -> String {
        self.repr()
    }
}

impl Observation for PyValue {
    fn matches(&self, value: &Self) -> bool {
        same_value(self, value)
    }

    fn repr(&self) -> String {
        self.repr()
    }
}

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
        let function = resolve(&text_of(&members, "operation")?)?;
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
        cases.push(Case {
            metric,
            call: Box::new(move || function.call(&args, &kwargs)),
            expected,
        });
    }
    Ok(cases)
}

/// The preflight, the measured loops and the report text; an `Err` means no report exists.
pub fn run_cases<T: Observation>(cases: &[Case<T>], rounds: usize, iterations: usize) -> Res<String> {
    run_cases_checked(cases, rounds, iterations, &mut |_| Ok(()))
}

/// [`run_cases`] with one more check per case: `after_preflight(index)` runs right after that case's preflight call and its whole-value
/// comparison, before every timer (a case whose call also leaves files verifies them there). The preflight calls are exactly one per
/// case; a failing check ends the run like a failing call.
pub fn run_cases_checked<T: Observation>(
    cases: &[Case<T>],
    rounds: usize,
    iterations: usize,
    after_preflight: &mut dyn FnMut(usize) -> Res<()>,
) -> Res<String> {
    for (index, case) in cases.iter().enumerate() {
        let value = (case.call)().map_err(|failure| {
            benchmark_error(format!(
                "{} fails before measurement: {}",
                case.metric,
                failure.line().to_utf8().unwrap_or_default()
            ))
        })?;
        if !case.expected.matches(&value) {
            return Err(benchmark_error(format!(
                "{}: the value differs from the saved original result: {}",
                case.metric,
                value.repr().chars().take(160).collect::<String>()
            )));
        }
        after_preflight(index)?;
    }
    let mut report = format!("{{\"rounds\": {rounds}, \"iterations\": {iterations}}}\n");
    for case in cases {
        let mut samples = Vec::with_capacity(rounds);
        for _ in 0..rounds {
            let started = Instant::now();
            for _ in 0..iterations {
                match (case.call)() {
                    Ok(value) => {
                        black_box(value);
                    }
                    Err(failure) => {
                        return Err(benchmark_error(format!(
                            "{} failed inside a measured loop: {}",
                            case.metric,
                            failure.line().to_utf8().unwrap_or_default()
                        )));
                    }
                }
            }
            samples.push(started.elapsed().as_nanos() as f64 / iterations.max(1) as f64);
        }
        let mut sorted = samples.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let median = sorted[sorted.len() / 2];
        let shown: Vec<String> = samples
            .iter()
            .map(|sample| format!("{sample:.1}"))
            .collect();
        report.push_str(&format!(
            "{{\"metric\": \"{}\", \"unit\": \"ns_per_call\", \"median\": {median:.1}, \"rounds\": [{}], \"round_count\": {rounds}, \"iterations\": {iterations}}}\n",
            case.metric,
            shown.join(", ")
        ));
    }
    Ok(report)
}
