//! Scan-node contract checks for the clock and file boundaries, public CLI, launcher availability, and workspace env-mode correction.

use role_contract::scan_node::Failure;
use role_contract::scan_node_files::{
    read_manifest_field, read_manifest_topology, Files, ManifestReadError,
};
use role_contract::scan_node_manifest::Clock;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use sweep_stop::scan_node_boundary::{FixedClock, LocalClock, StdFiles};

fn date_hour(zone: &str) -> String {
    let output = Command::new("date")
        .arg("+%Y%m%d%H")
        .env("TZ", zone)
        .output()
        .expect("date");
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .trim()
        .to_string()
}

#[test]
fn local_clock_follows_the_system_zone_like_date() {
    for zone in [
        "Asia/Seoul",
        "UTC",
        "America/New_York",
        "Pacific/Kiritimati",
    ] {
        // the hour may roll between the two reads: compare the neighbours as well
        std::env::set_var("TZ", zone);
        let before = date_hour(zone);
        let ours = LocalClock.local_hour().to_utf8().expect("ascii");
        let after = date_hour(zone);
        assert!(
            ours == before || ours == after,
            "{zone}: LocalClock {ours} is neither date's {before} nor {after}"
        );
        assert_eq!(ours.len(), 10, "{zone}: %Y%m%d%H is ten digits: {ours}");
    }
    std::env::remove_var("TZ");
}

#[test]
fn fixed_clock_hands_back_the_literal_it_was_given() {
    let clock = FixedClock {
        hour: "2026110910".into(),
        provenance: "a literal of the check",
    };
    assert_eq!(clock.local_hour().to_utf8().as_deref(), Some("2026110910"));
    assert_eq!(clock.provenance, "a literal of the check");
}

