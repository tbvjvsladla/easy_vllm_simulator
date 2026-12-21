//! Contract cases for `agent_runtime_support::yaml`: the reader rules (merge, anchors, tags, keys, limits), the writer's line
//! shapes, and the write-then-read round trip. No clock, no files, no processes.

use agent_runtime_support::serde_json::{json, Value};
use agent_runtime_support::yaml::{
    from_slice, from_str, to_block_text, YamlError, MAX_DEPTH, MAX_NODES,
};

fn read(text: &str) -> Value {
    from_str(text).unwrap_or_else(|e| panic!("{text:?} should read: {e}"))
}

fn refuse(text: &str) -> YamlError {
    match from_str(text) {
        Ok(v) => panic!("{text:?} should be refused, read as {v}"),
        Err(e) => e,
    }
}

fn refuse_with(text: &str, needle: &str) -> YamlError {
    let e = refuse(text);
    assert!(
        e.message.contains(needle),
        "{text:?}: message {:?} lacks {needle:?}",
        e.message
    );
    e
}

// ── merge ──

const COMPOSE: &str = "\
x-gpu-common: &gpu-common
  image: vllm:latest
  build:
    dockerfile: Dockerfile.vllm
    context: .
  environment:
    A: \"1\"
services:
  vllm:
    <<: *gpu-common
    container_name: vllm
    environment:
      B: \"2\"
  other:
    container_name: other
    <<: [*gpu-common, {image: lost}]
";

#[test]
fn compose_merge_reaches_build_dockerfile() {
    let v = read(COMPOSE);
    assert_eq!(
        v["services"]["vllm"]["build"]["dockerfile"],
        json!("Dockerfile.vllm")
    );
    assert_eq!(
        v["services"]["other"]["build"]["dockerfile"],
        json!("Dockerfile.vllm")
    );
    // The explicit key wins over the merged one, wholesale (no deep merge).
    assert_eq!(v["services"]["vllm"]["environment"], json!({"B": "2"}));
    // Earlier mapping of a merge sequence wins.
    assert_eq!(v["services"]["other"]["image"], json!("vllm:latest"));
    assert!(v["services"]["vllm"].get("<<").is_none());
}

fn keys(v: &Value) -> Vec<&str> {
    v.as_object().unwrap().keys().map(String::as_str).collect()
}

// The merge cases below read the same (values and key order) through the PyYAML port this layer replaced (c1dadf06).

#[test]
fn an_explicit_key_overrides_a_merged_one_in_the_merged_place() {
    let v = read("base: &b {x: 1, y: 2, z: 3}\nm:\n  <<: *b\n  y: 20\n  w: 0\n");
    assert_eq!(keys(&v["m"]), ["x", "y", "z", "w"]);
    assert_eq!(v["m"], json!({"x": 1, "y": 20, "z": 3, "w": 0}));
    // Wherever the `<<` stands among the explicit keys, the merged keys come first.
    let v = read("a: &a {x: 1, y: 1}\nb: &b {y: 2, z: 2}\nm:\n  k: 0\n  <<: [*a, *b]\n  y: 9\n");
    assert_eq!(keys(&v["m"]), ["y", "z", "x", "k"]);
    assert_eq!(v["m"]["y"], json!(9));
    // No deep merge: the explicit value replaces the merged one whole.
    assert_eq!(
        read("a: &a {n: {p: 1}}\nm:\n  <<: *a\n  n: {q: 2}\n")["m"]["n"],
        json!({"q": 2})
    );
}

#[test]
fn of_two_merge_keys_the_later_wins() {
    let v = read("a: &a {x: 1, y: 1}\nb: &b {y: 2, z: 2}\nm:\n  <<: *a\n  <<: *b\n");
    assert_eq!(v["m"], json!({"x": 1, "y": 2, "z": 2}));
    assert_eq!(keys(&v["m"]), ["x", "y", "z"]);
}

#[test]
fn in_a_merge_sequence_the_earlier_mapping_wins() {
    let v = read("a: &a {x: 1, y: 1}\nb: &b {y: 2, z: 2}\nm:\n  <<: [*a, *b]\n");
    assert_eq!(v["m"], json!({"y": 1, "z": 2, "x": 1}));
    assert_eq!(keys(&v["m"]), ["y", "z", "x"]);
}

