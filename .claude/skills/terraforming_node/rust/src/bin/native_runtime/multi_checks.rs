use super::*;

const WORKSPACE: &str = "/work/project";
const ENDPOINT: &str = "worker@192.0.2.2";
const TAG: &str = "fixture:v1";
const PINS: &str = "ray==2.1\ntorch==2.2\nvllm==0.3\n";

fn authority() -> Value {
    json!({
        "topology": "multi", "build_method": "docker", "docker_capable": true,
        "gpus_per_node": 1, "model_source": "managed",
        "terraforming": {"complete": true, "branch_verified": true},
        "nodes": [
            {"role": "sub", "host": "192.0.2.2", "ssh_user": "worker", "work_dir": WORKSPACE},
            {"role": "main", "host": "192.0.2.1", "ssh_user": "main", "work_dir": WORKSPACE},
        ],
    })
}

fn binding(role: &str, id: &str) -> Value {
    let pair = participants(&authority()).unwrap();
    let record = json!({"role": role, "revision": "fixture-source"});
    let campaign = json!({"topology_sections": {"multi": {
        "native_cells": ["cell"], "native_sub_host": ENDPOINT,
    }}});
    Run {
        campaign: "camp",
        cell: "cell",
        id,
        image: TAG,
    }
    .bind_campaign(&record, &pair, &campaign)
    .unwrap()
}

fn receipt(venv: &Path, stage: &Path, role: &str) -> Value {
    json!({
        "schema_version": 1, "kind": "native_wheelhouse_verify", "verdict": "PASS",
        "diagnostic_only": false, "installer": "uv", "venv": venv, "wheelhouse_dir": stage,
        "accept": {"image_node": role, "image_tag": TAG, "image_id": "fixture-approval"},
        "gates": {
            "closure": {"result": "PASS"}, "venv_create": {"result": "PASS"},
            "pip_install": {"result": "PASS"}, "installed_set": {"result": "PASS", "pins": 3},
            "pip_check": {"result": "PASS"}, "ldd": {"result": "PASS"},
            "import_cuda": {"result": "PASS"}, "installed_abi": {
                "result": "PASS", "versions": {"ray": "2.1", "torch": "2.2", "torch_cuda": "12.9", "vllm": "0.3"},
            },
        },
    })
}

#[test]
fn main_and_worker_resolve_distinct_ranks_with_identical_workspace() {
    let main = binding("main", "run");
    let sub = binding("sub", "run");
    assert_eq!(main["participant"]["rank"], 1);
    assert_eq!(sub["participant"]["rank"], 0);
    assert_eq!(sub["participant"]["node"], "sub");
    assert_eq!(sub["build_method"], "native");
    check_participant(&sub["participant"], WORKSPACE, "sub", "0", ENDPOINT).unwrap();
    check_participant(
        &main["participant"],
        WORKSPACE,
        "main",
        "1",
        "main@192.0.2.1",
    )
    .unwrap();
}

#[test]
fn readiness_refuses_mismatched_node_rank_role_and_workspace() {
    let sub = binding("sub", "run");
    for (work, role, rank, endpoint) in [
        (WORKSPACE, "sub", "0", "worker@192.0.2.9"),
        (WORKSPACE, "sub", "1", ENDPOINT),
        (WORKSPACE, "main", "0", ENDPOINT),
        ("/work/other", "sub", "0", ENDPOINT),
    ] {
        assert!(check_participant(&sub["participant"], work, role, rank, endpoint).is_err());
    }
}

#[test]
fn authority_refuses_single_missing_and_ambiguous_ranks() {
    let mut manifest = authority();
    manifest["topology"] = "single".into();
    assert!(participants(&manifest).is_err());
    manifest = authority();
    manifest["nodes"][0]["role"] = "main".into();
    assert!(participants(&manifest).is_err());
    manifest["nodes"] = json!([]);
    assert!(participants(&manifest).is_err());
}

#[test]
fn approved_staged_receipt_requires_complete_abi_and_package_set() {
    let venv = Path::new("/private/multi/venv");
    let stage = Path::new("/private/stage");
    let accept = json!({"images": [{"node": "sub", "tag": TAG, "id": "fixture-approval"}]});
    let binding = binding("sub", "run");
    let accepted = approval(&accept, &binding).unwrap();
    let report = receipt(venv, stage, "sub");
    observation(&report, accepted, venv, stage).unwrap();
    assert_eq!(package_set(&report, PINS).unwrap().len(), 3);
    assert!(package_set(&report, "ray==2.1\n").is_err());
    assert!(observation(&receipt(venv, stage, "main"), accepted, venv, stage).is_err());
    let mut incomplete = report.clone();
    incomplete["gates"]["installed_abi"]["versions"]["torch_cuda"] = Value::Null;
    assert!(observation(&incomplete, accepted, venv, stage).is_err());
    assert!(observation(&report, accepted, Path::new("/private/single/venv"), stage).is_err());
    assert!(receipt_document(br#"{"verdict":"FAIL","verdict":"PASS"}"#).is_err());
}

#[test]
fn seal_refuses_foreign_run_participant_and_single_receipt_even_at_same_paths() {
    let local = binding("sub", "run");
    let inputs = json!({"receipt": [1, 2, 3, 4]});
    let seal = json!({"schema_version": 1, "binding": local, "local_inputs": inputs});
    check_seal(&seal, &local, &inputs).unwrap();
    assert!(check_seal(&seal, &binding("sub", "other-run"), &inputs).is_err());
    assert!(check_seal(&seal, &binding("main", "run"), &inputs).is_err());
    let receipt_only = receipt(Path::new("/same/venv"), Path::new("/same/stage"), "sub");
    assert!(check_seal(&receipt_only, &local, &inputs).is_err());
    let mut incomplete = seal;
    incomplete["local_inputs"] = Value::Null;
    assert!(check_seal(&incomplete, &local, &inputs).is_err());
}

#[test]
fn atomic_seal_accepts_original_but_rejects_byte_copy_at_its_exact_path() {
    let scratch = env::temp_dir().join(format!("multi-preparation-{}", std::process::id()));
    provision::private_dir(&scratch).unwrap();
    let original = scratch.join(RECEIPT);
    let binding = binding("sub", "run");
    let bytes = receipt(&scratch.join("venv"), &scratch.join("stage"), "sub").to_string();
    provision::write_new(&original, 0o600, bytes.as_bytes()).unwrap();
    let inputs = json!({"receipt": stamp(&original, &metadata(&original).unwrap()).unwrap()});
    publish_preparation(&scratch, binding.clone(), inputs.clone()).unwrap();
    assert!(!scratch.join("prepared.pending").exists());
    let seal = receipt_document(&fs::read(scratch.join(SEAL)).unwrap()).unwrap();
    check_seal(&seal, &binding, &inputs).unwrap();

    fs::write(&original, b"same inode with changed content").unwrap();
    let edited = json!({"receipt": stamp(&original, &metadata(&original).unwrap()).unwrap()});
    assert!(check_seal(&seal, &binding, &edited).is_err());
    fs::write(&original, bytes.as_bytes()).unwrap();

    let removed = scratch.join("original.json");
    fs::rename(&original, &removed).unwrap();
    fs::copy(&removed, &original).unwrap();
    assert_eq!(fs::read(&original).unwrap(), bytes.as_bytes());
    let copied = json!({"receipt": stamp(&original, &metadata(&original).unwrap()).unwrap()});
    assert!(check_seal(&seal, &binding, &copied).is_err());
    fs::remove_dir_all(scratch).unwrap();
}
