//! Python's numeric conversions as the interpreter performs them on JSON values: `float(x)`, `int(x)` and
//! `round(x, 2)`.
//!
//! The conversions are specified by CPython 3.12.3 behaviour (`float_from_string_inner`,
//! `_PyUnicode_TransformDecimalAndSpaceToASCII`, `_Py_string_to_number_with_underscores`, `PyLong_FromString`,
//! `float.__round__`); this file re-implements the observable rules, not the C code. Exceptions are returned as
//! [`PyException`] values so a caller can handle some classes (`TypeError`, `ValueError`) and let the others
//! escape, exactly as the Python program does.

use crate::text::CodePointString as PyStr;
use crate::pyvalue::PyValue;
use num_bigint::BigInt;

pub use crate::decimal::{
    float_from_int, int_from_float, int_true_divide, round_to_places, round_to_two_places,
    NumberError as PyException,
};

pub fn float_from_str(original: &PyStr) -> Result<f64, PyException> {
    crate::decimal::float_from_points(original.code_points())
}

pub fn int_from_str(original: &PyStr) -> Result<BigInt, PyException> {
    crate::decimal::int_from_points(original.code_points())
}

/// `float(value)` for a JSON value.
pub fn float_call(value: &PyValue) -> Result<f64, PyException> {
    match value {
        PyValue::Bool(flag) => Ok(f64::from(u8::from(*flag))),
        PyValue::Int(number) => float_from_int(number),
        PyValue::Float(number) => Ok(*number),
        PyValue::Str(text) => float_from_str(text),
        PyValue::Bytes(bytes) => float_from_str(&latin1(bytes)).map_err(|error| {
            PyException::new(
                error.class,
                format!(
                    "could not convert string to float: {}",
                    crate::pyvalue::bytes_repr(bytes)
                ),
            )
        }),
        other => Err(PyException::new(
            "TypeError",
            format!(
                "float() argument must be a string or a real number, not '{}'",
                other.type_name()
            ),
        )),
    }
}

/// `int(value)` for a JSON value.
pub fn int_call(value: &PyValue) -> Result<BigInt, PyException> {
    match value {
        PyValue::Bool(flag) => Ok(BigInt::from(u8::from(*flag))),
        PyValue::Int(number) => Ok(number.clone()),
        PyValue::Float(number) => int_from_float(*number),
        PyValue::Str(text) => int_from_str(text),
        PyValue::Bytes(bytes) => int_from_str(&latin1(bytes)).map_err(|error| {
            if error.message.starts_with("Exceeds the limit") {
                error
            } else {
                PyException::new(
                    error.class,
                    format!(
                        "invalid literal for int() with base 10: {}",
                        crate::pyvalue::bytes_repr(bytes)
                            .chars()
                            .take(200)
                            .collect::<String>()
                    ),
                )
            }
        }),
        other => Err(PyException::new(
            "TypeError",
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                other.type_name()
            ),
        )),
    }
}