#[test]
fn a_merge_sequence_then_a_merge_mapping_then_an_explicit_key() {
    let v = read("a: &a {x: 1, y: 1}\nb: &b {y: 2, z: 2}\nc: &c {z: 3, w: 3}\nm:\n  <<: [*a, *b]\n  <<: *c\n  q: 0\n");
    assert_eq!(v["m"], json!({"y": 1, "z": 3, "x": 1, "w": 3, "q": 0}));
    assert_eq!(keys(&v["m"]), ["y", "z", "x", "w", "q"]);
}

#[test]
fn quoted_merge_key_is_an_ordinary_key() {
    assert_eq!(
        read("a: &a {x: 1}\nb:\n  \"<<\": *a\n")["b"],
        json!({"<<": {"x": 1}})
    );
}

#[test]
fn merge_of_a_non_mapping_is_refused() {
    refuse_with("a:\n  <<: 5\n", "merge");
    refuse_with("a:\n  <<: [1, 2]\n", "merge");
    // One mapping in the sequence is not enough: every element must be a mapping.
    refuse_with("a: &a {x: 1}\nm:\n  <<: [*a, 1]\n", "merge");
    refuse_with("a: &a {x: 1}\nm:\n  <<: [1, *a]\n", "merge");
}

// ── refusals ──

#[test]
fn duplicate_explicit_key_is_refused() {
    let e = refuse_with("a: 1\nb: 2\na: 3\n", "duplicate");
    assert_eq!(e.line, Some(3));
}

#[test]
fn non_string_keys_are_refused() {
    refuse_with("1: a\n", "keys must be strings");
    refuse_with("true: a\n", "keys must be strings");
    refuse_with("null: a\n", "keys must be strings");
    refuse_with("? [a, b]\n: c\n", "keys must be strings");
    assert_eq!(read("\"1\": a\n"), json!({"1": "a"}));
    assert_eq!(read("!!str 1: a\n"), json!({"1": "a"}));
}

#[test]
fn tags_outside_the_core_list_are_refused() {
    for text in [
        "a: !!binary aGk=\n",
        "a: !!timestamp 2020-01-01\n",
        "a: !!set {x}\n",
        "a: !!omap [x: 1]\n",
        "a: !!python/object:os.system x\n",
        "a: !local x\n",
        "a: !!seq [1]\nb: !!map {x: 1}\nc: !x [1]\n",
    ] {
        refuse_with(text, "tag");
    }
}

#[test]
fn core_tags_are_honoured() {
    let v = read("a: !!str 123\nb: !!int \"7\"\nc: !!float 1\nd: !!bool true\ne: !!null ''\nf: !!seq [1]\ng: !!map {x: 1}\n");
    assert_eq!(
        v,
        json!({"a": "123", "b": 7, "c": 1.0, "d": true, "e": null, "f": [1], "g": {"x": 1}})
    );
    refuse_with("a: !!int abc\n", "!!int");
    refuse_with("a: !!seq {x: 1}\n", "seq");
}

#[test]
fn nan_and_inf_are_refused() {
    for text in [
        "a: .nan\n",
        "a: .inf\n",
        "a: -.inf\n",
        "a: .NaN\n",
        "a: 1e999\n",
    ] {
        refuse_with(text, "cannot be held");
    }
}

#[test]
fn self_reference_is_refused() {
    refuse_with("a: &x [*x]\n", "contains it");
    refuse_with("a: &x {b: *x}\n", "contains it");
}

#[test]
fn unknown_alias_is_refused() {
    let e = refuse("a: *nope\n");
    assert!(e.message.contains("anchor"), "{e}");
    assert!(e.line.is_some());
}

#[test]
fn alias_expansion_has_a_node_cap() {
    // Each level doubles the node count; ten levels of ten references is far beyond the cap.
    let mut text = String::from("l0: &l0 [x, x, x, x, x, x, x, x, x, x]\n");
    for level in 1..8 {
        let previous = level - 1;
        let refs = vec![format!("*l{previous}"); 10].join(", ");
        text.push_str(&format!("l{level}: &l{level} [{refs}]\n"));
    }
    refuse_with(&text, &MAX_NODES.to_string());
}

