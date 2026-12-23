//! Contract cases for the native JSON readers and writers, schema validation, and wire text and numbers.

use agent_runtime_support::json::{self, JsonError};
use agent_runtime_support::schema::{validate_wire, SchemaError, SchemaErrorKind};
use agent_runtime_support::schema_value::validate_against_schema as validate_native;
use agent_runtime_support::serde_json::{self, Map, Value};
use agent_runtime_support::{decimal, encoding, json::wire};

fn val(text: &str) -> Value {
    json::from_str_unique(text).unwrap_or_else(|err| panic!("{text}: {err}"))
}

#[test]
fn round_trip_keeps_values_and_key_order() {
    let text = r#"{"z":1,"a":[true,null,-3,18446744073709551615,2.5,"é\n"],"m":{"y":{},"b":[]},"k":-9223372036854775808}"#;
    let value = val(text);
    let back = val(&json::tight(&value));
    assert_eq!(back, value);
    assert_eq!(json::tight(&back), json::tight(&value));
    let keys: Vec<&str> = back
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["z", "a", "m", "k"]);
}

#[test]
fn json_reads_number_kinds() {
    assert_eq!(val("7").as_i64(), Some(7));
    assert_eq!(val("18446744073709551615").as_u64(), Some(u64::MAX));
    assert!(val("1.0").is_f64());
    assert!(val("null").is_null());
}

