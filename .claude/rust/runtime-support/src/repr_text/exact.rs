//! The quoting and float spelling shared by the schema and code-point value renderers.

use crate::label_case::is_new_case_boundary;
use serde_json::Value;

/// Format scalar text with the same escaping as the code-point renderer.
pub fn repr_str(text: &str) -> String {
    repr_code_points(text.chars().map(u32::from), text.len())
}

/// Render a JSON value with the established diagnostic spelling, in object insertion order.
pub fn repr_value(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(number) => match (number.as_i64(), number.as_u64()) {
            (Some(n), _) => n.to_string(),
            (None, Some(n)) => n.to_string(),
            _ => float_repr(number.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(text) => repr_str(text),
        Value::Array(items) => {
            format!(
                "[{}]",
                items.iter().map(repr_value).collect::<Vec<_>>().join(", ")
            )
        }
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, value)| format!("{}: {}", repr_str(key), repr_value(value)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

pub fn repr_code_points(
    points: impl Iterator<Item = u32> + Clone,
    capacity: usize,
) -> String {
    let has_single = points.clone().any(|point| point == u32::from('\''));
    let has_double = points.clone().any(|point| point == u32::from('"'));
    let quote = if has_single && !has_double { '"' } else { '\'' };
    let mut out = String::with_capacity(capacity + 2);
    out.push(quote);
    for point in points {
        match point {
            0x5C => out.push_str("\\\\"),
            0x09 => out.push_str("\\t"),
            0x0A => out.push_str("\\n"),
            0x0D => out.push_str("\\r"),
            p if p == quote as u32 => {
                out.push('\\');
                out.push(quote);
            }
            p if p < 0x20 || p == 0x7F => out.push_str(&format!("\\x{p:02x}")),
            p if p < 0x7F => out.push(char::from(p as u8)),
            p => match char::from_u32(p) {
                Some(character) if is_printable(character) => out.push(character),
                _ => out.push_str(&escape_non_printable(p)),
            },
        }
    }
    out.push(quote);
    out
}

fn is_printable(character: char) -> bool {
    // Keep Unicode 15's printable script fillers and variation selectors in filenames (S5 repr-classification.log).
    if matches!(
        character,
        '\u{34f}'
            | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180d}'
            | '\u{180f}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{ffa0}'
            | '\u{e0100}'..='\u{e01ef}'
    ) {
        return true;
    }
    // A preceding character lets Rust display a combining mark in context.
    let mut bytes = [b'a'; 5];
    let end = 1 + character.encode_utf8(&mut bytes[1..]).len();
    let text = std::str::from_utf8(&bytes[..end]).expect("encoded scalar");
    !is_new_case_boundary(character) && text.escape_debug().nth(1) == Some(character)
}

fn escape_non_printable(point: u32) -> String {
    if point < 0x100 {
        format!("\\x{point:02x}")
    } else if point < 0x10000 {
        format!("\\u{point:04x}")
    } else {
        format!("\\U{point:08x}")
    }
}

/// Digits and decimal exponent of a finite positive double in scientific form, as `format!("{:.*e}")` renders it.
fn scientific_digits(magnitude: f64, precision: usize) -> (String, i32) {
    let text = format!("{magnitude:.precision$e}");
    let (mantissa, exponent) = text.split_once('e').expect("{:e} always has an exponent");
    (
        mantissa.chars().filter(|c| c.is_ascii_digit()).collect(),
        exponent.parse().expect("exponent is an integer"),
    )
}

/// Python's `repr` takes, among the shortest digit strings that read back as the same double, the one closest to
/// the exact value and, when two are equally close (the exact value ends in a 5 right after them), the one with
/// the even last digit: `repr(2175058994972888.25)` is `2175058994972888.2`. Rust's shortest formatter breaks that
/// tie upward (`...8.3`). `digits` is Rust's shortest form; the Python choice is returned.
fn settle_exact_tie(magnitude: f64, digits: &str, exponent: i32) -> Option<(String, i32)> {
    if !tie_possible(magnitude) {
        return None;
    }
    Some(settle_exact_tie_unfiltered(
        magnitude,
        digits.to_string(),
        exponent,
    ))
}

/// A tie needs the exact value to be a decimal of at most 18 significant digits. With `m` the odd part of the mantissa
/// and `e` the matching binary exponent (value = m·2^e): for `e < -40` the digits of `m·5^-e` (odd, 28 or more digits,
/// no trailing zeros) are all significant; for `e > 120` the digits of `2^(e-22)` (at least 29 digits) are, after the at
/// most 22 trailing zeros `m` can contribute. Either way far more than 18, so no tie and nothing to settle.
fn tie_possible(magnitude: f64) -> bool {
    let bits = magnitude.to_bits();
    let exponent_bits = ((bits >> 52) & 0x7FF) as i64;
    let fraction = bits & ((1u64 << 52) - 1);
    let (mantissa, exponent) = if exponent_bits == 0 {
        (fraction, -1074)
    } else {
        (fraction | (1u64 << 52), exponent_bits - 1075)
    };
    if mantissa == 0 {
        return false;
    }
    let odd_exponent = exponent + i64::from(mantissa.trailing_zeros());
    (-40..=120).contains(&odd_exponent)
}

fn settle_exact_tie_unfiltered(magnitude: f64, digits: String, exponent: i32) -> (String, i32) {
    let length = digits.len();
    let (wide, wide_exponent) = scientific_digits(magnitude, length);
    if wide.len() != length + 1 || !wide.ends_with('5') {
        return (digits, exponent);
    }
    // Only an expansion that stops right after that 5 is a tie; a double has at most 767 significant digits.
    let (exact, _) = scientific_digits(magnitude, 800);
    if exact[length + 1..].bytes().any(|digit| digit != b'0') {
        return (digits, exponent);
    }
    let lower = &wide[..length];
    let mut chosen = lower.to_string();
    let mut chosen_exponent = wide_exponent;
    if (lower.as_bytes()[length - 1] - b'0') % 2 == 1 {
        let mut bytes = lower.as_bytes().to_vec();
        let mut index = length;
        loop {
            if index == 0 {
                bytes.insert(0, b'1');
                bytes.truncate(length);
                chosen_exponent += 1;
                break;
            }
            index -= 1;
            if bytes[index] == b'9' {
                bytes[index] = b'0';
            } else {
                bytes[index] += 1;
                break;
            }
        }
        chosen = String::from_utf8(bytes).expect("ASCII digits");
    }
    let trimmed = chosen.trim_end_matches('0');
    let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
    let reads_back = format!("{trimmed}e{}", chosen_exponent - (trimmed.len() as i32 - 1))
        .parse::<f64>()
        .is_ok_and(|value| value == magnitude);
    if reads_back {
        (trimmed.to_string(), chosen_exponent)
    } else {
        (digits, exponent)
    }
}

/// Python `repr(float)`: shortest round-trip digits, exponent form outside `1e-4 <= |x| < 1e16`.
pub fn float_repr(number: f64) -> String {
    use std::fmt::Write;
    if number.is_nan() {
        return "nan".to_string();
    }
    if number.is_infinite() {
        return if number > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    if number == 0.0 {
        return if number.is_sign_negative() {
            "-0.0"
        } else {
            "0.0"
        }
        .to_string();
    }
    // Rust's shortest digits, written to the stack: at most 17 digits, a point and an exponent
    let mut scientific = StackText::default();
    write!(scientific, "{:e}", number.abs()).expect("fits: 17 digits, point, exponent");
    let (mantissa, exponent) = scientific
        .as_str()
        .split_once('e')
        .expect("{:e} always has an exponent");
    let mut exponent: i32 = exponent.parse().expect("exponent is an integer");
    let mut digits = StackText::default();
    for digit in mantissa.chars().filter(char::is_ascii_digit) {
        digits.push(digit);
    }
    let settled;
    let mut digits = digits.as_str();
    if let Some((text, adjusted)) = settle_exact_tie(number.abs(), digits, exponent) {
        settled = text;
        digits = &settled;
        exponent = adjusted;
    }
    let mut out = String::with_capacity(32);
    if number < 0.0 {
        out.push('-');
    }
    if !(-4..16).contains(&exponent) {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if exponent < 0 { '-' } else { '+' });
        write!(out, "{:02}", exponent.abs())
            .expect("formatting an exponent into a String cannot fail");
    } else if exponent >= 0 {
        let integer_len = exponent as usize + 1;
        if digits.len() <= integer_len {
            out.push_str(digits);
            out.extend(std::iter::repeat_n('0', integer_len - digits.len()));
            out.push_str(".0");
        } else {
            out.push_str(&digits[..integer_len]);
            out.push('.');
            out.push_str(&digits[integer_len..]);
        }
    } else {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-exponent - 1) as usize));
        out.push_str(digits);
    }
    out
}