#[test]
fn small_alias_expansion_is_fine() {
    let v = read("a: &a [1, 2]\nb: [*a, *a]\n");
    assert_eq!(v["b"], json!([[1, 2], [1, 2]]));
}

#[test]
fn nesting_has_a_depth_cap() {
    let deep = |n: usize| format!("{}1", "- ".repeat(n));
    let at_cap = from_str(&deep(MAX_DEPTH));
    assert!(at_cap.is_ok(), "{at_cap:?}");
    refuse_with(&deep(MAX_DEPTH + 1), "nesting");
    // Far past the cap the reader still stops at the cap instead of recursing with the input.
    refuse_with(&deep(200_000), "nesting");
}

/// `a0` nests `levels` flow sequences around a scalar; every next anchor nests `levels` more around the previous alias.
fn alias_chain(anchors: usize, levels: usize) -> String {
    let wrap = |inner: &str| format!("{}{inner}{}", "[".repeat(levels), "]".repeat(levels));
    let mut text = format!("a0: &a0 {}\n", wrap("1"));
    for n in 1..anchors {
        text.push_str(&format!("a{n}: &a{n} {}\n", wrap(&format!("*a{}", n - 1))));
    }
    text
}

#[test]
fn an_alias_chain_cannot_nest_past_the_depth_cap() {
    // 90 anchors of 200 levels: a small input whose last alias would stand 18,000 levels deep.
    let text = alias_chain(90, 200);
    assert!(text.len() < 40_000, "{}", text.len());
    refuse_with(&text, "nesting");
    // Two anchors already fit (1 + 200 + 200); a third does not.
    assert!(from_str(&alias_chain(2, 200)).is_ok());
    refuse_with(&alias_chain(3, 200), "nesting");
}

/// An alias landing where it fits exactly: the root mapping (1) + `levels` sequences + the aliased depth (1 + 200 + 200 = 401
/// counted from the root, so 400 for the anchored node itself).
fn alias_at(levels: usize) -> String {
    format!(
        "{}c: {}*a1{}\n",
        alias_chain(2, 200),
        "[".repeat(levels),
        "]".repeat(levels)
    )
}

#[test]
fn an_alias_just_under_the_depth_cap_is_taken_and_stays_usable() {
    let fitting = MAX_DEPTH - 1 - 400;
    let value = from_str(&alias_at(fitting)).unwrap_or_else(|e| panic!("{e}"));
    refuse_with(&alias_at(fitting + 1), "nesting");
    // The deepest value the reader gives round-trips through the writer on the test thread's own stack.
    let text = to_block_text(&value);
    assert_eq!(from_str(&text).unwrap_or_else(|e| panic!("{e}")), value);
}

#[test]
fn merging_an_alias_counts_its_depth() {
    // `b` is a mapping 200 deep. `<<: *b` stands in a mapping under the root mapping and `levels` block sequences.
    let base = format!("b: &b {}1{}\n", "{k: ".repeat(200), "}".repeat(200));
    let merged = |levels: usize| format!("{base}c:\n{}<<: *b\n", "- ".repeat(levels));
    let fitting = MAX_DEPTH - 2 - 200;
    assert!(
        from_str(&merged(fitting)).is_ok(),
        "{:?}",
        from_str(&merged(fitting))
    );
    refuse_with(&merged(fitting + 1), "nesting");
}

#[test]
fn flow_nesting_stops_at_the_parser_limit() {
    let flow = |n: usize| format!("{}1{}", "[".repeat(n), "]".repeat(n));
    assert!(from_str(&flow(255)).is_ok());
    refuse(&flow(256));
}

#[test]
fn more_than_one_document_is_refused() {
    refuse_with("a: 1\n---\nb: 2\n", "more than one document");
    assert_eq!(read("---\na: 1\n...\n"), json!({"a": 1}));
}

#[test]
fn invalid_utf8_reports_its_byte_position() {
    let bytes = b"a: 1\nb: \xff\xfe\n";
    let e = from_slice(bytes).unwrap_err();
    assert!(e.message.contains("byte 8"), "{e}");
    assert_eq!((e.line, e.column), (Some(2), Some(4)));
    assert_eq!(from_slice(b"a: 1\n").unwrap(), json!({"a": 1}));
}

