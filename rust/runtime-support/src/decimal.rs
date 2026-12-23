//! Pinned Unicode decimal and digit classifications for numeric text boundaries.

pub use num_bigint::BigInt;
use num_traits::{FromPrimitive, ToPrimitive};
use std::fmt;

/// Default limit on the number of digits of a decimal integer at a text boundary.
pub const MAX_INT_DIGITS: usize = 4300;

/// Parse a signed decimal integer with the wire boundary's whitespace and underscore rules.
pub fn parse_integer(text: &str, max_digits: usize) -> Option<BigInt> {
    let text = text.trim();
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let mut ascii = Vec::with_capacity(digits.len().min(max_digits));
    let mut previous_digit = false;
    for scalar in digits.chars() {
        if scalar == '_' && previous_digit {
            previous_digit = false;
        } else {
            ascii.push(b'0' + digit_value(scalar)?);
            if ascii.len() > max_digits {
                return None;
            }
            previous_digit = true;
        }
    }
    if !previous_digit {
        return None;
    }
    let value = BigInt::parse_bytes(&ascii, 10)?;
    Some(if negative { -value } else { value })
}

/// Unicode decimal value. Each range starts at zero and holds whole runs of ten digits.
pub fn digit_value(scalar: char) -> Option<u8> {
    let point = u32::from(scalar);
    let at = DECIMAL_DIGITS.partition_point(|&(_, last)| last < point);
    let &(first, _) = DECIMAL_DIGITS.get(at)?;
    (point >= first).then(|| ((point - first) % 10) as u8)
}

/// The decimal class used by the existing regex and number conversion boundaries.
pub fn is_decimal(scalar: char) -> bool {
    digit_value(scalar).is_some()
}

/// The wider digit class, including superscripts and other non-decimal digits.
pub fn is_digit(scalar: char) -> bool {
    is_decimal(scalar) || crate::in_ranges(DIGIT_ONLY, scalar.into())
}

// Generated data from CPython 3.12.3, Unicode 15.0.0. See notices/NOTICE.md.
// Decimal ranges from gen_unicode_tables.py (str.isdecimal).
const DECIMAL_DIGITS: &[(u32, u32)] = &[
    (0x30, 0x39),
    (0x660, 0x669),
    (0x6F0, 0x6F9),
    (0x7C0, 0x7C9),
    (0x966, 0x96F),
    (0x9E6, 0x9EF),
    (0xA66, 0xA6F),
    (0xAE6, 0xAEF),
    (0xB66, 0xB6F),
    (0xBE6, 0xBEF),
    (0xC66, 0xC6F),
    (0xCE6, 0xCEF),
    (0xD66, 0xD6F),
    (0xDE6, 0xDEF),
    (0xE50, 0xE59),
    (0xED0, 0xED9),
    (0xF20, 0xF29),
    (0x1040, 0x1049),
    (0x1090, 0x1099),
    (0x17E0, 0x17E9),
    (0x1810, 0x1819),
    (0x1946, 0x194F),
    (0x19D0, 0x19D9),
    (0x1A80, 0x1A89),
    (0x1A90, 0x1A99),
    (0x1B50, 0x1B59),
    (0x1BB0, 0x1BB9),
    (0x1C40, 0x1C49),
    (0x1C50, 0x1C59),
    (0xA620, 0xA629),
    (0xA8D0, 0xA8D9),
    (0xA900, 0xA909),
    (0xA9D0, 0xA9D9),
    (0xA9F0, 0xA9F9),
    (0xAA50, 0xAA59),
    (0xABF0, 0xABF9),
    (0xFF10, 0xFF19),
    (0x104A0, 0x104A9),
    (0x10D30, 0x10D39),
    (0x11066, 0x1106F),
    (0x110F0, 0x110F9),
    (0x11136, 0x1113F),
    (0x111D0, 0x111D9),
    (0x112F0, 0x112F9),
    (0x11450, 0x11459),
    (0x114D0, 0x114D9),
    (0x11650, 0x11659),
    (0x116C0, 0x116C9),
    (0x11730, 0x11739),
    (0x118E0, 0x118E9),
    (0x11950, 0x11959),
    (0x11C50, 0x11C59),
    (0x11D50, 0x11D59),
    (0x11DA0, 0x11DA9),
    (0x11F50, 0x11F59),
    (0x16A60, 0x16A69),
    (0x16AC0, 0x16AC9),
    (0x16B50, 0x16B59),
    (0x1D7CE, 0x1D7FF),
    (0x1E140, 0x1E149),
    (0x1E2F0, 0x1E2F9),
    (0x1E4F0, 0x1E4F9),
    (0x1E950, 0x1E959),
    (0x1FBF0, 0x1FBF9),
];