#[test]
fn files_report_the_operating_system_faults() {
    let root = std::env::temp_dir().join(format!("scan-node-boundary-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("root");
    let plain = root.join("plain.yaml");
    std::fs::write(&plain, b"topology: single\n").expect("write");
    let closed = root.join("closed.yaml");
    std::fs::write(&closed, b"x").expect("write");
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let directory = root.join("dir");
    std::fs::create_dir_all(&directory).expect("dir");
    let bytes = |path: &std::path::Path| path.to_str().expect("utf-8").as_bytes().to_vec();
    assert!(StdFiles.exists(&bytes(&plain)));
    assert!(
        StdFiles.exists(&bytes(&closed)),
        "stat needs no read permission"
    );
    assert!(!StdFiles.exists(&bytes(&root.join("absent"))));
    assert_eq!(
        StdFiles.read(&bytes(&plain)).expect("read"),
        b"topology: single\n"
    );
    let denied = StdFiles.read(&bytes(&closed)).expect_err("mode 000");
    assert_eq!(
        (denied.errno, denied.strerror.as_str()),
        (13, "Permission denied")
    );
    let is_dir = StdFiles.read(&bytes(&directory)).expect_err("a directory");
    assert_eq!(
        (is_dir.errno, is_dir.strerror.as_str()),
        (21, "Is a directory")
    );
    let absent = StdFiles
        .read(&bytes(&root.join("absent")))
        .expect_err("absent");
    assert_eq!(
        (absent.errno, absent.strerror.as_str()),
        (2, "No such file or directory")
    );
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn manifest_reads_preserve_raw_paths_nul_and_deferred_decode_errors() {
    let root = std::env::temp_dir().join(format!("scan-node-manifest-bytes-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("fixture root");
    let file = root.join(std::ffi::OsStr::from_bytes(b"manifest-\xff.yaml"));
    std::fs::write(
        &file,
        b"\x1ctopology: \"single\" # note\r\nmodel_source:\r\n\xe2",
    )
    .expect("raw-path fixture");
    let path = file;
    let topology = read_manifest_topology(&StdFiles, &path).expect("topology before decode error");
    let blank = read_manifest_field(&StdFiles, &path, "model_source").expect("present empty field");
    let trailing = read_manifest_field(&StdFiles, &path, "nas_model_path");
    let mut nul_path = path.into_os_string();
    nul_path.push("\0suffix");
    let nul_path = std::path::PathBuf::from(nul_path);
    let absent = read_manifest_topology(&StdFiles, &nul_path);
    std::fs::remove_dir_all(root).expect("remove fixture");

    assert_eq!(topology.as_deref(), Some("single"));
    assert_eq!(blank.as_deref(), Some(""));
    assert!(matches!(
        trailing,
        Err(ManifestReadError::InvalidText(Failure::Raised(error)))
            if error.class == "UnicodeDecodeError"
                && error.message.equals("'utf-8' codec can't decode byte 0xe2 in position 0: unexpected end of data")
    ));
    assert!(matches!(absent, Ok(None)));
}

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_scan_node")
}

#[test]
fn executable_runs_the_native_scanner_command_line() {
    let run = |args: &[&str]| {
        Command::new(binary())
            .env_clear()
            .env("TMPDIR", std::env::temp_dir())
            .env("PATH", "/nonexistent")
            .env("SCAN_NODE_BRIDGE", "1")
            .env("COLUMNS", "80")
            .env("LC_ALL", "C.UTF-8")
            .args(args)
            .output()
            .expect("spawn")
    };
    let help = run(&["-h"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).starts_with("usage: scan_node.sh [-h]"));
    assert!(help.stderr.is_empty());
    let bad = run(&["--bogus"]);
    assert_eq!(bad.status.code(), Some(2), "argparse's own usage error");
    assert!(bad.stdout.is_empty());
    assert!(String::from_utf8_lossy(&bad.stderr)
        .ends_with("scan_node.sh: error: unrecognized arguments: --bogus\n"));
    let selftest = run(&["--self-test"]);
    assert_eq!(
        selftest.status.code(),
        Some(0),
        "c31: native --self-test must pass all 59 original and two sub-issuance checks\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&selftest.stdout),
        String::from_utf8_lossy(&selftest.stderr),
    );
    assert!(String::from_utf8_lossy(&selftest.stdout).ends_with("self-test: 61/61 PASS\n"));
    let gate = run(&["--emit-manifest"]);
    assert_eq!(
        gate.status.code(),
        Some(3),
        "the interview gate of the original, before any probe"
    );
}

fn launcher() -> std::path::PathBuf {
    std::fs::canonicalize(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../terraforming_node/scripts/scan_node.sh"),
    )
    .expect("launcher")
}

fn run_launcher(env: &[(&str, &str)]) -> std::process::Output {
    Command::new("/bin/bash")
        .arg(launcher())
        .env_clear()
        .env("PATH", "/nonexistent")
        .env("SCAN_NODE_BRIDGE", "1")
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .output()
        .expect("launcher")
}

#[test]
fn the_command_line_availability_probe_still_answers_without_business() {
    let output = run_launcher(
        &[
            ("SCAN_NODE_BIN", binary()),
            ("SCAN_NODE_VALIDATE_ONLY", "1"),
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    // A missing program reports 127 before the availability probe can succeed.
    let output = run_launcher(
        &[
            ("SCAN_NODE_BIN", "/nonexistent/scan_node"),
            ("SCAN_NODE_VALIDATE_ONLY", "1"),
        ],
    );
    assert_eq!(output.status.code(), Some(127));
    assert!(String::from_utf8_lossy(&output.stderr).contains("[scan_node] ERROR"));
}

/// plan_26112012 #2 (the main side): `scan_node --narrow-env-mode` narrows `envs/.env` of the workspace its owner path names to
/// mode & 0o600, prints one record and never the content, and refuses an owner path outside the launcher directory (no guess).
#[test]
fn narrow_env_mode_corrects_only_the_file_of_the_workspace_the_owner_path_names() {
    let root = std::env::temp_dir().join(format!("scan-node-env-mode-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("envs")).unwrap();
    std::fs::create_dir_all(root.join(".claude/skills/terraforming_node/scripts")).unwrap();
    let file = root.join("envs/.env");
    std::fs::write(&file, "HF_TOKEN=hf_BOUNDARY_VALUE_5\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o664)).unwrap();
    let run = |owner: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_scan_node"))
            .arg("--narrow-env-mode")
            .env("SCAN_NODE_OWNER_PATH", owner)
            .output()
            .expect("scan_node")
    };
    let mode = || std::fs::metadata(&file).unwrap().permissions().mode() & 0o7777;
    let owner = root.join(".claude/skills/terraforming_node/scripts/scan_node.sh");
    let record = |before: &str, after: &str, action: &str| {
        format!("{{\"path_rel\": \"envs/.env\", \"before\": \"{before}\", \"after\": \"{after}\", \"action\": \"{action}\", \"provenance\": \"measured\"}}\n")
    };
    let first = run(&owner);
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    assert_eq!(String::from_utf8_lossy(&first.stdout), record("664", "600", "narrowed"));
    assert_eq!(mode(), 0o600);
    let again = run(&owner);
    assert_eq!((again.status.code(), String::from_utf8_lossy(&again.stdout).into_owned()), (Some(0), record("600", "600", "unchanged")));
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    let stray = run(&root.join("elsewhere/scan_node.sh"));
    assert_eq!(stray.status.code(), Some(2));
    assert!(stray.stdout.is_empty() && String::from_utf8_lossy(&stray.stderr).contains("[scan_node] FAIL: --narrow-env-mode"));
    assert_eq!(mode(), 0o644, "no workspace, no correction");
    for out in [&first, &again, &stray] {
        let all = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(!all.contains("HF_TOKEN") && !all.contains("BOUNDARY_VALUE"), "{all}");
    }
    let _ = std::fs::remove_dir_all(&root);
}
