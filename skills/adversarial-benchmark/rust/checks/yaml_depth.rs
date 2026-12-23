//! How deep a manifest may nest, and what a shared alias costs, for the common YAML reader
//! (`agent_runtime_support::yaml`). The reader stops at [`MAX_DEPTH`] levels of nesting and at [`MAX_NODES`] nodes after alias
//! and merge expansion; both are errors, not crashes. `roofline yaml-depth` reports whether a document is within the limit as
//! `{"limit": n, "within_limit": bool, "message": text}`.

#[path = "common.rs"]
mod common;

use agent_runtime_support::serde_json::{self, Value};
use agent_runtime_support::yaml::{MAX_DEPTH, MAX_NODES};
use common::command;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Report {
    limit: usize,
    within_limit: bool,
    message: String,
}

fn depth_report(text: &str) -> (i32, Report) {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "yaml_depth_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).expect("scratch");
    let path = dir.join("document.yaml");
    std::fs::write(&path, text).expect("document");
    let output = command(
        env!("CARGO_BIN_EXE_roofline"),
        None,
        &["yaml-depth".to_string(), path.to_str().unwrap().to_string()],
    )
    .stdin(Stdio::null())
    .output()
    .expect("run");
    let _ = std::fs::remove_dir_all(&dir);
    let printed = String::from_utf8_lossy(&output.stdout).to_string();
    let value: Value = serde_json::from_str(&printed).expect("yaml-depth prints JSON");
    (
        output.status.code().expect("exit code"),
        Report {
            limit: value["limit"].as_u64().expect("limit") as usize,
            within_limit: value["within_limit"].as_bool().expect("within_limit"),
            message: value["message"].as_str().expect("message").to_string(),
        },
    )
}

#[test]
fn a_document_inside_the_limit_reads() {
    let nested = format!("{}x\n", "- ".repeat(100));
    let (code, report) = depth_report(&nested);
    assert_eq!(code, 0);
    assert_eq!(report.limit, MAX_DEPTH);
    assert!(report.within_limit, "{}", report.message);
    assert!(report.message.is_empty());
}

#[test]
fn a_document_past_the_limit_is_an_error_not_a_crash() {
    let nested = format!("{}x\n", "- ".repeat(MAX_DEPTH + 88));
    let (code, report) = depth_report(&nested);
    assert_eq!(code, 0, "the transport reports; it does not fail");
    assert!(!report.within_limit);
    assert!(!report.message.is_empty());
}

#[test]
fn alias_expansion_is_capped() {
    // each level aliases the one before it ten times: ten to the eighth nodes if copied, far past MAX_NODES
    let mut text = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
    for level in 1..8 {
        let previous = level - 1;
        text.push_str(&format!(
            "a{level}: &a{level} [{}]\n",
            vec![format!("*a{previous}"); 10].join(", ")
        ));
    }
    assert!(MAX_NODES < 100_000_000);
    let (code, report) = depth_report(&text);
    assert_eq!(code, 0);
    assert!(!report.within_limit, "the expansion must be refused");
}
