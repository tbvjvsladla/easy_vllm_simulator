//! The few Python text operations the module's functions use, as Python defines them.

use crate::thrown::{Done, Thrown};
use agent_runtime_support::decimal::int_from_points;
use agent_runtime_support::text::{is_alphabetic, is_decimal_point, is_digit_point, CodePointString as PyStr};
use agent_runtime_support::pyvalue::{PyValue, Typed};
use num_bigint::BigInt;

/// `str.isdigit()` of one character (decimal digits and the other digit characters such as `²`).
pub fn is_digit(code_point: u32) -> bool {
    is_digit_point(code_point)
}

/// What `\d` of a `str` regular expression matches: `str.isdecimal()` of one character (Unicode `Nd`; `²` is a digit but not a decimal).
pub fn is_decimal(code_point: u32) -> bool {
    is_decimal_point(code_point)
}

/// `str.isalpha()` of one character.
pub fn is_alpha(code_point: u32) -> bool {
    char::from_u32(code_point).is_some_and(is_alphabetic)
}

/// `int(text)` of a text of digits: Unicode decimal digits count, a digit that is not decimal (`²`) is the `ValueError` Python raises.
pub fn int_of_digits(points: &[u32]) -> Done<BigInt> {
    int_from_points(points)
        .map_err(|error| Thrown::builtin(error.class, &error.message))
}

/// `str(value)`: a date prints its ISO date, a datetime its ISO form with a space, everything else as the common `str()` does.
pub fn py_str(value: &PyValue) -> PyStr {
    if let PyValue::Opaque(opaque) = value.peel() {
        match &opaque.typed {
            Typed::Date(iso) => return PyStr::new(iso),
            Typed::DateTime(iso) => return PyStr::new(&iso.replacen('T', " ", 1)),
            _ => {}
        }
    }
    value.display_text()
}

/// `text` with its code points taken from a slice.
pub fn text_of(points: &[u32]) -> PyStr {
    PyStr::from_code_points(points.to_vec())
}
