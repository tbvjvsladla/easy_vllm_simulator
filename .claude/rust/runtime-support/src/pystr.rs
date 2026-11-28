//! Compatibility names for the remaining legacy value consumers.

pub use crate::lit;
pub use crate::text::{
    is_decimal_point as is_decimal_digit, is_digit_point as is_python_digit,
    is_space_point as is_python_space, is_word_point as is_python_word,
    CodePointString as PyStr, EncodeFailure,
};

pub fn decimal_digit_value(point: u32) -> Option<u32> {
    char::from_u32(point).and_then(crate::decimal::digit_value).map(u32::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_text_reads_like_owned_text_and_is_copied_before_it_is_written() {
        let fixed = lit!("값 abc");
        let owned = PyStr::new("값 abc");
        assert_eq!(fixed, owned);
        assert_eq!(owned, fixed);
        assert!(fixed.equals("값 abc") && !fixed.equals("값 abd") && !fixed.equals("값 ab"));
        assert!(PyStr::new("abc").equals("abc") && !PyStr::new("abc").equals("abcd"));
        // writing to a copy never changes the literal other users of the same site get
        let mut copy = fixed.clone();
        copy.push_str("!");
        copy.push_code_point(0xD800);
        assert_eq!(fixed.len(), 5);
        assert_eq!(copy.len(), 7);
        assert_eq!(lit!("값 abc").len(), 5);
        assert!(copy.to_utf8().is_none());
        assert_eq!(fixed.repr(), "'값 abc'");
    }

    #[test]
    fn repr_picks_quotes_like_python() {
        assert_eq!(PyStr::new("abc").repr(), "'abc'");
        assert_eq!(PyStr::new("it's").repr(), "\"it's\"");
        assert_eq!(PyStr::new("a'b\"c").repr(), "'a\\'b\"c'");
        assert_eq!(PyStr::new("키😀").repr(), "'키😀'");
        assert_eq!(PyStr::new("\u{200b}\u{7f}\n").repr(), "'\\u200b\\x7f\\n'");
        assert_eq!(
            PyStr::from_code_points(vec![0xD800, 0xFF600]).repr(),
            "'\\ud800\\U000ff600'"
        );
    }

    #[test]
    fn strip_uses_python_whitespace() {
        assert_eq!(
            PyStr::new("\u{1c} \u{a0}x\u{3000}\t").strip(),
            PyStr::new("x")
        );
        assert!(
            PyStr::new("\u{200b}").strip().len() == 1,
            "U+200B is not whitespace in Python"
        );
        assert!(PyStr::new(" \u{85}\u{2028} ").strip().is_empty());
    }

    #[test]
    fn json_escapes_control_characters_in_lowercase() {
        let mut out = PyStr::default();
        PyStr::new("a\"\\\u{1}\u{7f}\u{2028}").write_json(&mut out, false);
        assert_eq!(out.to_utf8().unwrap(), "\"a\\\"\\\\\\u0001\u{7f}\u{2028}\"");
        let mut ascii = PyStr::default();
        PyStr::from_code_points(vec![0x61, 0xE9, 0x1F600, 0xD800, 0x7F])
            .write_json(&mut ascii, true);
        assert_eq!(
            ascii.to_utf8().unwrap(),
            "\"a\\u00e9\\ud83d\\ude00\\ud800\\u007f\""
        );
    }

    #[test]
    fn surrogateescape_round_trips_invalid_bytes_and_keeps_valid_text() {
        let decoded =
            PyStr::from_surrogateescape(b"a\xffb\xe1\x80Z\xf0\x90\xed\xa0\x80\xea\xb0\x80");
        assert_eq!(
            decoded.code_points(),
            &[
                0x61, 0xDCFF, 0x62, 0xDCE1, 0xDC80, 0x5A, 0xDCF0, 0xDC90, 0xDCED, 0xDCA0, 0xDC80,
                0xAC00
            ]
        );
        assert_eq!(
            decoded.to_surrogateescape_bytes().unwrap(),
            b"a\xffb\xe1\x80Z\xf0\x90\xed\xa0\x80\xea\xb0\x80"
        );
    }

    #[test]
    fn other_lone_surrogates_fail_as_a_run_like_python() {
        let failure = PyStr::from_code_points(vec![0x61, 0xDCFF, 0xD800, 0xD801, 0x62])
            .to_surrogateescape_bytes()
            .unwrap_err();
        assert_eq!((failure.start, failure.end, failure.first), (2, 4, 0xD800));
        assert_eq!(
            failure.to_string(),
            "UnicodeEncodeError: 'utf-8' codec can't encode characters in position 2-3: surrogates not allowed"
        );
        let single = PyStr::from_code_points(vec![0x61, 0xD800])
            .to_surrogateescape_bytes()
            .unwrap_err();
        assert_eq!(
            single.to_string(),
            "UnicodeEncodeError: 'utf-8' codec can't encode character '\\ud800' in position 1: surrogates not allowed"
        );
        assert_eq!(
            PyStr::from_code_points(vec![0x61, 0xDCFF, 0xD800]).to_backslashreplace_bytes(),
            b"a\\udcff\\ud800"
        );
    }
}

#[cfg(test)]
mod word_class_tests {
    use super::is_python_word;

    #[test]
    fn the_word_class_is_isalnum_or_underscore_of_cpython_3_12_3_unicode_15() {
        let word = |c: char| is_python_word(u32::from(c));
        for yes in [
            'a',
            'Z',
            '9',
            '_',
            'é',
            '٣',
            '\u{2160}',
            '\u{b2}',
            '\u{4e00}',
            '\u{10000}',
        ] {
            assert!(word(yes), "{yes:?}");
        }
        // alphabetic or marked in Rust's classes, but neither `isalnum()` nor `\w` in CPython
        for no in [
            '\u{345}',
            '\u{300}',
            '\u{93e}',
            '\u{200b}',
            ' ',
            '-',
            '\u{1f600}',
        ] {
            assert!(!word(no), "{no:?}");
        }
        assert!(
            char::from_u32(0x345).is_some_and(char::is_alphanumeric),
            "the difference this table exists for"
        );
        assert!(
            !is_python_word(0xD800),
            "a lone surrogate is no word character"
        );
    }
}
