//! Exact scalar conversions used by recipe calculations and argument boundaries.

use agent_runtime_support::text::Failure;
use agent_runtime_support::pydyn::as_get_target;
use agent_runtime_support::decimal::{float_from_int, NumberError};
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::pyvalue::PyValue;
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive, Zero};

pub type Res<T> = Result<T, Failure>;

pub fn exception(error: NumberError) -> Failure {
    Failure::from(error)
}

pub fn big(value: i64) -> BigInt {
    BigInt::from(value)
}

/// `float(integer)`: `OverflowError` beyond the double range.
pub fn float_of_int(value: &BigInt) -> Res<f64> {
    float_from_int(value).map_err(exception)
}

/// `value.get(key)` (`None` when absent); a value that is not an object has no `get`.
pub fn get(value: &PyValue, key: &str) -> Res<PyValue> {
    Ok(as_get_target(value)?
        .get(key)
        .cloned()
        .unwrap_or(PyValue::None))
}

/// `value.get(key, default)`.
pub fn get_or(value: &PyValue, key: &str, default: PyValue) -> Res<PyValue> {
    Ok(as_get_target(value)?.get(key).cloned().unwrap_or(default))
}

/// `KeyError(key)`.
pub fn missing_key(key: &str) -> Failure {
    Failure::new("KeyError", &agent_runtime_support::repr_text::exact::repr_str(key))
}

/// `str.lower()` with CPython's Unicode 15 mapping. A lone surrogate is neither cased nor case-ignorable, so it ends
/// the context of the Final_Sigma rule: each run between surrogates is lowered on its own.
pub fn lower(text: &PyStr) -> PyStr {
    let mut out: Vec<u32> = Vec::with_capacity(text.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut Vec<u32>| {
        if !run.is_empty() {
            out.extend(
                agent_runtime_support::text::lowercase(run)
                    .chars()
                    .map(u32::from),
            );
            run.clear();
        }
    };
    for &point in text.code_points() {
        match char::from_u32(point) {
            Some(c) => run.push(c),
            None => {
                flush(&mut run, &mut out);
                out.push(point);
            }
        }
    }
    flush(&mut run, &mut out);
    PyStr::from_code_points(out)
}

/// `a / 2**shift` for an integer `a`, as Python's integer true division rounds it: one correct rounding of the exact
/// quotient, `OverflowError` when it does not fit a double.
pub fn int_div_power_of_two(number: &BigInt, shift: u32) -> Res<f64> {
    let scale = 2f64.powi(shift as i32);
    if number.bits() <= 1000 {
        return Ok(float_of_int(number)? / scale);
    }
    let negative = number.is_negative();
    let magnitude = number.abs();
    let quotient = &magnitude >> shift as usize;
    let sticky = (&magnitude & ((BigInt::from(1) << shift as usize) - 1)) != BigInt::zero();
    let folded = if sticky {
        quotient | BigInt::from(1)
    } else {
        quotient
    };
    let value = folded.to_f64().unwrap_or(f64::INFINITY);
    if value.is_infinite() {
        return Err(Failure::new(
            "OverflowError",
            "integer division result too large for a float",
        ));
    }
    Ok(if negative { -value } else { value })
}