#[test]
fn output_shapes_are_exact() {
    let value = val(r#"{"a":1,"b":[1,2,{"c":"é"}],"e":{},"f":[],"s":"x\"y\n"}"#);
    assert_eq!(
        json::tight(&value),
        r#"{"a":1,"b":[1,2,{"c":"é"}],"e":{},"f":[],"s":"x\"y\n"}"#
    );
    assert_eq!(
        json::python_default(&value),
        r#"{"a": 1, "b": [1, 2, {"c": "é"}], "e": {}, "f": [], "s": "x\"y\n"}"#
    );
    let pretty = "{\n  \"a\": 1,\n  \"b\": [\n    1,\n    2,\n    {\n      \"c\": \"é\"\n    }\n  ],\n  \"e\": {},\n  \"f\": [],\n  \"s\": \"x\\\"y\\n\"\n}";
    assert_eq!(json::pretty(&value), pretty);
    assert_eq!(json::pretty_indent(&value, 2), pretty);
    assert_eq!(
        json::pretty_indent(&val(r#"{"a":[1]}"#), 4),
        "{\n    \"a\": [\n        1\n    ]\n}"
    );
}

#[test]
fn empty_and_scalar_documents() {
    for (text, tight, default, pretty) in [
        ("{}", "{}", "{}", "{}"),
        ("[]", "[]", "[]", "[]"),
        ("null", "null", "null", "null"),
        ("\"é\"", "\"é\"", "\"é\"", "\"é\""),
        ("[[]]", "[[]]", "[[]]", "[\n  []\n]"),
    ] {
        let value = val(text);
        assert_eq!(json::tight(&value), tight, "{text}");
        assert_eq!(json::python_default(&value), default, "{text}");
        assert_eq!(json::pretty(&value), pretty, "{text}");
    }
}

#[test]
fn grep_shapes_of_the_shell_consumers_hold() {
    let value = val(r#"{"kind":"trip","schema_version":1,"publication_id":"selftest"}"#);
    assert!(json::tight(&value).contains(r#""kind":"trip""#));
    assert!(json::pretty(&value)
        .lines()
        .any(|line| line == r#"  "kind": "trip","#));
    let default = json::python_default(&value);
    assert!(default.contains(r#""publication_id": "selftest""#));
    assert!(default.contains(r#""schema_version": 1,"#));
}

#[test]
fn floats_keep_a_decimal_point_and_change_exponent_spelling() {
    // Measured against CPython `json.dumps`: everything matches except the small end, where Python writes `1e-05`, `1e-07`
    // (two-digit exponent, positional form only from 1e-4) and serde_json 1.0.154 writes `0.00001`, `1e-7`.
    assert_eq!(
        json::tight(&val("[1.0, 0.5, 0.0001, 1e-5, 1e-7, 1e15, 1e16, 1e17, 1.5e300, 5e-324, 123456789012345680.0, 0.1]")),
        "[1.0,0.5,0.0001,0.00001,1e-7,1000000000000000.0,1e+16,1e+17,1.5e+300,5e-324,1.2345678901234568e+17,0.1]"
    );
}

#[test]
fn duplicate_keys_are_refused_at_any_depth() {
    for text in [
        r#"{"a":1,"a":2}"#,
        r#"{"x":{"a":1,"a":2}}"#,
        r#"[{"k":1,"k":1}]"#,
        r#"{"a":{"b":1},"a":{"b":2}}"#,
    ] {
        match json::from_str_unique(text) {
            Err(JsonError::DuplicateKey(_)) => {}
            other => panic!("{text}: {other:?}"),
        }
    }
    match json::from_str_unique(r#"{"x":{"a":1,"a":2}}"#) {
        Err(JsonError::DuplicateKey(key)) => assert_eq!(key, "a"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn same_key_in_different_objects_is_fine() {
    let value = val(r#"{"a":{"k":1},"b":{"k":2},"c":[{"k":3},{"k":4}]}"#);
    assert_eq!(value["c"][1]["k"], 4);
}

#[test]
fn plain_reading_lets_the_later_value_win() {
    let value: Value = serde_json::from_str(r#"{"a":1,"a":2,"b":0}"#).unwrap();
    assert_eq!(value["a"], 2);
    let keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["a", "b"]);
}

#[test]
fn non_finite_tokens_and_garbage_are_syntax_errors() {
    for text in [
        "NaN",
        "Infinity",
        "-Infinity",
        "[NaN]",
        "{\"a\": Infinity}",
        "1e400",
        "{\"a\":1} x",
        "",
        "{\"a\":1,}",
    ] {
        assert!(
            matches!(json::from_str_unique(text), Err(JsonError::Syntax(_))),
            "{text}"
        );
    }
    assert!(matches!(
        json::from_slice_unique(b"{\"a\":\xff}"),
        Err(JsonError::Syntax(_))
    ));
    assert_eq!(json::from_slice_unique(br#"{"a":1}"#).unwrap()["a"], 1);
}

#[test]
fn integers_past_u64_read_as_floats_by_acceptance() {
    // h11: serde_json reads an integer outside i64/u64 as f64 (arbitrary_precision stays off). Pinned so a feature change shows up.
    let value = val("[18446744073709551616, -9223372036854775809]");
    assert!(value[0].is_f64() && value[1].is_f64());
}

#[test]
fn insertion_order_and_shift_remove() {
    let mut map = Map::new();
    for key in ["c", "a", "d", "b"] {
        map.insert(key.to_string(), Value::Null);
    }
    assert_eq!(
        map.keys().map(String::as_str).collect::<Vec<_>>(),
        ["c", "a", "d", "b"]
    );
    let mut shifted = map.clone();
    shifted.shift_remove("a");
    assert_eq!(
        shifted.keys().map(String::as_str).collect::<Vec<_>>(),
        ["c", "d", "b"]
    );
    // `remove` is swap_remove under preserve_order: the last key takes the hole. Pinned so nobody relies on the order after it.
    map.remove("a");
    assert_eq!(
        map.keys().map(String::as_str).collect::<Vec<_>>(),
        ["c", "b", "d"]
    );
}

#[test]
fn wire_output_preserves_key_order_and_stream_escaping() {
    use wire::{Format, Record};

    let decode = |input| Record::decode(wire::from_str(input).unwrap().root());
    let record = decode(r#"{"z":"é","a":"😀","ctrl":"\u007f"}"#);
    assert_eq!(
        record.encode_text(Format::Ascii).unwrap().as_str(),
        Some(r#"{"z": "\u00e9", "a": "\ud83d\ude00", "ctrl": "\u007f"}"#),
    );
    assert_eq!(
        record.encode_text(Format::PrettySorted).unwrap().as_str(),
        Some("{\n  \"a\": \"😀\",\n  \"ctrl\": \"\u{7f}\",\n  \"z\": \"é\"\n}"),
    );

    let record = decode(r#"{"z":"\ud800"}"#);
    assert_eq!(
        record.encode_text(Format::Ascii).unwrap().as_str(),
        Some(r#"{"z": "\ud800"}"#),
    );
    let pretty = record.encode_text(Format::PrettySorted).unwrap();
    assert!(pretty.as_str().is_none());
    assert_eq!(
        pretty
            .code_points()
            .filter(|point| *point == 0xd800)
            .count(),
        1
    );
}

/// The Value and extended JSON validators agree.
fn both(instance: &str, schema: &str) -> Result<Vec<(String, String)>, SchemaError> {
    let (i, s) = (val(instance), val(schema));
    let native = validate_native(&i, &s);
    let record = |input| wire::Record::decode(wire::from_str(input).unwrap().root());
    let extended = validate_wire(&record(instance), &record(schema));
    assert_eq!(native, extended, "instance {instance} schema {schema}");
    native
}

#[test]
fn schema_cases_agree() {
    let cases: &[(&str, &str)] = &[
        // type: single, union, bool vs int/number, null
        (r#"1"#, r#"{"type":"string"}"#),
        (r#"null"#, r#"{"type":["string","null"]}"#),
        (r#"true"#, r#"{"type":"integer"}"#),
        (r#"true"#, r#"{"type":"number"}"#),
        (r#"1"#, r#"{"type":"boolean"}"#),
        (r#"1.0"#, r#"{"type":"integer"}"#),
        (r#"1"#, r#"{"type":"number"}"#),
        (r#"[1,"a'b"]"#, r#"{"type":"object"}"#),
        (r#"{"a":"it's"}"#, r#"{"type":"array"}"#),
        // required / properties / additionalProperties
        (r#"{}"#, r#"{"required":["a","b"]}"#),
        (
            r#"{"a":1}"#,
            r#"{"properties":{"a":{"type":"string"},"b":{"type":"integer"}}}"#,
        ),
        (
            r#"{"a":1,"x":2,"y":3}"#,
            r#"{"properties":{"a":{}},"additionalProperties":false}"#,
        ),
        (
            r#"{"a":1,"x":"s","y":3}"#,
            r#"{"properties":{"a":{}},"additionalProperties":{"type":"integer"}}"#,
        ),
        (
            r#"{"o":{"x":1}}"#,
            r#"{"properties":{"o":{"required":["y"],"additionalProperties":false,"properties":{}}}}"#,
        ),
        // enum / const (bool vs number, nested)
        (r#""c""#, r#"{"enum":["a","b"]}"#),
        (r#"1"#, r#"{"enum":[true,2]}"#),
        (r#"true"#, r#"{"enum":[1]}"#),
        (r#"1.0"#, r#"{"enum":[1]}"#),
        (r#"[true]"#, r#"{"enum":[[1]]}"#),
        (r#"{"a":1,"b":2}"#, r#"{"const":{"b":2,"a":1}}"#),
        (r#"{"a":1}"#, r#"{"const":{"a":2}}"#),
        (r#"false"#, r#"{"const":0}"#),
        (r#"null"#, r#"{"const":null}"#),
        (
            r#"18446744073709551615"#,
            r#"{"const":18446744073709551615}"#,
        ),
        // minimum / minLength / minItems (int and float limits, bool limit ignored)
        (r#"1"#, r#"{"minimum":2}"#),
        (r#"1.5"#, r#"{"minimum":2.5}"#),
        (r#"3"#, r#"{"minimum":2}"#),
        (r#"1"#, r#"{"minimum":true}"#),
        (r#"true"#, r#"{"minimum":2}"#),
        (r#""ab""#, r#"{"minLength":3}"#),
        (r#""héé""#, r#"{"minLength":3}"#),
        (r#""ab""#, r#"{"minLength":2.5}"#),
        (r#"[1]"#, r#"{"minItems":2}"#),
        (r#"[1]"#, r#"{"minItems":1.5}"#),
        // items / allOf / if-then-else
        (r#"[1,"a",2]"#, r#"{"items":{"type":"integer"}}"#),
        (
            r#"{"l":[[1],["x"]]}"#,
            r#"{"properties":{"l":{"items":{"items":{"type":"integer"}}}}}"#,
        ),
        (
            r#"{"a":1}"#,
            r#"{"allOf":[{"required":["b"]},{"properties":{"a":{"type":"string"}}}]}"#,
        ),
        (
            r#"{"k":"x"}"#,
            r#"{"if":{"properties":{"k":{"const":"x"}}},"then":{"required":["v"]},"else":{"required":["w"]}}"#,
        ),
        (
            r#"{"k":"y"}"#,
            r#"{"if":{"properties":{"k":{"const":"x"}}},"then":{"required":["v"]},"else":{"required":["w"]}}"#,
        ),
        (
            r#"{"k":"y"}"#,
            r#"{"if":{"properties":{"k":{"const":"x"}}},"then":{"required":["v"]}}"#,
        ),
        // local $ref
        (
            r#"{"a":{"n":"s"}}"#,
            r##"{"definitions":{"d":{"type":"object","properties":{"n":{"type":"integer"}}}},"properties":{"a":{"$ref":"#/definitions/d"}}}"##,
        ),
        // schema shapes the owner tolerates
        (r#"1"#, r#"true"#),
        (r#"1"#, r#"[]"#),
        (r#"{"a":1}"#, r#"{"properties":3,"required":"a"}"#),
        (r#"1"#, r#"{"enum":3}"#),
        (r#"{"a":1}"#, r#"{"required":[1,null]}"#),
    ];
    let mut violated = 0;
    for (instance, schema) in cases {
        if !both(instance, schema)
            .expect("these cases are readable schemas")
            .is_empty()
        {
            violated += 1;
        }
    }
    assert!(
        violated > 25,
        "the case set must exercise violations, got {violated}"
    );
}

#[test]
fn schema_messages_are_the_pinned_text() {
    let v = both(r#"[1,"a'b"]"#, r#"{"type":["object","null"]}"#).unwrap();
    assert_eq!(
        v,
        [(
            "SCHEMA_TYPE_MISMATCH:$".to_string(),
            "$: expected type ['object', 'null'], got list ([1, \"a'b\"])".to_string()
        )]
    );
    let v = both(r#"{"p":1.5}"#, r#"{"properties":{"p":{"minimum":2}}}"#).unwrap();
    assert_eq!(v[0].1, "p: 1.5 < minimum 2");
    let v = both(r#"true"#, r#"{"enum":[1,null]}"#).unwrap();
    assert_eq!(v[0].1, "$: True is not one of [1, None]");
}

#[test]
fn schema_errors_agree() {
    use SchemaErrorKind::{Key, Value};
    for (instance, schema, kind) in [
        (r#"1"#, r#"{"type":"float"}"#, Value),
        (r#"1"#, r#"{"type":[7]}"#, Value),
        (r#"1"#, r#"{"$ref":"http://x/y"}"#, Value),
        (r#"1"#, r##"{"$ref":"#/definitions/missing"}"##, Key),
        (r#"1"#, r#"{"$ref":5}"#, Value),
        (
            r#"{"a":1}"#,
            r#"{"properties":{"a":{"type":"nope"}}}"#,
            Value,
        ),
    ] {
        let err = both(instance, schema).expect_err("an unreadable schema raises");
        assert_eq!(err.kind(), kind, "{instance} against {schema}");
    }
    let err = both(r#"1"#, r#"{"type":"float"}"#).unwrap_err();
    assert_eq!(err.class, "ValueError");
    assert_eq!(
        err.message,
        "completion_gate: schema uses unsupported type keyword 'float'"
    );
}

#[test]
fn numeric_recovery_catches_type_and_value_errors_only() {
    let invalid = decimal::int_from_float(f64::NAN).unwrap_err();
    assert!(invalid.is_type_or_value_error());
    assert_eq!(
        invalid.to_string(),
        "ValueError: cannot convert float NaN to integer"
    );

    let overflow = decimal::int_from_float(f64::INFINITY).unwrap_err();
    assert!(!overflow.is_type_or_value_error());
    assert_eq!(
        overflow.to_string(),
        "OverflowError: cannot convert float infinity to integer"
    );

    let wrong_type = decimal::NumberError::new("TypeError", "expected a number");
    assert!(wrong_type.is_type_or_value_error());
    assert_eq!(wrong_type.to_string(), "TypeError: expected a number");
    assert!(decimal::NumberError::new("ValueError", "invalid value").is_type_or_value_error());

    let other = decimal::NumberError::new("MemoryError", "");
    assert!(!other.is_type_or_value_error());
    assert_eq!(other.to_string(), "MemoryError");
}

#[test]
fn schema_at_labels_from_a_path() {
    use agent_runtime_support::schema_value::validate_against_schema_at;
    let root = val(r#"{"definitions":{"d":{"required":["k"]}}}"#);
    let sub = val(r##"{"$ref":"#/definitions/d"}"##);
    let v = validate_against_schema_at(&val("{}"), &sub, &root, "rec").unwrap();
    assert_eq!(
        v,
        [(
            "SCHEMA_MISSING_REQUIRED_KEY:rec.k".to_string(),
            "rec.k: required property is missing".to_string()
        )]
    );
}
#[test]
fn wire_order_duplicate_values_and_null() {
    let source =
        r#"{"first":1,"second":null,"fir\u0073t":3,"\ud83d\ude00":4,"😀":5,"\ud800":6,"\uD800":7}"#;
    let doc = wire::from_str(source).unwrap();
    let fields = doc.root().as_object().unwrap();
    let pairs: Vec<_> = fields
        .iter()
        .map(|(key, value)| (key.as_str(), value.raw()))
        .collect();
    assert_eq!(
        pairs,
        [
            (Some("first"), b"3".as_slice()),
            (Some("second"), b"null".as_slice()),
            (Some("😀"), b"5".as_slice()),
            (None, b"7".as_slice()),
        ]
    );
    assert!(fields.get("missing").is_none());
    assert!(matches!(
        fields.get("second").unwrap().kind(),
        wire::Kind::Null
    ));
    assert_eq!(doc.root().raw(), source.as_bytes());
}

#[test]
fn wire_unique_validates_objects_in_close_order() {
    use wire::Error;

    let doc = wire::from_str_unique(r#"{"a":{"k":1},"b":{"k":2}}"#).unwrap();
    assert_eq!(doc.root().as_object().unwrap().iter().count(), 2);

    for (source, expected) in [
        (r#"{"a":1,"b":2,"\u0061":3}"#, "a"),
        (r#"{"a":1,"b":{"k":1,"k":2},"a":3}"#, "k"),
        (r#"[{"k":1,"k":2},oops"#, "k"),
    ] {
        assert!(matches!(
            wire::from_str_unique(source),
            Err(Error::DuplicateKey(key)) if key.as_str() == Some(expected)
        ));
    }
    for source in [
        r#"{"a":oops,"a":2}"#,
        r#"{"a":1,"a":oops}"#,
        r#"{"a":1,"a":2 "z""#,
        r#"{"a":"\u00xy","a":2}"#,
    ] {
        assert!(matches!(wire::from_str(source), Err(Error::Syntax { .. })));
        assert!(matches!(
            wire::from_str_unique(source),
            Err(Error::Syntax { .. })
        ));
    }
}

#[test]
fn wire_numbers_keep_lexemes_and_numeric_kinds() {
    use wire::{Kind, Number};

    let doc = wire::from_str(
        "[1,1.0,-0,-0.0,1e2,18446744073709551616,1e400,NaN,Infinity,-Infinity,true]",
    )
    .unwrap();
    let items = doc.root().as_array().unwrap();
    for (index, expected) in [
        Number::Integer("1"),
        Number::Float("1.0"),
        Number::Integer("-0"),
        Number::Float("-0.0"),
        Number::Float("1e2"),
        Number::Integer("18446744073709551616"),
        Number::Float("1e400"),
        Number::Float("NaN"),
        Number::Float("Infinity"),
        Number::Float("-Infinity"),
    ]
    .into_iter()
    .enumerate()
    {
        let value = items.get(index).unwrap();
        assert!(matches!(value.kind(), Kind::Number(number) if number == expected));
        assert_eq!(value.raw(), expected.lexeme().as_bytes());
    }
    assert!(matches!(items.get(10).unwrap().kind(), Kind::Bool(true)));
    let Kind::Number(Number::Float(negative_zero)) = items.get(3).unwrap().kind() else {
        panic!("expected a floating-point token");
    };
    assert_eq!(
        negative_zero.parse::<f64>().unwrap().to_bits(),
        (-0.0f64).to_bits()
    );

    let limit = "9".repeat(4300);
    assert!(wire::from_str(&limit).is_ok());
    let source = format!(r#"{{"key":{limit}9,"key":2}}"#);
    assert!(matches!(
        wire::from_str(&source),
        Err(wire::Error::IntegerTooLong { digits: 4301 })
    ));
}

#[test]
fn wire_escapes_and_byte_offsets() {
    use wire::{Error, Kind};

    let doc =
        wire::from_str(r#"["plain 😀","\ud800x\udc80","\ud83d\ude00","\t\/\n\u0000"]"#).unwrap();
    let items = doc.root().as_array().unwrap();
    for (index, expected) in [(0, "plain 😀"), (2, "😀"), (3, "\t/\n\0")] {
        assert!(
            matches!(items.get(index).unwrap().kind(), Kind::String(text) if text.as_str() == Some(expected))
        );
    }
    let Kind::String(text) = items.get(1).unwrap().kind() else {
        panic!("expected string")
    };
    assert_eq!(
        text.code_points().collect::<Vec<_>>(),
        [0xD800, u32::from('x'), 0xDC80]
    );

    let bytes = b"{\"key\":\"\xff\"}";
    assert!(matches!(wire::from_slice(bytes), Err(Error::Encoding(_))));
    let doc = wire::from_stdin(bytes).unwrap();
    let value = doc.root().as_object().unwrap().get("key").unwrap();
    assert_eq!(value.raw(), b"\"\xff\"");
    assert!(matches!(value.kind(), Kind::String(text) if text.code_points().eq([0xDCFF])));
    assert!(matches!(
        wire::from_str("[\"é\",\r\n?]"),
        Err(Error::Syntax {
            line: 2,
            column: 1,
            position: 7,
            byte_offset: 8,
            ..
        })
    ));
    assert!(matches!(
        wire::from_str("\u{feff}42"),
        Err(Error::Syntax {
            position: 0,
            byte_offset: 0,
            ..
        })
    ));

    let valid = "[".repeat(9997) + &"]".repeat(9997);
    assert!(wire::from_str(&valid).is_ok());
    let invalid = format!("[{valid}]");
    assert!(matches!(
        wire::from_str(&invalid),
        Err(Error::TooDeep { container: "array" })
    ));
}

#[test]
fn wire_native_text_decoding_and_numeric_classes() {
    assert_eq!(encoding::decode_file_utf8(b"a\r\nb\r").unwrap(), "a\nb\n");
    assert_eq!(encoding::decode_utf8(b"a\r\nb\r").unwrap(), "a\r\nb\r");
    let error = encoding::decode_utf8(b"ab\xf0\x9f").unwrap_err();
    assert_eq!(error.range, 2..4);
    assert_eq!(error.reason, encoding::DecodeReason::UnexpectedEnd);
    assert_eq!(
        error.to_string(),
        "'utf-8' codec can't decode bytes in position 2-3: unexpected end of data"
    );
    let error = encoding::decode_utf8(b"a\xe1\x80x").unwrap_err();
    assert_eq!(error.range, 1..3);
    assert_eq!(error.reason, encoding::DecodeReason::InvalidContinuation);
    let error = encoding::decode_ascii(b"\r\n\xff").unwrap_err();
    assert_eq!(error.range, 2..3);
    assert_eq!(
        error.to_string(),
        "'ascii' codec can't decode byte 0xff in position 2: ordinal not in range(128)"
    );
    assert_eq!(
        encoding::surrogateescaped(b"a\xe1\x80x").collect::<Vec<_>>(),
        [0x61, 0xDCE1, 0xDC80, 0x78]
    );
    let bytes = b"a\xe1\x80x";
    let wire_bytes = wire::Text::from_os_bytes(bytes);
    assert_eq!(wire_bytes.to_os_bytes().unwrap().as_ref(), bytes);
    let wire = wire::Text::from_code_points(vec![u32::from('한'), 0xD800, 0xDC80]);
    let error = wire.to_os_bytes().unwrap_err();
    assert_eq!((error.start, error.end, error.first), (1, 3, 0xD800));
    assert_eq!(
        error.to_string(),
        "'utf-8' codec can't encode characters in position 1-2: surrogates not allowed"
    );

    for (scalar, value) in [('9', 9), ('٢', 2), ('\u{1d7f2}', 6)] {
        assert_eq!(decimal::digit_value(scalar), Some(value));
        assert!(decimal::is_digit(scalar));
    }
    assert!(decimal::is_digit('²'));
    assert!(!decimal::is_decimal('²'));
    assert!(!decimal::is_digit('½'));
    assert_eq!(
        agent_runtime_support::repr_text::exact::repr_str("a\u{a0}😀"),
        "'a\\xa0😀'"
    );
    assert_eq!(
        wire::Text::from_os_bytes(b"re\xcc\x81cipe-\xff.yaml").repr(),
        "'re\u{301}cipe-\\udcff.yaml'"
    );
}