/// The bytes as a string of code points 0..=255; `float()` and `int()` of `bytes` accept only ASCII, and every
/// other byte makes the literal invalid either way.
fn latin1(bytes: &[u8]) -> PyStr {
    PyStr::from_code_points(bytes.iter().map(|&b| u32::from(b)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn float_of(text: &str) -> Option<f64> {
        float_from_str(&PyStr::new(text)).ok()
    }

    fn int_of(text: &str) -> Option<String> {
        int_from_str(&PyStr::new(text)).ok().map(|n| n.to_string())
    }

    #[test]
    fn decimal_rounding_matches_fixed_decimal_text() {
        // a deterministic spread: random bit patterns, decimal-looking values, ties and subnormals
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut numbers = vec![
            0.0,
            -0.0,
            0.125,
            2.675,
            0.375,
            5e-324,
            -5e-324,
            1e22,
            1e23,
            f64::MAX,
            0.5,
            1.5,
            2.5,
        ];
        for _ in 0..20000 {
            let bits = next();
            let value = f64::from_bits(bits);
            if value.is_finite() {
                numbers.push(value);
            }
            let decimal = (next() % 2_000_000) as f64 / 1000.0 - 1000.0;
            numbers.push(decimal);
            numbers.push(decimal / 8.0);
            numbers.push(f64::from(next() as u32) / 1e6);
        }
        for number in numbers {
            for places in [0u32, 1, 2, 3, 5, 9, 22, 23, 30] {
                let exact = crate::repr_text::format_fixed_decimal(number, places);
                let reference: f64 = exact.parse().unwrap();
                let rounded = round_to_places(number, places);
                assert_eq!(
                    rounded.to_bits(),
                    reference.to_bits(),
                    "{number:e} at {places}"
                );
            }
        }
    }

    #[test]
    fn float_grammar() {
        assert_eq!(float_of(" 2_0.5 "), Some(20.5));
        assert_eq!(float_of("1e5"), Some(100000.0));
        assert_eq!(float_of(".5"), Some(0.5));
        assert_eq!(float_of("5."), Some(5.0));
        assert_eq!(float_of("1_e5"), None);
        assert_eq!(float_of("1e_5"), None);
        assert_eq!(float_of("1__0"), None);
        assert_eq!(float_of("e5"), None);
        assert_eq!(float_of("1e"), None);
        assert_eq!(float_of("0x10"), None);
        assert_eq!(float_of("- 1"), None);
        assert_eq!(float_of("1e999"), Some(f64::INFINITY));
        assert!(float_of("-NaN").unwrap().is_nan());
        assert_eq!(float_of("iNfInItY"), Some(f64::INFINITY));
        assert_eq!(float_of("infin"), None);
        assert_eq!(float_of("\u{FF12}\u{FF10}"), Some(20.0));
        assert_eq!(float_of("\u{0661}\u{0662}.\u{0665}"), Some(12.5));
        assert_eq!(
            float_of("\u{1c}20\u{1f}"),
            None,
            "ASCII control separators are not whitespace for float()"
        );
        assert_eq!(float_of("\u{a0}1\u{2003}"), Some(1.0));
        assert_eq!(float_of(""), None);
        assert_eq!(float_of("   "), None);
    }

    #[test]
    fn int_grammar() {
        assert_eq!(int_of(" 12 "), Some("12".into()));
        assert_eq!(int_of("+7"), Some("7".into()));
        assert_eq!(int_of("-0"), Some("0".into()));
        assert_eq!(int_of("1_000"), Some("1000".into()));
        assert_eq!(int_of("1__0"), None);
        assert_eq!(int_of("_1"), None);
        assert_eq!(int_of("1_"), None);
        assert_eq!(int_of("- 5"), None);
        assert_eq!(int_of("2.0"), None);
        assert_eq!(int_of("\u{0663}\u{0663}"), Some("33".into()));
        assert_eq!(int_of("007"), Some("7".into()));
        let long = "9".repeat(4301);
        let error = int_from_str(&PyStr::new(&long)).unwrap_err();
        assert!(error.message.starts_with("Exceeds the limit (4300 digits)"));
        assert_eq!(
            int_from_str(&PyStr::new(&format!("{long}x")))
                .unwrap_err()
                .message,
            // CPython cuts the repr in the message to 200 characters (`%.200R`).
            format!(
                "invalid literal for int() with base 10: '{}",
                "9".repeat(199)
            ),
            "an invalid literal is reported before the digit limit"
        );
    }

    #[test]
    fn float_of_ints_rounds_to_nearest_even_and_overflows() {
        let big = BigInt::from(2u8).pow(53) + 1;
        assert_eq!(float_from_int(&big).unwrap(), 9007199254740992.0);
        let max_tie = BigInt::from(2u8).pow(1024) - BigInt::from(2u8).pow(970);
        assert_eq!(float_from_int(&max_tie).unwrap_err().class, "OverflowError");
        assert_eq!(
            float_from_int(&(max_tie - 1)).unwrap(),
            f64::MAX,
            "just below the tie rounds down to the largest double"
        );
    }

    #[test]
    fn int_of_floats_truncates_and_refuses_non_finite() {
        assert_eq!(int_from_float(2.8).unwrap(), BigInt::from(2));
        assert_eq!(int_from_float(-0.8).unwrap(), BigInt::from(0));
        assert_eq!(
            int_from_float(f64::NAN).unwrap_err().message,
            "cannot convert float NaN to integer"
        );
        assert_eq!(
            int_from_float(f64::NEG_INFINITY).unwrap_err().class,
            "OverflowError"
        );
        assert_eq!(int_from_float(1e20).unwrap(), BigInt::from(10u8).pow(20));
    }

    #[test]
    fn round_is_half_even_on_the_exact_value() {
        assert_eq!(round_to_two_places(0.125), 0.12);
        assert_eq!(round_to_two_places(0.375), 0.38);
        assert_eq!(round_to_two_places(0.625), 0.62);
        assert_eq!(round_to_two_places(2.675), 2.67);
        assert_eq!(round_to_two_places(1.005), 1.0);
        assert_eq!(round_to_two_places(1e300), 1e300);
        assert_eq!(round_to_two_places(1e-300), 0.0);
        assert!(round_to_two_places(-1e-9).is_sign_negative());
        assert_eq!(round_to_two_places(f64::INFINITY), f64::INFINITY);
        assert!(round_to_two_places(f64::NAN).is_nan());
        assert_eq!(round_to_two_places(50.0), 50.0);
        assert_eq!(round_to_two_places(5e-324), 0.0);
        assert_eq!(round_to_two_places(f64::MAX), f64::MAX);
    }

    #[test]
    fn integer_true_division_rounds_the_exact_quotient_once() {
        let int = |text: &str| text.parse::<BigInt>().expect("an integer");
        let pow2 = |n: usize| BigInt::from(1) << n;
        let ten = |n: u32| BigInt::from(10u8).pow(n);
        // Expected values are what CPython's `int / int` returns.
        let divide = |a: &BigInt, b: &BigInt| int_true_divide(a, b);
        assert_eq!(divide(&(pow2(53) + 1), &pow2(1128)).unwrap(), 5e-324);
        assert_eq!(divide(&int("1"), &int("3")).unwrap(), 0.3333333333333333);
        assert_eq!(
            divide(&(pow2(53) + 1), &int("1")).unwrap(),
            9007199254740992.0
        );
        assert_eq!(
            divide(&(pow2(53) + 3), &int("1")).unwrap(),
            9007199254740996.0
        );
        assert_eq!(
            divide(&(pow2(54) + 2), &int("4")).unwrap(),
            4503599627370496.0
        );
        assert_eq!(divide(&int("3"), &int("2")).unwrap(), 1.5);
        assert_eq!(divide(&int("-7"), &int("2")).unwrap(), -3.5);
        assert_eq!(divide(&int("7"), &int("-2")).unwrap(), -3.5);
        assert!(divide(&int("0"), &int("5")).unwrap().is_sign_positive());
        assert!(divide(&int("0"), &int("-5")).unwrap().is_sign_negative());
        assert_eq!(
            divide(&pow2(1023), &int("1")).unwrap(),
            8.98846567431158e+307
        );
        assert_eq!(divide(&ten(30), &int("1")).unwrap(), 1e+30);
        assert_eq!(divide(&int("1"), &pow2(1074)).unwrap(), 5e-324);
        assert_eq!(divide(&int("1"), &pow2(1075)).unwrap(), 0.0);
        assert_eq!(divide(&int("3"), &pow2(1075)).unwrap(), 1e-323);
        assert_eq!(divide(&(pow2(52) + 1), &pow2(1126)).unwrap(), 5e-324);
        assert_eq!(divide(&ten(400), &ten(399)).unwrap(), 10.0);
        assert_eq!(divide(&int("5"), &ten(400)).unwrap(), 0.0);
        assert_eq!(divide(&int("-1"), &pow2(1074)).unwrap(), -5e-324);
        assert_eq!(
            divide(
                &int("12345678901234567890123456789"),
                &int("98765432109876543210")
            )
            .unwrap(),
            124999998.8609375
        );
        assert_eq!(
            divide(&(pow2(1024) - pow2(970)), &int("1"))
                .unwrap_err()
                .class,
            "OverflowError"
        );
        assert_eq!(
            divide(&(pow2(1100) + 1), &pow2(30)).unwrap_err().message,
            "integer division result too large for a float"
        );
        assert_eq!(
            divide(&int("1"), &int("0")).unwrap_err().message,
            "division by zero"
        );
    }
}
