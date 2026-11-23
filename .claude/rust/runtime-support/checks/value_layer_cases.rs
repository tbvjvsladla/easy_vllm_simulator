//! Contract cases of the native value layer: the `serde_json` reader and writers (`json`), the `PyValue` bridge (`value_bridge`) and the
//! `Value` schema validator (`schema_value`) against the `PyValue` one (`schema`). No clock, network or host command; no scratch files.

use agent_runtime_support::json::{self, JsonError};
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{DictKey, NonStringKey, Opaque, PyDict, PyValue, Typed};
use agent_runtime_support::schema::validate_against_schema as validate_py;
use agent_runtime_support::schema_value::validate_against_schema as validate_native;
use agent_runtime_support::serde_json::{self, Map, Value};
use agent_runtime_support::value_bridge::{BridgeError, BridgeErrorKind};
use num_bigint::BigInt;
use std::sync::Arc;

fn val(text: &str) -> Value {
    json::from_str_unique(text).unwrap_or_else(|err| panic!("{text}: {err}"))
}

// ---- bridge ----------------------------------------------------------------------------------------------------------

#[test]
fn round_trip_keeps_values_and_key_order() {
    let text = r#"{"z":1,"a":[true,null,-3,18446744073709551615,2.5,"é\n"],"m":{"y":{},"b":[]},"k":-9223372036854775808}"#;
    let value = val(text);
    let back = Value::try_from(&PyValue::from(value.clone())).expect("a JSON-born PyValue converts back");
    assert_eq!(back, value);
    assert_eq!(json::tight(&back), json::tight(&value));
    let keys: Vec<&str> = back.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["z", "a", "m", "k"]);
}

#[test]
fn value_to_pyvalue_maps_number_kinds() {
    assert_eq!(PyValue::from(val("7")), PyValue::int(7));
    assert_eq!(PyValue::from(val("18446744073709551615")), PyValue::Int(BigInt::from(u64::MAX)));
    assert_eq!(PyValue::from(val("1.0")), PyValue::Float(1.0));
    assert_eq!(PyValue::from(val("null")), PyValue::None);
}

fn refused(value: &PyValue) -> BridgeError {
    Value::try_from(value).expect_err("must be refused")
}

#[test]
fn pyvalue_to_value_refusals() {
    let too_big = PyValue::Int(BigInt::from(u64::MAX) + 1);
    assert_eq!(refused(&too_big).kind, BridgeErrorKind::IntOutOfRange { digits: 20 });
    let too_small = PyValue::Int(BigInt::from(i64::MIN) - 1);
    assert_eq!(refused(&too_small).kind, BridgeErrorKind::IntOutOfRange { digits: 19 });
    for f in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(refused(&PyValue::Float(f)).kind, BridgeErrorKind::NonFiniteFloat);
    }
    let lone = PyValue::Str(PyStr::from_code_points(vec![0x61, 0xD800]));
    assert_eq!(refused(&lone).kind, BridgeErrorKind::LoneSurrogate);

    let mut dict = PyDict::new();
    dict.insert_key(
        DictKey::Other(NonStringKey { identity: "i:1".into(), repr: "1".into(), value: None }),
        PyValue::None,
    );
    assert_eq!(refused(&PyValue::Dict(dict)).kind, BridgeErrorKind::NonStringKey { repr: "1".into() });

    assert_eq!(refused(&PyValue::Bytes(vec![1])).kind, BridgeErrorKind::Unsupported { type_name: "bytes" });
    assert_eq!(refused(&PyValue::Tuple(vec![])).kind, BridgeErrorKind::Unsupported { type_name: "tuple" });
    let opaque = |typed| {
        PyValue::Opaque(Opaque { type_name: "date", repr: "datetime.date(2026, 1, 1)".into(), truthy: true, typed, identity: None })
    };
    assert_eq!(refused(&opaque(Typed::Plain)).kind, BridgeErrorKind::Unsupported { type_name: "date" });
    assert_eq!(refused(&opaque(Typed::Cycle(1))).kind, BridgeErrorKind::Circular);
}

