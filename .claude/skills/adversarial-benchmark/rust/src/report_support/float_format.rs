//! Percent conversions for the single float argument accepted by reporting's `fnum`.
//! Layout, width, and precision use Python code points so literal text retains lone surrogates.
use crate::error::ErrorKind;

use crate::campaign_record::RecordNumber;
use crate::guidellm::Failure;
use agent_runtime_support::repr_text::exact::float_repr;
use agent_runtime_support::repr_text::{
    format_exponent_decimal, format_fixed_decimal, format_general_decimal,
};

#[derive(Clone, Copy, Default)]
struct Flags {
    left_justify: bool,
    force_sign: bool,
    space_sign: bool,
    alternate: bool,
    zero_pad: bool,
}

/// Parsed `%[flags][width][.precision][length]conversion`.
struct Spec {
    flags: Flags,
    width: usize,
    precision: Option<usize>,
}

fn type_error(message: &str) -> Failure {
    Failure::builtin(ErrorKind::TypeError, message)
}

/// `fmt % value` where `fmt` is a string and `value` one float.
pub(super) fn percent_float(layout: &str, value: f64) -> Result<String, Failure> {
    let fmt = layout.chars().map(u32::from).collect::<Vec<_>>();
    let mut out: Vec<u32> = Vec::with_capacity(fmt.len() + 8);
    let mut index = 0;
    let mut consumed = false;
    while index < fmt.len() {
        if fmt[index] != u32::from('%') {
            out.push(fmt[index]);
            index += 1;
            continue;
        }
        index += 1;
        let incomplete = || Failure::builtin(ErrorKind::ValueError, "incomplete format");
        let mut current = *fmt.get(index).ok_or_else(incomplete)?;
        if current == u32::from('%') {
            out.push(current);
            index += 1;
            continue;
        }
        if current == u32::from('(') {
            return Err(type_error("format requires a mapping"));
        }
        let mut flags = Flags::default();
        loop {
            match char::from_u32(current) {
                Some('-') => flags.left_justify = true,
                Some('+') => flags.force_sign = true,
                Some(' ') => flags.space_sign = true,
                Some('#') => flags.alternate = true,
                Some('0') => flags.zero_pad = true,
                _ => break,
            }
            index += 1;
            current = *fmt.get(index).ok_or_else(incomplete)?;
        }
        let mut width = 0usize;
        if current == u32::from('*') {
            take_argument(&mut consumed)?;
            return Err(type_error("* wants int"));
        }
        while let Some(digit) = digit_value(current) {
            width = width.saturating_mul(10).saturating_add(digit);
            if width > i32::MAX as usize {
                return Err(Failure::builtin(ErrorKind::ValueError, "width too big"));
            }
            index += 1;
            current = *fmt.get(index).ok_or_else(incomplete)?;
        }
        let mut precision = None;
        if current == u32::from('.') {
            index += 1;
            current = *fmt.get(index).ok_or_else(incomplete)?;
            if current == u32::from('*') {
                take_argument(&mut consumed)?;
                return Err(type_error("* wants int"));
            }
            let mut digits = 0usize;
            while let Some(digit) = digit_value(current) {
                digits = digits.saturating_mul(10).saturating_add(digit);
                if digits > i32::MAX as usize {
                    return Err(Failure::builtin(ErrorKind::ValueError, "precision too big"));
                }
                index += 1;
                current = *fmt.get(index).ok_or_else(incomplete)?;
            }
            precision = Some(digits);
        }
        if matches!(char::from_u32(current), Some('h' | 'l' | 'L')) {
            index += 1;
            current = *fmt.get(index).ok_or_else(incomplete)?;
        }
        let position = index;
        index += 1;
        let conversion = char::from_u32(current);
        let spec = Spec {
            flags,
            width,
            precision,
        };
        match conversion {
            Some('s' | 'r' | 'a') => {
                take_argument(&mut consumed)?;
                let text: Vec<u32> = float_repr(value).chars().map(u32::from).collect();
                let cut = match spec.precision {
                    Some(limit) if limit < text.len() => &text[..limit],
                    _ => &text[..],
                };
                pad_text(&mut out, cut, &spec);
            }
            Some('d' | 'i' | 'u') => {
                take_argument(&mut consumed)?;
                let integer = truncated_integer(value)?;
                let (negative, digits) = match integer.strip_prefix('-') {
                    Some(rest) => (true, rest.to_string()),
                    None => (false, integer),
                };
                let digits = match spec.precision {
                    Some(minimum) if digits.len() < minimum => {
                        format!("{}{digits}", "0".repeat(minimum - digits.len()))
                    }
                    _ => digits,
                };
                let sign = sign_text(negative, &spec.flags);
                pad_number(&mut out, sign, &digits, &spec);
            }
            Some(letter @ ('o' | 'x' | 'X')) => {
                take_argument(&mut consumed)?;
                return Err(type_error(&format!(
                    "%{letter} format: an integer is required, not float"
                )));
            }
            Some('c') => {
                take_argument(&mut consumed)?;
                return Err(type_error("%c requires int or char"));
            }
            Some(letter @ ('e' | 'E' | 'f' | 'F' | 'g' | 'G')) => {
                take_argument(&mut consumed)?;
                let negative = value.is_sign_negative() && !value.is_nan();
                let body = float_body(value.abs(), letter, &spec);
                let sign = sign_text(negative, &spec.flags);
                pad_number(&mut out, sign, &body, &spec);
            }
            _ => {
                let shown = match conversion {
                    Some(letter) => format!("'{letter}' (0x{:x})", current),
                    None => format!("'\\ud800' (0x{current:x})"),
                };
                return Err(Failure::builtin(
                    ErrorKind::ValueError,
                    &format!("unsupported format character {shown} at index {position}"),
                ));
            }
        }
    }
    if !consumed {
        return Err(type_error(
            "not all arguments converted during string formatting",
        ));
    }
    Ok(out
        .into_iter()
        .map(|point| char::from_u32(point).expect("format scalar"))
        .collect())
}