#[test]
fn syntax_errors_carry_a_place() {
    let e = refuse("a: [1, 2\nb: 3\n");
    assert!(e.line.is_some() && e.column.is_some(), "{e:?}");
    assert!(e.to_string().contains("line"), "{e}");
}

// ── the rest of the reader ──

#[test]
fn bom_and_empty_documents() {
    assert_eq!(read("\u{feff}a: 1\n"), json!({"a": 1}));
    assert_eq!(read(""), Value::Null);
    assert_eq!(read("# only a comment\n"), Value::Null);
    assert_eq!(read("---\n"), Value::Null);
}

#[test]
fn integers_floats_and_plain_resolution() {
    let v = read("a: 9223372036854775807\nb: 9223372036854775808\nc: 18446744073709551616\nd: -9223372036854775808\ne: 1.5\nf: 1e3\ng: 0x1F\nh: +5\n");
    assert_eq!(v["a"], json!(9223372036854775807i64));
    assert_eq!(v["b"], json!(9223372036854775808u64));
    assert_eq!(v["c"], json!(18446744073709551616f64));
    assert!(v["c"].is_f64());
    assert_eq!(v["d"], json!(i64::MIN));
    assert_eq!(v["e"], json!(1.5));
    assert!(v["f"].is_f64());
    assert_eq!(v["g"], json!(31));
    assert_eq!(v["h"], json!(5));
    // YAML 1.2 core: the 1.1 booleans are strings.
    assert_eq!(
        read("a: yes\nb: no\nc: on\nd: off\ne: ~\nf: null\ng: true\n"),
        json!({"a": "yes", "b": "no", "c": "on", "d": "off", "e": null, "f": null, "g": true})
    );
    // Quoted and block scalars are strings.
    assert_eq!(
        read("a: '1'\nb: \"true\"\nc: |\n  x\n  y\nd: >\n  x\n  y\n"),
        json!({"a": "1", "b": "true", "c": "x\ny\n", "d": "x y\n"})
    );
}

#[test]
fn preserves_key_order() {
    let v = read("z: 1\na: 2\nm: 3\n");
    let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["z", "a", "m"]);
}

// ── writer ──

fn roundtrip(v: &Value) {
    let text = to_block_text(v);
    let back =
        from_str(&text).unwrap_or_else(|e| panic!("{v} wrote {text:?}, which does not read: {e}"));
    assert_eq!(&back, v, "{v} wrote {text:?}");
}

#[test]
fn writer_line_shapes() {
    assert_eq!(to_block_text(&json!({"a": ["x", "z"]})), "a:\n- x\n- z\n");
    assert_eq!(
        to_block_text(&json!({"self_role": "sub"})),
        "self_role: sub\n"
    );
    assert_eq!(
        to_block_text(&json!({"a": {"b": {"c": 1}}, "d": [{"e": 1, "f": 2}, [3, 4]]})),
        "a:\n  b:\n    c: 1\nd:\n- e: 1\n  f: 2\n- - 3\n  - 4\n"
    );
    assert_eq!(to_block_text(&json!({"a": [], "b": {}})), "a: []\nb: {}\n");
    assert_eq!(to_block_text(&json!([])), "[]\n");
    assert_eq!(to_block_text(&json!({})), "{}\n");
    // A plain scalar document is closed with `...`; a quoted one and a flow collection close themselves.
    for (v, text) in [
        (json!("x"), "x\n...\n"),
        (json!(null), "null\n...\n"),
        (json!(1.25), "1.25\n...\n"),
        (json!(""), "''\n"),
        (json!("yes"), "'yes'\n"),
    ] {
        assert_eq!(to_block_text(&v), text);
        assert_eq!(read(text), v);
    }
    assert_eq!(
        to_block_text(&json!({"quant_model_path": "/mnt/q/m"})),
        "quant_model_path: /mnt/q/m\n"
    );
}

#[test]
fn top_level_pairs_stay_on_one_line() {
    let text = to_block_text(
        &json!({"self_role": "sub", "m": 3, "quant_model_path": "/x y/z", "w": "a: b", "e": ""}),
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "self_role: sub",
            "m: 3",
            "quant_model_path: /x y/z",
            "w: 'a: b'",
            "e: ''"
        ]
    );
}