#[test]
fn refusals_name_the_place_and_never_substitute() {
    let mut inner = PyDict::new();
    inner.set("n", PyValue::Float(f64::NAN));
    let value = PyValue::List(vec![PyValue::None, PyValue::Dict(inner)]);
    let err = refused(&value);
    assert_eq!(err.path, "$[1].n");
    assert!(err.to_string().starts_with("$[1].n: "));
}

#[test]
fn shared_is_looked_through() {
    let shared = PyValue::Shared(Arc::new(PyValue::List(vec![PyValue::int(1)])));
    let both = PyValue::List(vec![shared.clone(), shared]);
    assert_eq!(json::tight(&Value::try_from(&both).unwrap()), "[[1],[1]]");
    let bad = PyValue::Shared(Arc::new(PyValue::Bytes(vec![])));
    assert_eq!(refused(&bad).kind, BridgeErrorKind::Unsupported { type_name: "bytes" });
}

// ---- output shapes -----------------------------------------------------------------------------------------------------

#[test]
fn output_shapes_are_exact() {
    let value = val(r#"{"a":1,"b":[1,2,{"c":"é"}],"e":{},"f":[],"s":"x\"y\n"}"#);
    assert_eq!(json::tight(&value), r#"{"a":1,"b":[1,2,{"c":"é"}],"e":{},"f":[],"s":"x\"y\n"}"#);
    assert_eq!(json::python_default(&value), r#"{"a": 1, "b": [1, 2, {"c": "é"}], "e": {}, "f": [], "s": "x\"y\n"}"#);
    let pretty = "{\n  \"a\": 1,\n  \"b\": [\n    1,\n    2,\n    {\n      \"c\": \"é\"\n    }\n  ],\n  \"e\": {},\n  \"f\": [],\n  \"s\": \"x\\\"y\\n\"\n}";
    assert_eq!(json::pretty(&value), pretty);
    assert_eq!(json::pretty_indent(&value, 2), pretty);
    assert_eq!(json::pretty_indent(&val(r#"{"a":[1]}"#), 4), "{\n    \"a\": [\n        1\n    ]\n}");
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
    assert!(json::pretty(&value).lines().any(|line| line == r#"  "kind": "trip","#));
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

// ---- reading -------------------------------------------------------------------------------------------------------------

#[test]
fn duplicate_keys_are_refused_at_any_depth() {
    for text in [r#"{"a":1,"a":2}"#, r#"{"x":{"a":1,"a":2}}"#, r#"[{"k":1,"k":1}]"#, r#"{"a":{"b":1},"a":{"b":2}}"#] {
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
    let keys: Vec<&str> = value.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["a", "b"]);
}

#[test]
fn non_finite_tokens_and_garbage_are_syntax_errors() {
    for text in ["NaN", "Infinity", "-Infinity", "[NaN]", "{\"a\": Infinity}", "1e400", "{\"a\":1} x", "", "{\"a\":1,}"] {
        assert!(matches!(json::from_str_unique(text), Err(JsonError::Syntax(_))), "{text}");
    }
    assert!(matches!(json::from_slice_unique(b"{\"a\":\xff}"), Err(JsonError::Syntax(_))));
    assert_eq!(json::from_slice_unique(br#"{"a":1}"#).unwrap()["a"], 1);
}

#[test]
fn integers_past_u64_read_as_floats_by_acceptance() {
    // h11: serde_json reads an integer outside i64/u64 as f64 (arbitrary_precision stays off). Pinned so a feature change shows up.
    let value = val("[18446744073709551616, -9223372036854775809]");
    assert!(value[0].is_f64() && value[1].is_f64());
}

// ---- key order -----------------------------------------------------------------------------------------------------------

#[test]
fn insertion_order_and_shift_remove() {
    let mut map = Map::new();
    for key in ["c", "a", "d", "b"] {
        map.insert(key.to_string(), Value::Null);
    }
    assert_eq!(map.keys().map(String::as_str).collect::<Vec<_>>(), ["c", "a", "d", "b"]);
    let mut shifted = map.clone();
    shifted.shift_remove("a");
    assert_eq!(shifted.keys().map(String::as_str).collect::<Vec<_>>(), ["c", "d", "b"]);
    // `remove` is swap_remove under preserve_order: the last key takes the hole. Pinned so nobody relies on the order after it.
    map.remove("a");
    assert_eq!(map.keys().map(String::as_str).collect::<Vec<_>>(), ["c", "b", "d"]);
}

// ---- schema: the Value validator agrees with the PyValue one ------------------------------------------------------------

fn both(instance: &str, schema: &str) -> Result<Vec<(String, String)>, (String, String)> {
    let (i, s) = (val(instance), val(schema));
    let native = validate_native(&i, &s).map_err(|e| (e.class.to_string(), e.message));
    let py = validate_py(&PyValue::from(i), &PyValue::from(s)).map_err(|e| (e.class.to_string(), e.message));
    assert_eq!(native, py, "instance {instance} schema {schema}");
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
        (r#"{"a":1}"#, r#"{"properties":{"a":{"type":"string"},"b":{"type":"integer"}}}"#),
        (r#"{"a":1,"x":2,"y":3}"#, r#"{"properties":{"a":{}},"additionalProperties":false}"#),
        (r#"{"a":1,"x":"s","y":3}"#, r#"{"properties":{"a":{}},"additionalProperties":{"type":"integer"}}"#),
        (r#"{"o":{"x":1}}"#, r#"{"properties":{"o":{"required":["y"],"additionalProperties":false,"properties":{}}}}"#),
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
        (r#"18446744073709551615"#, r#"{"const":18446744073709551615}"#),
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
        (r#"{"l":[[1],["x"]]}"#, r#"{"properties":{"l":{"items":{"items":{"type":"integer"}}}}}"#),
        (r#"{"a":1}"#, r#"{"allOf":[{"required":["b"]},{"properties":{"a":{"type":"string"}}}]}"#),
        (r#"{"k":"x"}"#, r#"{"if":{"properties":{"k":{"const":"x"}}},"then":{"required":["v"]},"else":{"required":["w"]}}"#),
        (r#"{"k":"y"}"#, r#"{"if":{"properties":{"k":{"const":"x"}}},"then":{"required":["v"]},"else":{"required":["w"]}}"#),
        (r#"{"k":"y"}"#, r#"{"if":{"properties":{"k":{"const":"x"}}},"then":{"required":["v"]}}"#),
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
        if !both(instance, schema).expect("these cases are readable schemas").is_empty() {
            violated += 1;
        }
    }
    assert!(violated > 25, "the case set must exercise violations, got {violated}");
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
    for (instance, schema) in [
        (r#"1"#, r#"{"type":"float"}"#),
        (r#"1"#, r#"{"type":[7]}"#),
        (r#"1"#, r#"{"$ref":"http://x/y"}"#),
        (r#"1"#, r##"{"$ref":"#/definitions/missing"}"##),
        (r#"1"#, r#"{"$ref":5}"#),
        (r#"{"a":1}"#, r#"{"properties":{"a":{"type":"nope"}}}"#),
    ] {
        let err = both(instance, schema).expect_err("an unreadable schema raises");
        assert!(["ValueError", "KeyError"].contains(&err.0.as_str()), "{err:?}");
    }
    let err = both(r#"1"#, r#"{"type":"float"}"#).unwrap_err();
    assert_eq!(err.1, "completion_gate: schema uses unsupported type keyword 'float'");
}

#[test]
fn schema_at_labels_from_a_path() {
    use agent_runtime_support::schema_value::validate_against_schema_at;
    let root = val(r#"{"definitions":{"d":{"required":["k"]}}}"#);
    let sub = val(r##"{"$ref":"#/definitions/d"}"##);
    let v = validate_against_schema_at(&val("{}"), &sub, &root, "rec").unwrap();
    assert_eq!(v, [("SCHEMA_MISSING_REQUIRED_KEY:rec.k".to_string(), "rec.k: required property is missing".to_string())]);
}