// Non-decimal digits from the benchmark supplement verified in D118 (str.isdigit).
const DIGIT_ONLY: &[(u32, u32)] = &[
    (0xB2, 0xB3),
    (0xB9, 0xB9),
    (0x1369, 0x1371),
    (0x19DA, 0x19DA),
    (0x2070, 0x2070),
    (0x2074, 0x2079),
    (0x2080, 0x2089),
    (0x2460, 0x2468),
    (0x2474, 0x247C),
    (0x2488, 0x2490),
    (0x24EA, 0x24EA),
    (0x24F5, 0x24FD),
    (0x24FF, 0x24FF),
    (0x2776, 0x277E),
    (0x2780, 0x2788),
    (0x278A, 0x2792),
    (0x10A40, 0x10A43),
    (0x10E60, 0x10E68),
    (0x11052, 0x1105A),
    (0x1F100, 0x1F10A),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NumberErrorKind {
    Type,
    Value,
    Overflow,
    ZeroDivision,
    Other(&'static str),
}

impl NumberErrorKind {
    fn class(self) -> &'static str {
        match self {
            Self::Type => "TypeError",
            Self::Value => "ValueError",
            Self::Overflow => "OverflowError",
            Self::ZeroDivision => "ZeroDivisionError",
            Self::Other(class) => class,
        }
    }
}

/// A Python exception: its class name and `str(exception)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NumberError {
    kind: NumberErrorKind,
    pub class: &'static str,
    pub message: String,
}

impl NumberError {
    /// Accepts a compatibility class label supplied by a caller outside the numeric helpers.
    pub fn new(class: &'static str, message: impl Into<String>) -> Self {
        let kind = match class {
            "TypeError" => NumberErrorKind::Type,
            "ValueError" => NumberErrorKind::Value,
            "OverflowError" => NumberErrorKind::Overflow,
            "ZeroDivisionError" => NumberErrorKind::ZeroDivision,
            other => NumberErrorKind::Other(other),
        };
        Self::with_kind(kind, message)
    }

    fn with_kind(kind: NumberErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            class: kind.class(),
            message: message.into(),
        }
    }

    /// The exceptions `except (TypeError, ValueError)` catches.
    pub fn is_type_or_value_error(&self) -> bool {
        matches!(self.kind, NumberErrorKind::Type | NumberErrorKind::Value)
    }
}

impl fmt::Display for NumberError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.message.is_empty() {
            // Python prints just the class name when `str(exception)` is empty (e.g. `MemoryError`).
            f.write_str(self.class)
        } else {
            write!(f, "{}: {}", self.class, self.message)
        }
    }
}

impl std::error::Error for NumberError {}

/// `_PyUnicode_TransformDecimalAndSpaceToASCII`: how `float(str)` and `int(str)` see their argument. ASCII text is
/// used as is; otherwise characters above U+007E become a space (Unicode whitespace), an ASCII digit (Unicode
/// decimal digit) or `?`, which ends the text because nothing after it can make the literal valid.
fn transform_decimal_and_space(points: impl Iterator<Item = u32> + Clone) -> Vec<u8> {
    if points.clone().all(|point| point < 128) {
        return points.map(|point| point as u8).collect();
    }
    let mut out = Vec::with_capacity(points.size_hint().0);
    for point in points {
        if point < 127 {
            out.push(point as u8);
        } else if char::from_u32(point).is_some_and(char::is_whitespace) {
            out.push(b' ');
        } else if let Some(digit) = char::from_u32(point).and_then(digit_value).map(u32::from) {
            out.push(b'0' + digit as u8);
        } else {
            out.push(b'?');
            break;
        }
    }
    out
}

