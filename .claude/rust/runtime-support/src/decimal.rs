//! Pinned Unicode decimal and digit classifications for numeric text boundaries.

pub use num_bigint::BigInt;

/// Default limit on the number of digits of a decimal integer at a text boundary.
pub const MAX_INT_DIGITS: usize = 4300;

/// Parse a signed decimal integer with the wire boundary's whitespace and underscore rules.
pub fn parse_integer(text: &str, max_digits: usize) -> Option<BigInt> {
    let text = text.trim_matches(|scalar: char| {
        if scalar.is_ascii() {
            matches!(scalar, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
        } else {
            crate::text::is_space(scalar)
        }
    });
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
