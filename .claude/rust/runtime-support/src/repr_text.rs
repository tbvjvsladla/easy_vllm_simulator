//! Shared spelling for diagnostics. The std-only helpers serve policy-gate, policy-publisher, hint-publisher and
//! policy-distribution. They use Rust string printability and float exponent spelling (`1e-5`).
//! Use [`exact`] when the caller's diagnostic contract requires Python's Unicode table and numeric spelling.

pub mod exact;

/// `repr(s)` of a `str`.
pub fn repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c if (c as u32) < 0x7f => out.push(c),
            c => {
                let printable = !(c.is_control()
                    || c.is_whitespace()
                    || c.escape_debug().to_string().starts_with("\\u{"));
                if printable {
                    out.push(c);
                } else if (c as u32) <= 0xff {
                    out.push_str(&format!("\\x{:02x}", c as u32));
                } else if (c as u32) <= 0xffff {
                    out.push_str(&format!("\\u{:04x}", c as u32));
                } else {
                    out.push_str(&format!("\\U{:08x}", c as u32));
                }
            }
        }
    }
    out.push(quote);
    out
}

/// `repr(x)` of a finite float: the shortest round trip with a `.0` on whole values (`1.0`, `0.5`); the exponent
/// spelling is Rust's (`1e-5`, `1e16`), not Python's (`1e-05`, `1e+16`).
pub fn repr_float(x: f64) -> String {
    if x.is_nan() {
        "nan".to_string()
    } else if x.is_infinite() {
        if x > 0.0 { "inf" } else { "-inf" }.to_string()
    } else {
        format!("{x:?}")
    }
}

/// Formats a float to exactly `places` decimal places with ties rounded to even.
/// Nonfinite values use `inf`, `-inf`, or `nan` regardless of precision.
///
/// # Panics
///
/// For finite values, panics if `places` exceeds Rust formatting's `u16::MAX` limit.
pub fn format_fixed_decimal(number: f64, places: u32) -> String {
    if number.is_nan() {
        "nan".to_owned()
    } else if number.is_infinite() {
        number.to_string()
    } else {
        let precision = places as usize;
        format!("{number:.precision$}")
    }
}

/// Formats a float with `places` digits after the decimal point and a signed, at least two-digit exponent.
/// Alternate form keeps the decimal point at zero places. Nonfinite values use the fixed-decimal spelling.
///
/// # Panics
///
/// For finite values, panics if `places` exceeds Rust formatting's `u16::MAX` limit.
pub fn format_exponent_decimal(number: f64, places: usize, alternate: bool) -> String {
    if !number.is_finite() {
        return format_fixed_decimal(number, 0);
    }
    let rounded = format!("{number:.places$e}");
    let (mantissa, exponent) = split_exponent(&rounded);
    exponent_decimal(mantissa, exponent, alternate && places == 0)
}

/// Formats a float with the significant digits and exponent rules of Python's lowercase `%g` conversion.
/// Alternate form retains trailing fractional zeros and the conversion's decimal point.
///
/// # Panics
///
/// For finite values, panics if the required number of decimal places exceeds Rust formatting's `u16::MAX` limit.
pub fn format_general_decimal(number: f64, precision: usize, alternate: bool) -> String {
    if !number.is_finite() {
        return format_fixed_decimal(number, 0);
    }
    let significant = precision.max(1);
    if number == 0.0 {
        let places = if alternate { significant - 1 } else { 0 };
        return format!("{number:.places$}");
    }

    // Use the rounded exponent at the notation boundary, including when rounding carries into the next decade.
    let rounded = format!("{number:.*e}", significant - 1);
    let (mantissa, exponent) = split_exponent(&rounded);
    if exponent < -4 || exponent >= significant as i32 {
        let mantissa = if alternate {
            mantissa
        } else {
            trim_fraction_zeros(mantissa)
        };
        exponent_decimal(mantissa, exponent, alternate && significant == 1)
    } else {
        let places = (significant as i32 - 1 - exponent) as usize;
        let mut text = format!("{number:.places$}");
        if alternate && places == 0 {
            text.push('.');
        } else if !alternate {
            text.truncate(trim_fraction_zeros(&text).len());
        }
        text
    }
}

fn split_exponent(rendered: &str) -> (&str, i32) {
    let (mantissa, exponent) = rendered
        .split_once('e')
        .expect("Rust's exponent format has an e");
    (mantissa, exponent.parse().expect("exponent is an integer"))
}

fn exponent_decimal(mantissa: &str, exponent: i32, decimal_point: bool) -> String {
    let point = if decimal_point { "." } else { "" };
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}{point}e{sign}{:02}", exponent.abs())
}

fn trim_fraction_zeros(text: &str) -> &str {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn str_quotes_and_escapes() {
        assert_eq!(repr_str("abc"), "'abc'");
        assert_eq!(repr_str("it's"), "\"it's\"");
        assert_eq!(repr_str("a\"b'c"), "'a\"b\\'c'");
        assert_eq!(repr_str("a\\b\nc\t"), "'a\\\\b\\nc\\t'");
        assert_eq!(repr_str("\u{1}\u{7f}"), "'\\x01\\x7f'");
        assert_eq!(repr_str("한글"), "'한글'");
    }

    #[test]
    fn fixed_decimal_limits_and_nonfinite_spelling() {
        let limit = u32::from(u16::MAX);
        let text = format_fixed_decimal(-0.125, limit);
        assert_eq!(text.len(), limit as usize + 3);
        assert!(text.starts_with("-0.125"));
        assert!(text[6..].bytes().all(|digit| digit == b'0'));
        assert_eq!(format_fixed_decimal(f64::NEG_INFINITY, limit + 1), "-inf");
        assert_eq!(format_fixed_decimal(-f64::NAN, limit + 1), "nan");
    }

    #[test]
    #[should_panic(expected = "Formatting argument out of range")]
    fn finite_fixed_decimal_panics_past_the_formatting_limit() {
        format_fixed_decimal(1.0, u32::from(u16::MAX) + 1);
    }

    #[test]
    fn floats() {
        assert_eq!(repr_float(0.5), "0.5");
        assert_eq!(repr_float(1.0), "1.0");
        assert_eq!(repr_float(-12.25), "-12.25");
    }
}
