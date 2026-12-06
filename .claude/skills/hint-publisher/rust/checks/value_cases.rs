//! Value encoding, regex behavior and the core self-test.
use hintlib::regex::Re;
use hintlib::value::{
    dumps_default, dumps_pretty_sorted, dumps_tight_sorted, dumps_unicode, loads, J,
};
use hintlib::{jd, jl};

#[test]
fn dumps_matches_python() {
    // json.dumps({"b": [1, 2.5, None, True], "a": "가\n"}) == '{"b": [1, 2.5, null, true], "a": "\\uac00\\n"}'
    let v = jd! {"b" => jl![1, 2.5, J::Null, true], "a" => "가\n"};
    assert_eq!(
        dumps_default(&v),
        "{\"b\": [1, 2.5, null, true], \"a\": \"\\uac00\\n\"}"
    );
    assert_eq!(
        dumps_unicode(&v),
        "{\"b\": [1, 2.5, null, true], \"a\": \"가\\n\"}"
    );
    assert_eq!(
        dumps_pretty_sorted(&v),
        "{\n  \"a\": \"가\\n\",\n  \"b\": [\n    1,\n    2.5,\n    null,\n    true\n  ]\n}"
    );
    assert_eq!(
        dumps_tight_sorted(&jd! {"z" => jd!{}, "a" => jl![]}),
        r#"{"a":[],"z":{}}"#
    );
    // h11: the exponent spelling is Rust's shortest round trip (`1e16`), no longer Python's `1e+16`; both read back as
    // the same JSON number.
    assert_eq!(dumps_default(&J::Float(1e16)), "1e16");
    assert_eq!(loads("1e16").unwrap(), J::Float(1e16));
    assert_eq!(dumps_default(&J::Float(0.1)), "0.1");
    assert_eq!(
        dumps_default(&J::Str("\u{1F600}".into())),
        "\"\\ud83d\\ude00\""
    );
}

#[test]
fn loads_keeps_order_and_last_duplicate() {
    let v = loads(r#"{"b": 1, "a": 2, "b": 3}"#).unwrap();
    assert_eq!(dumps_unicode(&v), r#"{"b": 3, "a": 2}"#);
    assert!(loads("{").is_err());
}

/// h11: the reader is RFC 8259 only — `NaN`/`Infinity` tokens and out-of-range numbers are read errors (the Python
/// reader took them); a plain document, duplicate keys (last wins) and big-but-finite numbers still read.
#[test]
fn loads_is_rfc_8259_only() {
    for bad in [
        "NaN",
        "[Infinity]",
        "{\"a\": -Infinity}",
        "1e400",
        "{\"a\": }",
        "",
    ] {
        assert!(loads(bad).is_err(), "{bad}");
    }
    assert_eq!(
        loads("[1, 2.5, \"x\", null, true]").unwrap(),
        jl![1, 2.5, "x", J::Null, true]
    );
    assert_eq!(
        loads("18446744073709551616").unwrap(),
        J::Float(18446744073709551616.0)
    );
}

#[test]
fn regex_anchors_flags_and_captures() {
    let r = Re::new(r"^a.c(?=\n?\z)");
    assert!(r.is_search("abc\n"));
    assert!(!r.is_full("abc\n"));
    assert!(Re::new(r"a\z").is_search("xa"));
    assert!(!Re::new(r"a\z").is_search("xa\n"));
    let multiline = Re::new(r"(?m)^b$");
    assert!(multiline.is_search("a\nb\nc"));
    assert!(!multiline.is_match("a\nb\nc"));
    assert!(Re::new(r"(?is)a.b").is_search("A\nB"));
    assert_eq!(Re::new(r"[\]x]+").findall("a]x]b"), ["]x]"]);
    assert!(Re::new(r"(?P<n>\d+)-(?P=n)").is_full("12-12"));
    assert!(Re::new(r"x(?=\n?\z)").is_match("x"));
    assert_eq!(&Re::new("a|ab").fullmatch("ab").unwrap()[0], "ab");
}

#[test]
fn regex_replacements_preserve_literal_text_and_empty_matches() {
    let separator = Re::new(r"(?=é)");
    assert_eq!(separator.replace_literal("aé", r"$1\1"), r"a$1\1é");
    assert_eq!(separator.split("é"), ["", "é"]);
    assert_eq!(separator.try_find_spans("aé").unwrap(), [(1, 1)]);
    assert_eq!(
        Re::new("(é)").replace_with("aé", |c| format!("{}{}", '$', &c[1])),
        "a$é"
    );
}

#[test]
fn core_selftest_passes() {
    assert_eq!(hintlib::core::selftest(), Vec::<String>::new());
}
