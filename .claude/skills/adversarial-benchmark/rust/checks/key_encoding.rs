//! Ordered JSON keys and native YAML mapping diagnostics.

#[path = "common.rs"]
mod common;

use common::wire_record;
use std::path::PathBuf;
use std::process::Command;

fn scratch() -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("benchmark-keys-{}", std::process::id()));
    std::fs::create_dir_all(&path).expect("scratch directory");
    path
}

#[test]
fn verdict_keeps_nested_string_keys_and_order() {
    let dir = scratch();
    let measured = dir.join("measured.json");
    let roofline = dir.join("roofline.json");
    std::fs::write(
        &measured,
        r#"{"decode_tps":{"outer":[{"\u0000yaml-key:num:1\u0000True":2,"\u0000yaml-key:num:1\u00001":3,"true":4}]},"measurement_ok":true,"completed":1,"failed":0}"#,
    )
    .unwrap();
    std::fs::write(&roofline, "{}").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_verdict_rule"))
        .arg("--measured")
        .arg(measured)
        .arg("--roofline")
        .arg(roofline)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    let text = String::from_utf8(output.stdout).unwrap();
    let record = wire_record(&text);
    let data = record.get("measured_decode_tps").unwrap();
    let nested = &data.get("outer").unwrap().items().unwrap()[0];
    let keys: Vec<_> = nested
        .members()
        .iter()
        .map(|(key, _)| key.as_str())
        .collect();
    assert_eq!(
        keys,
        [
            Some("\0yaml-key:num:1\0True"),
            Some("\0yaml-key:num:1\x001"),
            Some("true"),
        ]
    );
    assert_eq!(
        record
            .get("verdict")
            .and_then(|value| value.text())
            .and_then(|value| value.as_str()),
        Some("INVALID")
    );
}

#[test]
fn yaml_preserves_quoted_keys_and_refuses_non_string_keys() {
    let dir = scratch();
    let load = |name, yaml| {
        let file = dir.join(name);
        std::fs::write(&file, yaml).unwrap();
        Command::new(env!("CARGO_BIN_EXE_roofline"))
            .arg("yaml-load")
            .arg(file)
            .output()
            .unwrap()
    };
    let accepted = load(
        "string.yaml",
        r#"a: {"\0yaml-key:num:1\0True": 5, "true": 6}"#,
    );
    assert!(accepted.status.success());
    let text = String::from_utf8(accepted.stdout).unwrap();
    let data = wire_record(&text);
    assert_eq!(
        data.get("a").unwrap().members()[0].0.as_str(),
        Some("\0yaml-key:num:1\0True")
    );
    let refused = load("non-string.yaml", "a: {true: value}\n");
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8(refused.stdout)
        .unwrap()
        .contains("mapping keys must be strings"));
}
