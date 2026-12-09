//! Check the deployed classifier and its node-identity owner.

#[path = "common.rs"]
mod common;
mod fixture_inputs;

use common::command;
use std::path::{Path, PathBuf};
use sweep_stop::classify_cell_owner::{Owners, SCRIPTS_DIR_ENV};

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
    let owners = Owners::new(Some(scripts.clone()));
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
    // the one check the self-test may skip is K-mirror, and only where the main-only fetch script is not in the checkout (a sub);
    // a skip where the script is present means the scripts directory is not the deployed one
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let skips: Vec<&str> = stdout.lines().filter(|l| l.contains("[SKIP]")).collect();
    if scripts_dir().join("../../upstream-version-watch/scripts/fetch_sub_docs.sh").is_file() {
        assert!(skips.is_empty(), "a check was skipped: {skips:?}");
    } else {
        assert!(skips.len() == 1 && skips[0].contains("[SKIP] K-mirror"), "only K-mirror may be skipped here: {skips:?}");
    }
    assert!(String::from_utf8_lossy(&output.stdout).contains("[classify_cell --self-test] OK"));
}
