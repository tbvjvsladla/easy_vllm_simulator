//! The few Python text operations the module's functions use, as Python defines them.

use crate::tagged::{Argument, SpecialKind};
use crate::thrown::{Done, Thrown};
use agent_runtime_support::json::wire::Text;

use agent_runtime_support::decimal;
use agent_runtime_support::decimal::int_from_points;
use num_bigint::BigInt;
use std::fmt::Write;

/// Byte literal used in the diagnostics of ZIP filenames and integer parsing.
pub(crate) fn bytes_repr(bytes: &[u8]) -> String {
    let quote = if bytes.contains(&b'\'') && !bytes.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut out = format!("b{quote}");
    for &byte in bytes {
        match byte {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            byte if char::from(byte) == quote => {
                out.push('\\');
                out.push(quote);
            }
            0x20..=0x7e => out.push(char::from(byte)),
            _ => write!(out, "\\x{byte:02x}").expect("writing to a String"),
        }
    }
    out.push(quote);
    out
}

/// `str.isdigit()` of one character (decimal digits and the other digit characters such as `²`).
pub fn is_digit(code_point: u32) -> bool {
    char::from_u32(code_point).is_some_and(decimal::is_digit)
}

/// What `\d` of a `str` regular expression matches: `str.isdecimal()` of one character (Unicode `Nd`; `²` is a digit but not a decimal).
pub fn is_decimal(code_point: u32) -> bool {
    char::from_u32(code_point).is_some_and(decimal::is_decimal)
}

/// `str.isalpha()` of one character.
pub fn is_alpha(code_point: u32) -> bool {
    char::from_u32(code_point).is_some_and(char::is_alphabetic)
}

/// `int(text)` of a text of digits: Unicode decimal digits count, a digit that is not decimal (`²`) is the `ValueError` Python raises.
pub fn int_of_digits(points: &[u32]) -> Done<BigInt> {
    int_from_points(points).map_err(|error| Thrown::builtin(error.class, &error.message))
}

/// `str(value)`: a date prints its ISO date, a datetime its ISO form with a space, everything else as the common `str()` does.
pub fn py_str(value: &Argument) -> Text<'static> {
    if let Argument::Special(opaque) = value.peel() {
        match &opaque.typed {
            SpecialKind::Date(iso) => return Text::from((iso).to_string()),
            SpecialKind::DateTime(iso) => {
                return Text::from((&iso.replacen('T', " ", 1)).to_string())
            }
            _ => {}
        }
    }
    value.display_text()
}

/// Convert machine text from an open call argument after applying its display rules.
pub(crate) fn argument_text(value: &Argument) -> Done<String> {
    py_str(value)
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Thrown::builtin("ValueError", "expected UTF-8 text"))
}

/// `text` with its code points taken from a slice.
pub fn text_of(points: &[u32]) -> Text<'static> {
    Text::from_code_points(points.to_vec())
}