/// A short ASCII text on the stack (at most 40 bytes), for formatting without an allocation.
struct StackText {
    bytes: [u8; 40],
    len: usize,
}

impl Default for StackText {
    fn default() -> Self {
        StackText {
            bytes: [0; 40],
            len: 0,
        }
    }
}

impl StackText {
    fn push(&mut self, c: char) {
        self.bytes[self.len] = c as u8;
        self.len += 1;
    }

    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len]).expect("ASCII")
    }
}

impl std::fmt::Write for StackText {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        let end = self.len + text.len();
        if end > self.bytes.len() {
            return Err(std::fmt::Error);
        }
        self.bytes[self.len..end].copy_from_slice(text.as_bytes());
        self.len = end;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn float_repr_reference(number: f64) -> String {
        if number.is_nan() {
            return "nan".to_string();
        }
        if number.is_infinite() {
            return if number > 0.0 { "inf" } else { "-inf" }.to_string();
        }
        if number == 0.0 {
            return if number.is_sign_negative() {
                "-0.0"
            } else {
                "0.0"
            }
            .to_string();
        }
        let scientific = format!("{:e}", number.abs());
        let (mantissa, exponent) = scientific
            .split_once('e')
            .expect("{:e} always has an exponent");
        let exponent: i32 = exponent.parse().expect("exponent is an integer");
        let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
        let (digits, exponent) = settle_exact_tie_unfiltered(number.abs(), digits, exponent);
        let sign = if number < 0.0 { "-" } else { "" };
        if !(-4..16).contains(&exponent) {
            let fraction = if digits.len() > 1 {
                format!(".{}", &digits[1..])
            } else {
                String::new()
            };
            let exponent_sign = if exponent < 0 { '-' } else { '+' };
            return format!(
                "{sign}{}{fraction}e{exponent_sign}{:02}",
                &digits[..1],
                exponent.abs()
            );
        }
        if exponent >= 0 {
            let integer_len = exponent as usize + 1;
            if digits.len() <= integer_len {
                format!("{sign}{digits}{}.0", "0".repeat(integer_len - digits.len()))
            } else {
                format!(
                    "{sign}{}.{}",
                    &digits[..integer_len],
                    &digits[integer_len..]
                )
            }
        } else {
            format!("{sign}0.{}{digits}", "0".repeat((-exponent - 1) as usize))
        }
    }