/// `Py_ISSPACE`: the C-locale whitespace of byte strings (not the Unicode `isspace`).
fn is_ascii_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

fn float_value_error(original: impl Iterator<Item = u32> + Clone) -> NumberError {
    NumberError::with_kind(
        NumberErrorKind::Value,
        format!(
            "could not convert string to float: {}",
            crate::repr_text::exact::repr_code_points(original, 0)
        ),
    )
}

/// `_Py_string_to_number_with_underscores`: an underscore is allowed only between two ASCII digits, and the text
/// must not hold NUL. Returns the text without underscores.
fn remove_underscores(text: &[u8]) -> Option<Vec<u8>> {
    if text.contains(&0) {
        return None;
    }
    if !text.contains(&b'_') {
        return Some(text.to_vec());
    }
    let mut out = Vec::with_capacity(text.len());
    let mut previous = 0u8;
    for &byte in text {
        if byte == b'_' {
            if !previous.is_ascii_digit() {
                return None;
            }
        } else {
            if previous == b'_' && !byte.is_ascii_digit() {
                return None;
            }
            out.push(byte);
        }
        previous = byte;
    }
    if previous == b'_' {
        return None;
    }
    Some(out)
}

/// `float(str)`.
pub fn float_from_points(original: &[u32]) -> Result<f64, NumberError> {
    float_from_code_points(original.iter().copied())
}

pub fn float_from_text(original: &str) -> Result<f64, NumberError> {
    float_from_code_points(original.chars().map(u32::from))
}

pub fn float_from_code_points(
    original: impl Iterator<Item = u32> + Clone,
) -> Result<f64, NumberError> {
    let invalid = || float_value_error(original.clone());
    let ascii = transform_decimal_and_space(original.clone());
    let cleaned = remove_underscores(&ascii).ok_or_else(invalid)?;
    let start = cleaned
        .iter()
        .position(|&byte| !is_ascii_space(byte))
        .ok_or_else(invalid)?;
    let end = cleaned
        .iter()
        .rposition(|&byte| !is_ascii_space(byte))
        .map_or(start, |last| last + 1);
    parse_float_literal(&cleaned[start..end]).ok_or_else(invalid)
}

