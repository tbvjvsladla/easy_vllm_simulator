//! The run-side arithmetic of `run_bench.sh`: the warm-up fraction, the prefix-cache counters read from the server's
//! metrics text and the record of their difference over a run.
use crate::error::ErrorKind;

use super::document::write_pretty;
use super::{Console, Context, Done, Stop};
use crate::campaign_record::{CampaignField, CampaignRecord as JsonRecord};
use crate::guidellm::Failure;
use crate::repeat_text::native_text as cat;
use agent_runtime_support::decimal::{
    float_from_text, int_from_float, int_from_text, round_to_places,
};
use agent_runtime_support::repr_text::exact::float_repr;
use num_bigint::{BigInt, Sign};
use num_traits::{Signed, ToPrimitive, Zero};

fn usage_error(console: &mut Console, what: &str) -> Stop {
    console.warn(&format!("[bench_shell] ERROR {what}\n"));
    Stop::Exit(2)
}

/// The diagnostic of every refused `warm-fraction` input (after `[bench_shell] ERROR `).
const WARM_FRACTION_GRAMMAR: &str = "warm-fraction 은 10진 정수 둘(WARMUPS TOTAL_REQ)만 계산한다";

/// A count of the declared grammar `[+-]?[0-9]+`: ASCII digits only, one optional sign, any number of digits (leading
/// zeros are decimal, so `01` is 1). Anything else is nothing: no expression, name, hex, float, exponent, underscore,
/// whitespace or non-ASCII digit is ever evaluated or guessed at.
fn count(shown: &str) -> Option<BigInt> {
    let digits = shown.strip_prefix(['+', '-']).unwrap_or(shown);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let magnitude: BigInt = digits.parse().ok()?;
    Some(if shown.starts_with('-') {
        -magnitude
    } else {
        magnitude
    })
}

/// `round(WARMUPS / max(TOTAL_REQ, 1), 4)` for exactly two literal counts.
///
/// The original pasted both values into Python source, so a leading-zero count was a `SyntaxError` and any non-empty
/// text was evaluated. Under the recorded value contract the two arguments are plain decimal integers (see [`count`]):
/// the quotient is the exact integer true division (`OverflowError` when it does not fit a float), `max(total, 1)`,
/// Python's rounding of the binary double to four places and its float `repr`. Any other input (another argument count
/// included) prints nothing, says so on stderr and ends with status 2; nothing is evaluated and no Python is started.
pub(super) fn warm_fraction(context: &Context<'_>, console: &mut Console) -> Done {
    let counts = if context.args.len() == 2 {
        count(context.argument(0)?).zip(count(context.argument(1)?))
    } else {
        None
    };
    let Some((warmups, total)) = counts else {
        return Err(usage_error(console, WARM_FRACTION_GRAMMAR));
    };
    let fraction = true_divide(&warmups, &total.max(BigInt::from(1)))?;
    console.print(float_repr(round_to_places(fraction, 4)));
    Ok(())
}

/// `int / int` as Python's `long_true_divide`: the correctly rounded quotient, `OverflowError` when it does not fit.
pub(crate) fn true_divide(numerator: &BigInt, denominator: &BigInt) -> Result<f64, Failure> {
    if denominator.is_zero() {
        return Err(Failure::builtin(
            ErrorKind::ZeroDivisionError,
            "division by zero",
        ));
    }
    let negative = numerator.is_negative() != denominator.is_negative();
    let (top, bottom) = (numerator.abs(), denominator.abs());
    if top.is_zero() {
        return Ok(if negative { -0.0 } else { 0.0 });
    }
    // Scale so that the integer quotient has at least 66 significant bits, then round once: the remainder is folded
    // into the lowest bit (a sticky bit far below the 53 that survive), so the conversion rounds the true quotient.
    let shift = 66 + bottom.bits() as i64 - top.bits() as i64;
    let (scaled_top, scaled_bottom) = if shift >= 0 {
        (top << shift as usize, bottom)
    } else {
        (top, bottom << (-shift) as usize)
    };
    let quotient = &scaled_top / &scaled_bottom;
    let mut sticky = quotient.clone() | BigInt::from(1);
    if (&scaled_top % &scaled_bottom).is_zero() {
        sticky = quotient;
    }
    let value = sticky.to_f64().unwrap_or(f64::INFINITY);
    let exponent = -shift;
    if value.is_infinite() || !(-2000..=1100).contains(&exponent) {
        return Err(Failure::builtin(
            ErrorKind::OverflowError,
            "integer division result too large for a float",
        ));
    }
    let scaled = scale_by_power_of_two(value, exponent);
    if scaled.is_infinite() {
        return Err(Failure::builtin(
            ErrorKind::OverflowError,
            "integer division result too large for a float",
        ));
    }
    Ok(if negative { -scaled } else { scaled })
}

/// `value * 2**exponent` without an intermediate overflow or underflow for the exponents that matter here.
fn scale_by_power_of_two(value: f64, exponent: i64) -> f64 {
    let mut result = value;
    let mut left = exponent;
    while left != 0 {
        let step = left.clamp(-1000, 1000);
        result *= 2f64.powi(step as i32);
        left -= step;
    }
    result
}

/// What `re.findall(r"^vllm:NAME\{[^}]*\} ([0-9.eE+-]+)$", text, re.M)` returns: the value of every line of the
/// metric (a label block may span lines, as `[^}]` accepts a newline).
fn metric_values<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let prefix = format!("vllm:{name}{{");
    let mut found = Vec::new();
    let mut consumed = 0;
    let start = std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1));
    for at in start {
        if at < consumed {
            continue;
        }
        let Some(labels) = text[at..].strip_prefix(&prefix) else {
            continue;
        };
        let Some((label, value)) = labels.split_once('}') else {
            continue;
        };
        let Some(value) = value.strip_prefix(' ') else {
            continue;
        };
        let value = value.split('\n').next().expect("a line");
        if !value.is_empty()
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || b".eE+-".contains(&byte))
        {
            found.push(value);
            consumed = at + prefix.len() + label.len() + 2 + value.len();
        }
    }
    found
}