fn digit_value(code_point: u32) -> Option<usize> {
    char::from_u32(code_point)
        .filter(char::is_ascii_digit)
        .map(|digit| digit as usize - '0' as usize)
}

/// `unicode_format_getnextarg` for one non-tuple argument: it can be taken once.
fn take_argument(consumed: &mut bool) -> Result<(), Failure> {
    if *consumed {
        return Err(type_error("not enough arguments for format string"));
    }
    *consumed = true;
    Ok(())
}

fn sign_text(negative: bool, flags: &Flags) -> &'static str {
    if negative {
        "-"
    } else if flags.force_sign {
        "+"
    } else if flags.space_sign {
        " "
    } else {
        ""
    }
}

/// `int(value)` of a float as decimal text (`%d`): infinity and NaN cannot be converted.
fn truncated_integer(value: f64) -> Result<String, Failure> {
    if value.is_nan() {
        return Err(Failure::builtin(
            ErrorKind::ValueError,
            "cannot convert float NaN to integer",
        ));
    }
    if value.is_infinite() {
        return Err(Failure::builtin(
            ErrorKind::OverflowError,
            "cannot convert float infinity to integer",
        ));
    }
    let number = agent_runtime_support::decimal::int_from_float(value).map_err(Failure::from)?;
    Ok(number.to_string())
}

/// Digits of a non-negative float for `e`, `f` or `g` (and the upper-case spellings); precision defaults to 6.
fn float_body(magnitude: f64, letter: char, spec: &Spec) -> String {
    let precision = spec.precision.unwrap_or(6);
    let alternate = spec.flags.alternate;
    let mut text = match letter.to_ascii_lowercase() {
        'f' => {
            let mut text = format_fixed_decimal(magnitude, precision as u32);
            if alternate && precision == 0 && magnitude.is_finite() {
                text.push('.');
            }
            text
        }
        'e' => format_exponent_decimal(magnitude, precision, alternate),
        _ => format_general_decimal(magnitude, precision, alternate),
    };
    if letter.is_ascii_uppercase() {
        text.make_ascii_uppercase();
    }
    text
}

fn pad_text(out: &mut Vec<u32>, text: &[u32], spec: &Spec) {
    let padding = spec.width.saturating_sub(text.len());
    if !spec.flags.left_justify {
        out.extend(std::iter::repeat_n(u32::from(' '), padding));
    }
    out.extend_from_slice(text);
    if spec.flags.left_justify {
        out.extend(std::iter::repeat_n(u32::from(' '), padding));
    }
}

/// Sign, then digits, padded to the width: zeros between sign and digits (unless left-justified), else spaces.
fn pad_number(out: &mut Vec<u32>, sign: &str, digits: &str, spec: &Spec) {
    let length = sign.len() + digits.chars().count();
    let padding = spec.width.saturating_sub(length);
    let zero = spec.flags.zero_pad && !spec.flags.left_justify;
    if !spec.flags.left_justify && !zero {
        out.extend(std::iter::repeat_n(u32::from(' '), padding));
    }
    out.extend(sign.chars().map(u32::from));
    if zero {
        out.extend(std::iter::repeat_n(u32::from('0'), padding));
    }
    out.extend(digits.chars().map(u32::from));
    if spec.flags.left_justify {
        out.extend(std::iter::repeat_n(u32::from(' '), padding));
    }
}

/// `number % float` for a numeric left operand (`int`, `bool`, `float`): Python's floored float remainder.
pub(super) fn float_remainder(left: &RecordNumber, right: f64) -> Result<f64, Failure> {
    let dividend = left.to_f64().map_err(Failure::from)?;
    if right == 0.0 {
        return Err(Failure::builtin(
            ErrorKind::ZeroDivisionError,
            "float modulo",
        ));
    }
    let mut modulus = dividend % right;
    if modulus != 0.0 {
        if (right < 0.0) != (modulus < 0.0) {
            modulus += right;
        }
    } else {
        modulus = 0.0_f64.copysign(right);
    }
    Ok(modulus)
}