#[test]
fn scalar_round_trips() {
    let strings = [
        "",
        " ",
        "  x",
        "x  ",
        " x ",
        "yes",
        "no",
        "Yes",
        "NO",
        "on",
        "off",
        "y",
        "n",
        "null",
        "Null",
        "~",
        "true",
        "false",
        "1",
        "1.0",
        "-1",
        "+1",
        "1e5",
        "0x1f",
        "0o7",
        "1_000",
        "12:30",
        "2024-01-01",
        "-",
        "- x",
        "-x",
        "--flag",
        ":",
        ": ",
        "a: b",
        "a:",
        ":a",
        "a:b",
        "#",
        "# c",
        "a #b",
        "a#b",
        "x\ny",
        "x\n",
        "\n",
        "\t",
        "a\tb",
        "\r\n",
        "\u{0}",
        "\u{1b}[0m",
        "\u{7f}",
        "\u{85}",
        "\u{a0}",
        "\u{2028}",
        "\u{feff}x",
        "\u{ffff}",
        "한글",
        "café",
        "日本語 テキスト",
        "😀",
        "it's",
        "'",
        "''",
        "\"",
        "\"q\"",
        "back\\slash",
        "{a}",
        "[a]",
        "a, b",
        "&a",
        "*a",
        "!a",
        "|",
        ">",
        "%x",
        "@x",
        "`x",
        "?",
        "? x",
        "<<",
        "=",
        "---",
        "...",
        "--- x",
        ".5",
        ".inf",
        ".nan",
        "1,000",
        "a b c",
        "/mnt/models/m-1",
    ];
    for s in strings {
        roundtrip(&json!(s));
        roundtrip(&json!({ s: s }));
        roundtrip(&json!([s, [s], {"k": s}]));
        roundtrip(&json!({"k": [s, {s: [s]}]}));
    }
    for v in [
        json!(null),
        json!(true),
        json!(false),
        json!(0),
        json!(-1),
        json!(i64::MAX),
        json!(i64::MIN),
        json!(u64::MAX),
        json!(1.0),
        json!(-0.5),
        json!(1e21),
        json!(1e-7),
        json!(123456789.125),
        json!(f64::MAX),
        json!(f64::MIN_POSITIVE),
        json!([]),
        json!({}),
        json!([[]]),
        json!([{}]),
        json!({"a": [[], {}, [[1]]]}),
        json!([[1, 2], [3]]),
        json!([{"a": 1}, {"b": [1, {"c": null}]}]),
    ] {
        roundtrip(&v);
        roundtrip(&json!({"k": v.clone()}));
        roundtrip(&json!([v]));
    }
}

