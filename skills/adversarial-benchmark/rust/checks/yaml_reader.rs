//! What the `yaml-load` transport of the `roofline` binary answers for a YAML file: the common reader
//! (`agent_runtime_support::yaml`, YAML 1.2 core over yaml-rust2) prints the document as compact JSON, or fails with
//! `YAMLError: <message>` and exit 1. These are contract tests of that reader as the manifest readers see it: the
//! `<<` merge, the 1.2 meaning of `yes`/`no`, and the refusals the old PyYAML recordings could not state (`.nan`, `.inf`,
//! duplicate keys, a second document, a self-referencing alias, tags outside the core set).

#[path = "common.rs"]
mod common;

use common::command;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Answer {
    code: Option<i32>,
    text: String,
}

fn load(text: &str) -> Answer {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "yaml_reader_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).expect("scratch");
    let path = dir.join("document.yaml");
    std::fs::write(&path, text).expect("document");
    let output = command(
        env!("CARGO_BIN_EXE_roofline"),
        None,
        &["yaml-load".to_string(), path.to_str().unwrap().to_string()],
    )
    .stdin(Stdio::null())
    .output()
    .expect("run");
    let _ = std::fs::remove_dir_all(&dir);
    Answer {
        code: output.status.code(),
        text: String::from_utf8_lossy(&output.stdout)
            .trim_end_matches('\n')
            .to_string(),
    }
}

fn reads_as(text: &str, json: &str) {
    let answer = load(text);
    assert_eq!(answer.code, Some(0), "{text:?}: {}", answer.text);
    assert_eq!(answer.text, json, "{text:?}");
}

fn refused(text: &str) {
    let answer = load(text);
    assert_eq!(answer.code, Some(1), "{text:?} must be refused: {}", answer.text);
    assert!(answer.text.starts_with("YAMLError: "), "{text:?}: {}", answer.text);
}

#[test]
fn plain_documents_read_as_json() {
    reads_as("a: 1\nb: [x, y]\nc: null\n", r#"{"a":1,"b":["x","y"],"c":null}"#);
    reads_as("", "null");
    reads_as("- 1.5\n- true\n- ~\n", "[1.5,true,null]");
}

#[test]
fn yaml_one_one_booleans_are_strings() {
    reads_as("a: yes\nb: no\nc: on\n", r#"{"a":"yes","b":"no","c":"on"}"#);
}

#[test]
fn the_merge_key_adds_what_the_mapping_does_not_state() {
    // PyYAML's order: the merged keys first, the explicit value overriding in place.
    reads_as(
        "base: &b {x: 1, y: 2}\nuse:\n  <<: *b\n  y: 3\n",
        r#"{"base":{"x":1,"y":2},"use":{"x":1,"y":3}}"#,
    );
}

#[test]
fn what_a_value_cannot_hold_is_refused() {
    refused("a: .nan\n");
    refused("a: .inf\n");
    refused("a: 1\na: 2\n");
    refused("a: 1\n---\nb: 2\n");
    refused("a: &x [*x]\n");
    refused("a: !!binary aGk=\n");
    refused("a: !!set {x}\n");
    refused("? [1, 2]\n: x\n");
    refused("1: x\n");
    refused("true: x\n");
    refused("a: [1\n");
}

#[test]
fn an_error_names_its_place() {
    let answer = load("a: 1\nb: [2\n");
    assert!(
        answer.text.contains(" at line "),
        "the message carries a line: {}",
        answer.text
    );
}
