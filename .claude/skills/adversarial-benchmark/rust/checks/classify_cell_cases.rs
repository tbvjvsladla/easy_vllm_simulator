//! Check the deployed classifier and its node-identity owner.

#[path = "common.rs"]
mod common;
mod fixture_inputs;

use common::command;
use std::path::{Path, PathBuf};
use sweep_stop::classify_cell_owner::{Owners, SCRIPTS_DIR_ENV};
use sweep_stop::wire_text::os_text;

fn scripts_dir() -> PathBuf {
    fixture_inputs::required_path(
        SCRIPTS_DIR_ENV,
        std::env::var_os(SCRIPTS_DIR_ENV),
        "../scripts",
        Path::is_dir,
    )
}

/// Check that the deployed classifier can find its node-identity owner.
fn installed_owners() -> Owners {
    let scripts = scripts_dir();
    let owners = Owners::new(Some(os_text(scripts.as_os_str().as_encoded_bytes())));
    assert!(
        owners
            .node_identity_resolver()
            .expect("owner lookup")
            .is_some(),
        "NOT_RUN: no node identity owner for {}",
        scripts.display()
    );
    owners
}

#[test]
fn self_test_reports_success_without_skipped_checks() {
    let _ = installed_owners();
    let bin = env!("CARGO_BIN_EXE_classify_cell");
    let output = command(bin, Some("80"), &["--self-test".to_string()])
        .env(SCRIPTS_DIR_ENV, scripts_dir())
        .output()
        .expect("run");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("[SKIP]"),
        "a check was skipped"
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("[classify_cell --self-test] OK"));
}
