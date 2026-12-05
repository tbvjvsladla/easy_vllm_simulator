//! Exact scalar conversions used by recipe calculations and argument boundaries.

use crate::error::{Error, ErrorKind};
use agent_runtime_support::decimal::{float_from_int, NumberError};
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive, Zero};

pub type Res<T> = Result<T, Error>;

pub fn exception(error: NumberError) -> Error {
    Error::from(error)
}

pub fn big(value: i64) -> BigInt {
    BigInt::from(value)
}

/// `float(integer)`: `OverflowError` beyond the double range.
pub fn float_of_int(value: &BigInt) -> Res<f64> {
    float_from_int(value).map_err(exception)
}

/// `KeyError(key)`.
pub fn missing_key(key: &str) -> Error {
    Error::new(
        ErrorKind::MissingKey,
        agent_runtime_support::repr_text::exact::repr_str(key),
    )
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
        return Err(Error::new(
            ErrorKind::Overflow,
            "integer division result too large for a float",
        ));
    }
    Ok(if negative { -value } else { value })
}

/// Reconstruct the UTF-8 text matched by a code-point parser.
pub(crate) fn points_to_text(points: impl IntoIterator<Item = u32>) -> String {
    points
        .into_iter()
        .map(|point| char::from_u32(point).expect("UTF-8 code point"))
        .collect()
}
