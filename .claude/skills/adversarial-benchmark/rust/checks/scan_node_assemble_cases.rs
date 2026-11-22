//! The sub-side modes of `scan_node` (evs-rust-261122 b0a-sub-manifest-fix; Flag approval ref `evs-rust-261122:h1`):
//! `--confirm-sub-manifest` writes the main's confirmation into the sub's own manifest only when its compared values equal the manifest's own,
//! and `--assemble-sub-manifest` refuses a missing input. The assembly itself reads the host's probes; its pure parts are checked in
//! `role-contract/checks/sub_assembly_checks.rs` and its live run is the install canary.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("scan_node_assemble_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_scan_node"))
        .args(args)
        .current_dir(cwd)
        .env_remove("SCAN_NODE_BRIDGE")
        .output()
        .unwrap()
}

const SUB_MANIFEST: &str = "self_role: sub\ntopology: single\ncpu_arch: aarch64\ncuda_version: '132'\ngpus_per_node: 1\ngpu_model: NVIDIA TEST\ndriver_version: 580.0.1\nmodel_source: managed\nnas_model_path: /srv/models\nterraforming:\n  complete: true\n  branch_verified: true\n  scanned_at: '2026112213'\n  issued_by: sub\n  verified_rule: single:self-observed(gpus>=1)\nnodes:\n- role: main\n  host: main.invalid\n- role: sub\n  host: sub.invalid\n";

fn record(gpu: &str, by: &str) -> String {
    format!("{{\"confirmed_by\":\"{by}\",\"confirmed_at\":\"2026-11-22T13:40:00Z\",\"topology\":\"single\",\"gpus_per_node\":1,\"gpu_model\":\"{gpu}\",\"driver_version\":\"580.0.1\",\"cuda_version\":\"132\"}}")
}

#[test]
fn the_sub_writes_the_mains_confirmation_only_when_the_values_equal_its_own() {
    let dir = scratch("confirm");
    let manifest = dir.join("manifest.yaml");
    let rec = dir.join("record.json");
    std::fs::write(&manifest, SUB_MANIFEST).unwrap();
    let args = |rec: &Path| vec!["--confirm-sub-manifest".to_string(), rec.display().to_string(), "--manifest".into(), manifest.display().to_string()];
    let call = |rec: &Path| {
        let owned = args(rec);
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        run(&dir, &refs)
    };

    std::fs::write(&rec, record("NVIDIA OTHER", "main")).unwrap();
    let out = call(&rec);
    assert_eq!(out.status.code(), Some(3), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stderr).contains("gpu_model"));
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), SUB_MANIFEST, "a refused record writes nothing");

    std::fs::write(&rec, record("NVIDIA TEST", "sub")).unwrap();
    assert_eq!(call(&rec).status.code(), Some(3), "only the main confirms");
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), SUB_MANIFEST);

    std::fs::write(&rec, record("NVIDIA TEST", "main")).unwrap();
    let out = call(&rec);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"readiness\": true"));
    let written = std::fs::read_to_string(&manifest).unwrap();
    assert!(written.contains("confirmed_by: main") && written.contains("2026-11-22T13:40:00Z"), "{written}");
    assert!(written.contains("issued_by: sub"));
}

#[test]
fn a_main_issued_manifest_is_never_confirmed_into_readiness() {
    let dir = scratch("mainissued");
    let manifest = dir.join("manifest.yaml");
    let rec = dir.join("record.json");
    std::fs::write(&manifest, SUB_MANIFEST.replace("issued_by: sub", "issued_by: main")).unwrap();
    std::fs::write(&rec, record("NVIDIA TEST", "main")).unwrap();
    let out = run(&dir, &["--confirm-sub-manifest", rec.to_str().unwrap(), "--manifest", manifest.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", String::from_utf8_lossy(&out.stderr));
}

/// The sub's self-assembly on a host where no GPU probe can run (an empty `PATH`: no `nvidia-smi`) refuses and leaves the sub's existing
/// manifest byte for byte as it was — the gate that stops at the missing confirmation must not let a GPU-less manifest through.
#[test]
fn assembly_without_a_gpu_probe_writes_nothing_over_the_existing_manifest() {
    let dir = scratch("nogpu");
    let empty_path = dir.join("empty-path");
    std::fs::create_dir_all(&empty_path).unwrap();
    let values = dir.join("values.yaml");
    std::fs::write(&values, "topology: single\nmodel_source: managed\nnas_model_path: /srv/models\nnodes:\n- role: main\n  host: main.invalid\n- role: sub\n  host: sub.invalid\n  hw_verified: true\n").unwrap();
    let manifest = dir.join("manifest.yaml");
    std::fs::write(&manifest, SUB_MANIFEST).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_scan_node"))
        .args(["--assemble-sub-manifest", values.to_str().unwrap(), "--out", manifest.to_str().unwrap()])
        .current_dir(&dir)
        .env_remove("SCAN_NODE_BRIDGE")
        .env("PATH", &empty_path)
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(out.stdout.is_empty(), "no assembly summary is reported for a refused assembly");
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), SUB_MANIFEST, "the existing manifest is untouched");
}

#[test]
fn the_modes_refuse_missing_inputs_as_usage() {
    let dir = scratch("usage");
    for args in [
        vec!["--assemble-sub-manifest"],
        vec!["--assemble-sub-manifest", "missing-values.yaml"],
        vec!["--confirm-sub-manifest"],
        vec!["--confirm-sub-manifest", "missing-record.json"],
    ] {
        let out = run(&dir, &args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}