/// The value line `to_block_text` writes for `{"v": s}`, without `v: ` and the newline.
fn written_value(s: &str) -> String {
    let text = to_block_text(&json!({ "v": s }));
    roundtrip(&json!({ "v": s }));
    text.strip_prefix("v: ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("{text:?}"))
        .to_owned()
}

#[test]
fn addresses_and_dotted_versions_stay_plain() {
    // Line readers of these files (awk `host:` readers, `netconsole::manifest_host`) strip `"` only: a plain address is the
    // only form they read right.
    for s in [
        "192.0.2.1",
        "198.51.100.254",
        "0.31.0",
        "0.30.0rc1",
        "13.2.1",
        "1.2.3.4.5",
        "v0.31.0",
        "fe80::1",
        "aarch64",
        "sm_121",
    ] {
        assert_eq!(written_value(s), s, "{s:?} is written plain");
        assert_eq!(read(&format!("host: {s}\n"))["host"], json!(s));
    }
    // PyYAML's resolver has no `y`/`n` booleans, and the 1.2 reader none either: plain, as the earlier writer wrote them.
    for s in [
        "y",
        "n",
        "Y",
        "N",
        "yEs",
        "nULL",
        "-x",
        "?x",
        ":x",
        "a:b",
        "x?",
        "a,b",
        "1.2.3",
        "1e",
        "0b",
        "0x",
        "1:60",
        "2026-11-245",
    ] {
        assert_eq!(written_value(s), s, "{s:?} is written plain");
    }
}

#[test]
fn strings_a_reader_would_retype_are_quoted() {
    // YAML 1.1 (PyYAML resolvers): bool, null, int (binary, octal, hex, `_`, base 60), float (a `.`, base 60, inf, nan),
    // timestamp, merge, value.
    let yaml11 = [
        "yes",
        "No",
        "ON",
        "off",
        "True",
        "FALSE",
        "null",
        "Null",
        "~",
        "",
        "0",
        "-0",
        "+12",
        "017",
        "0b101",
        "0x1F",
        "0x_f",
        "1_000",
        "12:30",
        "1:30:59",
        "-1:30",
        "0.31",
        "1.",
        "1_0.5",
        "-0.5",
        ".5",
        "+.inf",
        "-.Inf",
        ".NaN",
        "1.5e+3",
        "1:30.5",
        "2026-11-24",
        "2026-11-24T10:00:00Z",
        "2026-1-2 3:04:05",
        "2026-11-24t10:00:00.5 +09:00",
        "2026-11-24 10:00:00-9",
        "<<",
        "=",
    ];
    // YAML 1.2 core (this reader) but not 1.1: exponents without a dot or sign, octal `0o`, `.inf` spellings 1.1 lacks.
    let yaml12 = ["1e3", "1E3", "-1e-3", "0o17", "1e400"];
    for s in yaml11.iter().chain(yaml12.iter()) {
        let written = written_value(s);
        assert!(
            written.starts_with('\'') || written.starts_with('"'),
            "{s:?} is written quoted, not {written:?}"
        );
    }
}

#[test]
fn long_keys_round_trip_on_both_sides_of_the_simple_key_limit() {
    // The written key, quotes included, is what the reader counts.
    let around = |written_len: usize| -> [String; 3] {
        [
            "k".repeat(written_len),
            format!("a: {}", "k".repeat(written_len - 5)),
            "é".repeat(written_len),
        ]
    };
    for written_len in [1023, 1024, 1025, 1026, 3000] {
        for key in around(written_len) {
            for v in [
                json!(1),
                json!("x"),
                json!([1, [2]]),
                json!({"in": {"deeper": 1}}),
                json!([]),
                json!({}),
            ] {
                roundtrip(&json!({ key.clone(): v.clone() }));
                roundtrip(&json!({"m": { key.clone(): v.clone(), "next": 1 }}));
                roundtrip(&json!([{ key.clone(): v.clone(), "next": 1 }]));
                roundtrip(&json!({"s": [{"first": 0, key.clone(): v.clone()}]}));
            }
        }
    }
    let written = to_block_text(&json!({ "k".repeat(1025): 1 }));
    assert!(
        written.starts_with("? "),
        "a key past the limit is written explicit"
    );
    let written = to_block_text(&json!({ "k".repeat(1024): 1 }));
    assert!(
        written.starts_with('k'),
        "a key at the limit stays a simple key"
    );
}

#[test]
fn exponent_floats_are_floats_to_a_yaml11_reader_too() {
    // A 1.1 float needs a `.` and a signed exponent; `1e21` would be a string there.
    for n in [
        1e21,
        1e-7,
        1.5e-7,
        -2.5e300,
        f64::MAX,
        f64::MIN_POSITIVE,
        5e-324,
        1e16,
        1e-5,
    ] {
        let text = to_block_text(&json!({ "v": n }));
        let written = text.strip_prefix("v: ").unwrap().trim_end();
        let (mantissa, exponent) = written
            .split_once('e')
            .unwrap_or_else(|| panic!("{n} wrote {written:?}"));
        assert!(
            mantissa.contains('.') && exponent.starts_with(['-', '+']),
            "{n} wrote {written:?}"
        );
        assert_eq!(read(&text)["v"].as_f64(), Some(n), "{n} wrote {written:?}");
    }
}

#[test]
fn whole_floats_stay_floats() {
    assert_eq!(to_block_text(&json!({"a": 1.0})), "a: 1.0\n");
    assert!(read(&to_block_text(&json!({"a": 1.0})))["a"].is_f64());
    assert!(read(&to_block_text(&json!({"a": 1})))["a"].is_i64());
}

#[test]
fn long_strings_and_keys_round_trip() {
    let long = "w ".repeat(400);
    roundtrip(&json!({ long.trim_end(): long.trim_end() }));
    roundtrip(&json!("x".repeat(5000)));
}
