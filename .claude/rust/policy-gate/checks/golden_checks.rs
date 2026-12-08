use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).unwrap()
}

#[test]
fn launcher_runs_the_native_program() {
    let launcher = repo().join(policy_gate::inputs::COMPLETION_GATE_LAUNCHER.rel);
    let out = Command::new("bash")
        .arg(&launcher)
        .arg("--help")
        .env("COMPLETION_GATE_BIN", env!("CARGO_BIN_EXE_completion_gate"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(
        help.to_ascii_lowercase()
            .contains("usage: completion_gate.sh"),
        "{help}"
    );
    assert!(
        help.contains("verify") && help.contains("authorize"),
        "{help}"
    );
    assert!(out.stderr.is_empty());
    let missing = Command::new("bash")
        .arg(&launcher)
        .env("COMPLETION_GATE_BIN", "/nonexistent/completion_gate")
        .output()
        .unwrap();
    assert_eq!(
        missing.status.code(),
        Some(127),
        "absent native program = exit 127, never a Python start"
    );
    assert!(String::from_utf8_lossy(&missing.stderr).contains("build_rust_packages.sh"));
}

#[test]
fn flat_certificate_parser_contract() {
    use policy_gate::completion_gate::*;
    let base = "schema_version: 1\nrecord_type: benchmark_certificate\nverdict: PASS\nmodel: m\ngpu_model: \"NVIDIA GB10\"\nvllm_version: 0.18.0\nquantization: mxfp4\ntopology: single\ntensor_parallel_size: 1\n";
    let (f, ok) =
        parse_flat_certificate(&format!("{base}measured_utc: \"2026-09-03T12:00:00Z\"\n"));
    assert!(ok);
    assert_eq!(f.get("gpu_model"), Some("NVIDIA GB10"));
    assert_eq!(
        certificate_run_key(&f).unwrap().last().unwrap(),
        "2026-09-03T12:00:00Z"
    );
    let (f2, ok2) = parse_flat_certificate(base);
    assert!(ok2 && certificate_run_key(&f2).is_none());
    assert!(!parse_flat_certificate("a:\n  nested: 1\n").1);
    assert!(!parse_flat_certificate("a: 1\na: 2\n").1);
    assert!(
        !parse_flat_certificate("a: 1 \n").1,
        "trailing whitespace is not flat"
    );
    assert_eq!(CERTIFICATE_RUN_KEY_FIELDS[6], "measured_utc");
    assert!(!CERTIFICATE_RUN_KEY_FIELDS.contains(&"image_digest"));
    assert_eq!(
        certificate_grade(&parse_flat_certificate("benchmark_mode: lite\n").0),
        Some("lite")
    );
    assert_eq!(
        certificate_grade(&parse_flat_certificate("x: 1\n").0),
        Some("full")
    );
    assert_eq!(
        certificate_grade(&parse_flat_certificate("benchmark_mode: odd\n").0),
        None
    );
}