/// The grammar `PyOS_string_to_double` accepts for the whole text: an optional sign, then `inf`, `infinity`,
/// `nan` (any case) or decimal digits with an optional fraction and exponent.
fn parse_float_literal(text: &[u8]) -> Option<f64> {
    let (negative, body) = match text.first()? {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    let word = body.to_ascii_lowercase();
    if word == b"inf" || word == b"infinity" {
        return Some(if negative {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    if word == b"nan" {
        return Some(f64::NAN);
    }
    let digits = |from: usize| {
        body[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let integer = digits(0);
    let mut index = integer;
    let mut fraction = 0;
    if body.get(index) == Some(&b'.') {
        fraction = digits(index + 1);
        index += 1 + fraction;
    }
    if integer + fraction == 0 {
        return None;
    }
    if matches!(body.get(index), Some(b'e' | b'E')) {
        let mut after = index + 1;
        if matches!(body.get(after), Some(b'+' | b'-')) {
            after += 1;
        }
        let exponent = digits(after);
        if exponent == 0 {
            return None;
        }
        index = after + exponent;
    }
    if index != body.len() {
        return None;
    }
    let magnitude: f64 = std::str::from_utf8(body).ok()?.parse().ok()?;
    Some(if negative { -magnitude } else { magnitude })
}

/// `float(int)`: correctly rounded, `OverflowError` when the value does not fit a double.
pub fn float_from_int(number: &BigInt) -> Result<f64, NumberError> {
    match number.to_f64() {
        Some(value) if value.is_finite() => Ok(value),
        _ => Err(NumberError::with_kind(
            NumberErrorKind::Overflow,
            "int too large to convert to float",
        )),
    }
}

fn int_value_error(original: impl Iterator<Item = u32> + Clone) -> NumberError {
    NumberError::with_kind(
        NumberErrorKind::Value,
        // CPython formats the argument with `%.200R`: the repr is cut to 200 characters.
        format!(
            "invalid literal for int() with base 10: {}",
            crate::repr_text::exact::repr_code_points(original, 0)
                .chars()
                .take(200)
                .collect::<String>()
        ),
    )
}

/// `int(str)` in base 10: surrounding ASCII whitespace, one sign, digits with single underscores between them.
/// A literal with more than 4300 digits is refused, but only once it is otherwise valid.
pub fn int_from_points(original: &[u32]) -> Result<BigInt, NumberError> {
    int_from_code_points(original.iter().copied())
}

pub fn int_from_text(original: &str) -> Result<BigInt, NumberError> {
    int_from_code_points(original.chars().map(u32::from))
}

pub fn int_from_code_points(
    original: impl Iterator<Item = u32> + Clone,
) -> Result<BigInt, NumberError> {
    let invalid = || int_value_error(original.clone());
    let ascii = transform_decimal_and_space(original.clone());
    let mut index = ascii
        .iter()
        .position(|&byte| !is_ascii_space(byte))
        .ok_or_else(invalid)?;
    let negative = ascii[index] == b'-';
    if matches!(ascii[index], b'+' | b'-') {
        index += 1;
    }
    let mut digits: Vec<u8> = Vec::new();
    let mut previous = 0u8;
    while let Some(&byte) = ascii.get(index) {
        if byte == b'_' {
            if !previous.is_ascii_digit() {
                return Err(invalid());
            }
        } else if byte.is_ascii_digit() {
            digits.push(byte);
        } else {
            break;
        }
        previous = byte;
        index += 1;
    }
    if digits.is_empty() || previous == b'_' {
        return Err(invalid());
    }
    if ascii[index..].iter().any(|&byte| !is_ascii_space(byte)) {
        return Err(invalid());
    }
    if digits.len() > MAX_INT_DIGITS {
        return Err(NumberError::with_kind(
            NumberErrorKind::Value,
            format!(
                "Exceeds the limit ({MAX_INT_DIGITS} digits) for integer string conversion: value has {} digits; use sys.set_int_max_str_digits() to increase the limit",
                digits.len()
            ),
        ));
    }
    let magnitude = BigInt::parse_bytes(&digits, 10).ok_or_else(invalid)?;
    Ok(if negative { -magnitude } else { magnitude })
}

/// `int(float)`: truncation toward zero, exact for any finite double.
pub fn int_from_float(number: f64) -> Result<BigInt, NumberError> {
    if number.is_nan() {
        return Err(NumberError::with_kind(
            NumberErrorKind::Value,
            "cannot convert float NaN to integer",
        ));
    }
    BigInt::from_f64(number).ok_or_else(|| {
        NumberError::with_kind(
            NumberErrorKind::Overflow,
            "cannot convert float infinity to integer",
        )
    })
}

/// Python `a / b` for two integers (CPython's `long_true_divide`): the exact quotient rounded **once**, half to even, at the
/// precision of the double it lands in (a subnormal result keeps fewer bits). A quotient too large for a double is an
/// `OverflowError`; `0 / -n` is `-0.0`.
///
/// Dividing in floating point instead (convert, divide, rescale) rounds twice, and for a quotient near the subnormal range
/// that second rounding can turn a positive value into zero.
pub fn int_true_divide(numerator: &BigInt, denominator: &BigInt) -> Result<f64, NumberError> {
    use num_traits::{Signed, Zero};
    if denominator.is_zero() {
        return Err(NumberError::with_kind(
            NumberErrorKind::ZeroDivision,
            "division by zero",
        ));
    }
    let negative = numerator.is_negative() != denominator.is_negative();
    let signed = |value: f64| if negative { -value } else { value };
    let (a, b) = (numerator.abs(), denominator.abs());
    if a.is_zero() {
        return Ok(signed(0.0));
    }
    let overflow = || {
        NumberError::with_kind(
            NumberErrorKind::Overflow,
            "integer division result too large for a float",
        )
    };
    // The quotient lies in [2^e, 2^(e+1)).
    let guess = a.bits() as i64 - b.bits() as i64;
    let at_least = if guess >= 0 {
        a >= (&b << guess as usize)
    } else {
        (&a << (-guess) as usize) >= b
    };
    let exponent = if at_least { guess } else { guess - 1 };
    if exponent >= 1024 {
        return Err(overflow());
    }
    // The result is a multiple of 2^k: 53 significant bits, or fewer once the exponent is below the normal range.
    let k = (exponent - 52).max(-1074);
    let (numerator, divisor) = if k >= 0 {
        (a, &b << k as usize)
    } else {
        (&a << (-k) as usize, b)
    };
    let mut quotient = &numerator / &divisor;
    let twice_remainder = (&numerator % &divisor) << 1usize;
    let odd = (&quotient & BigInt::from(1)) == BigInt::from(1);
    if twice_remainder > divisor || (twice_remainder == divisor && odd) {
        quotient += 1;
    }
    let units = quotient.to_u64().expect("at most 2^53 units");
    // `units * 2^k` is exactly representable (or overflows): scale in two exact steps.
    let half = k / 2;
    let value = (units as f64) * 2f64.powi(half as i32) * 2f64.powi((k - half) as i32);
    if value.is_infinite() {
        return Err(overflow());
    }
    Ok(signed(value))
}

/// Python `round(number, 2)`; see [`round_to_places`].
pub fn round_to_two_places(number: f64) -> f64 {
    round_to_places(number, 2)
}

/// Python `round(number, places)` for a small positive `places`: the double nearest to the exact value rounded
/// half-to-even at that many decimals.
///
/// Python does not scale and round; it rounds the exact decimal expansion of the double (so `round(2.675, 2)` is
/// `2.67` because the double is below the tie, and `round(0.125, 2)` is `0.12` because it is exactly a tie), then
/// converts the decimal string back with correct rounding. The common case uses exact integer arithmetic.
pub fn round_to_places(number: f64, places: u32) -> f64 {
    if !number.is_finite() {
        return number;
    }
    let (negative, mantissa, exponent) = decompose(number);
    if let Some((units, unit)) = scaled_units(mantissa, exponent, places) {
        // `units / 10^places` of two exactly representable numbers is the correctly rounded decimal value (the
        // classic exact-operand division); the sign is symmetric, so -0.0 and tiny negatives stay negative zero
        if units < (1u128 << 53) && unit <= 10_000_000_000_000_000_000_000 {
            let value = units as f64 / unit as f64;
            return if negative { -value } else { value };
        }
    }
    crate::repr_text::format_fixed_decimal(number, places)
        .parse()
        .expect("a decimal literal parses")
}

/// Sign, mantissa and binary exponent of a finite double: `number = ±mantissa × 2^exponent` exactly (subnormals have
/// no implicit leading one).
fn decompose(number: f64) -> (bool, u64, i64) {
    let bits = number.to_bits();
    let exponent_bits = ((bits >> 52) & 0x7FF) as i64;
    let fraction = bits & ((1u64 << 52) - 1);
    if exponent_bits == 0 {
        (bits >> 63 == 1, fraction, -1074)
    } else {
        (
            bits >> 63 == 1,
            fraction | (1u64 << 52),
            exponent_bits - 1075,
        )
    }
}

/// `round-half-even(mantissa × 2^exponent × 10^places)` and `10^places` in 128-bit arithmetic, or `None` when the
/// fixed-decimal scaling does not fit in 128 bits.
fn scaled_units(mantissa: u64, exponent: i64, places: u32) -> Option<(u128, u128)> {
    if places > 22 {
        return None;
    }
    let unit = 10u128.pow(places);
    let scaled = u128::from(mantissa) * unit;
    let units = if exponent >= 0 {
        let shift = u32::try_from(exponent).ok()?;
        if shift > scaled.leading_zeros() {
            return None;
        }
        scaled << shift
    } else {
        let shift = u32::try_from(-exponent).ok()?;
        if shift >= 128 {
            // below one unit in the last place by a wide margin: no tie is possible, it rounds to zero
            0
        } else {
            let quotient = scaled >> shift;
            let remainder = scaled - (quotient << shift);
            let twice = remainder << 1;
            let divisor = 1u128 << shift;
            let round_up = twice > divisor || (twice == divisor && quotient & 1 == 1);
            quotient + u128::from(round_up)
        }
    };
    Some((units, unit))
}