    #[test]
    fn float_repr_equals_the_allocating_reference() {
        let mut state = 0x1234_5678_9ABC_DEF1u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut numbers = vec![
            0.1,
            1.5,
            100.0,
            1e16,
            1e15,
            1e-4,
            1e-5,
            123456789012345680.0,
            5e-324,
            f64::MAX,
            f64::MIN_POSITIVE,
            8700235979891553.0 / 4.0,
            2.675,
            0.30000000000000004,
            -0.0,
            0.0,
            1e22,
            1e23,
            273.0,
            12.6,
        ];
        for _ in 0..40000 {
            let value = f64::from_bits(next());
            if value.is_finite() {
                numbers.push(value);
                numbers.push(-value);
            }
            numbers.push((next() % 100_000) as f64 / 100.0);
            numbers.push((next() % 1_000_000) as f64 * 2f64.powi((next() % 120) as i32 - 60));
        }
        for number in numbers {
            assert_eq!(
                float_repr(number),
                float_repr_reference(number),
                "{number:e}"
            );
        }
    }

    #[test]
    fn skipping_impossible_ties_changes_nothing() {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut numbers = vec![
            8700235979891553.0 / 4.0,
            0.5,
            0.25,
            1e22,
            1e23,
            5e-324,
            2f64.powi(80),
            2f64.powi(-60),
            273.0,
            12.6,
        ];
        for _ in 0..30000 {
            let value = f64::from_bits(next());
            if value.is_finite() {
                numbers.push(value.abs());
            }
            // dyadic values with few significant bits: where ties live
            let bits = (next() % (1 << 20)) as f64;
            numbers.push(bits * 2f64.powi((next() % 90) as i32 - 50));
            numbers.push((next() >> 11) as f64 * 2f64.powi(-((next() % 12) as i32)));
        }
        for number in numbers {
            if number == 0.0 || !number.is_finite() {
                continue;
            }
            let scientific = format!("{:e}", number);
            let (mantissa, exp) = scientific.split_once('e').unwrap();
            let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
            let exp: i32 = exp.parse().unwrap();
            let full = settle_exact_tie_unfiltered(number, digits.clone(), exp);
            assert_eq!(
                settle_exact_tie(number, &digits, exp).unwrap_or((digits, exp)),
                full,
                "{number:e}"
            );
        }
    }
}
