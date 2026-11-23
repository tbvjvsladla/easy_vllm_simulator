//! Python-spelled `repr` of a string and of a float, std only. Several owner packages put Python-quoted values into
//! reason messages that frozen goldens compare byte for byte (policy-gate, policy-publisher, hint-publisher,
//! policy-distribution); this is the one place that spelling lives. Messages only (L3) — nothing here is parsed back.
//! Not the retired `pystr::PyStr::repr`: the input is a Rust `str` (no lone surrogates), printability is decided with
//! std (`char::is_control`/`is_whitespace`/`escape_debug`), and the float exponent spelling is Rust's (`1e-5`).

/// `repr(s)` of a `str`.
pub fn repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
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
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) < 0x7f => out.push(c),
            c => {
                let printable = !(c.is_control() || c.is_whitespace() || c.escape_debug().to_string().starts_with("\\u{"));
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
    fn floats() {
        assert_eq!(repr_float(0.5), "0.5");
        assert_eq!(repr_float(1.0), "1.0");
        assert_eq!(repr_float(-12.25), "-12.25");
    }
}