/// `sum(float(x) for x in values) if values else None`, with the compensated summation of CPython 3.12.
fn float_sum(values: &[&str]) -> Result<Option<f64>, Failure> {
    let mut numbers = Vec::new();
    for value in values {
        numbers.push(float_from_text(value).map_err(Failure::from)?);
    }
    let Some((&first, rest)) = numbers.split_first() else {
        return Ok(None);
    };
    let (mut total, mut compensation) = (0.0 + first, 0.0_f64);
    for &item in rest {
        let next = total + item;
        if total.abs() >= item.abs() {
            compensation += (total - next) + item;
        } else {
            compensation += (item - next) + total;
        }
        total = next;
    }
    if compensation != 0.0 && compensation.is_finite() {
        total += compensation;
    }
    Ok(Some(total))
}

/// `prefix-snapshot`: `"queries hits requests"` from the metrics text on standard input, or nothing when any of the
/// three counters is absent.
pub(super) fn prefix_snapshot(context: &Context<'_>, console: &mut Console) -> Done {
    let text = std::str::from_utf8(&context.stdin)
        .map_err(|error| Failure::Builtin(ErrorKind::UnicodeDecodeError, error.to_string()))?;
    let queries = float_sum(&metric_values(text, "prefix_cache_queries_total"))?;
    let hits = float_sum(&metric_values(text, "prefix_cache_hits_total"))?;
    let requests = float_sum(&metric_values(text, "request_success_total"))?;
    let (Some(queries), Some(hits), Some(requests)) = (queries, hits, requests) else {
        console.print("");
        return Ok(());
    };
    let whole = |value: f64| int_from_float(value).map_err(Failure::from);
    console.print(format!(
        "{} {} {}",
        whole(queries)?,
        whole(hits)?,
        whole(requests)?
    ));
    Ok(())
}

/// `a, b, c = map(int, text.split())`.
fn three_counts(text: &str) -> Result<[BigInt; 3], Failure> {
    let numbers = text
        .split_whitespace()
        .take(4)
        .map(|word| int_from_text(word).map_err(Failure::from))
        .collect::<Result<Vec<_>, _>>()?;
    match numbers.len() {
        3 => {
            let mut taken = numbers.into_iter();
            Ok([
                taken.next().unwrap(),
                taken.next().unwrap(),
                taken.next().unwrap(),
            ])
        }
        n if n > 3 => Err(Failure::builtin(
            ErrorKind::ValueError,
            "too many values to unpack (expected 3)",
        )),
        n => Err(Failure::builtin(
            ErrorKind::ValueError,
            &format!("not enough values to unpack (expected 3, got {n})"),
        )),
    }
}

/// `prefix-record OUT CONFIG BEFORE AFTER SINCE`: the run's prefix-cache difference as a record file and one line.
pub(super) fn prefix_record(context: &Context<'_>, console: &mut Console) -> Done {
    if context.args.len() != 5 {
        let count = context.args.len();
        return Err(Failure::builtin(
            ErrorKind::ValueError,
            &if count > 5 {
                "too many values to unpack (expected 5)".to_string()
            } else {
                format!("not enough values to unpack (expected 5, got {count})")
            },
        )
        .into());
    }
    let output = context.path(0)?;
    let (config, before, after, since) = (
        context.argument(1)?,
        context.argument(2)?,
        context.argument(3)?,
        context.argument(4)?,
    );
    let mut record = JsonRecord::object();
    record.set("schema_version", 1.into());
    record.set_record("config", JsonRecord::from_text(config.to_owned()));
    record.set_record("window_start_utc", JsonRecord::from_text(since.to_owned()));
    record.set(
        "source",
        "vllm /metrics prefix_cache_queries_total·prefix_cache_hits_total·request_success_total 실행 전후 차분(서버 전체 카운터)".into(),
    );
    if !before.is_empty() && !after.is_empty() {
        let [queries_before, hits_before, requests_before] = three_counts(before)?;
        let [queries_after, hits_after, requests_after] = three_counts(after)?;
        let (queries, hits, requests) = (
            queries_after - queries_before,
            hits_after - hits_before,
            requests_after - requests_before,
        );
        let rate = if queries.sign() == Sign::Plus {
            JsonRecord::from_float(round_to_places(true_divide(&hits, &queries)?, 4))
        } else {
            JsonRecord::NULL
        };
        record.set("provenance", "measured".into());
        record.set_record("queries_delta", JsonRecord::from_integer(queries));
        record.set_record("hits_delta", JsonRecord::from_integer(hits));
        record.set_record("requests_delta", JsonRecord::from_integer(requests));
        record.set_record("hit_rate_run", rate);
    } else {
        record.set("provenance", "unobserved".into());
        record.set(
            "reason",
            "/metrics 수집 실패(전 또는 후) — 값을 추정하지 않는다".into(),
        );
    }
    write_pretty(output, &record, false)?;
    let mut shown = JsonRecord::object();
    for key in ["provenance", "hit_rate_run", "requests_delta"] {
        let field = record.value().get(key).unwrap_or(CampaignField::NULL);
        shown.set_record(key, field.to_record());
    }
    console.print(cat!(
        "[run_bench] prefix cache(실행 차분): ",
        shown.value().display_text()
    ));
    Ok(())
}
