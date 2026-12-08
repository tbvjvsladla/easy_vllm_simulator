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

mod build_method {
    use super::{record, scratch, Path, PathBuf};
    use agent_runtime_support::{serde_json::Value, yaml};
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Output};

    struct Fixture {
        root: PathBuf,
        bin: PathBuf,
        trace: PathBuf,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            Self::with_docker(tag, "exit 99")
        }

        /// `docker` answers the emission's daemon probe (`docker info`) with `docker`; every other call fails.
        fn with_docker(tag: &str, docker: &str) -> Self {
            let root = scratch(tag);
            let bin = root.join("fixture-bin");
            let trace = root.join("started");
            std::fs::create_dir_all(&bin).unwrap();
            for (name, script) in [
                ("git", "printf 'single-node\\n'"),
                ("nvcc", "printf 'Cuda compilation tools, release 13.2\\n'"),
                (
                    "nvidia-smi",
                    "case \"$1\" in
                    -L) printf 'GPU 0: fixture\\n';;
                    --query-gpu=name) printf 'NVIDIA TEST\\n';;
                    --query-gpu=driver_version) printf '580.0.1\\n';;
                    --query-gpu=memory.total,compute_cap) printf '16384, 12.0\\n';;
                    *) exit 99;;
                esac",
                ),
                ("docker", docker),
                ("uv", "exit 99"),
                ("vllm", "exit 99"),
                ("guidellm", "exit 99"),
            ] {
                let path = bin.join(name);
                std::fs::write(
                    &path,
                    format!("#!/bin/sh\nprintf '%s\\n' \"${{0##*/}}\" >> \"$TRACE\"\n{script}\n"),
                )
                .unwrap();
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            Self { root, bin, trace }
        }

        fn run(&self, args: &[&str]) -> Output {
            let launcher = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../terraforming_node/scripts/scan_node.sh");
            Command::new("/bin/bash")
                .arg(launcher)
                .args(args)
                .current_dir(&self.root)
                .env_clear()
                .env("PATH", &self.bin)
                .env("TRACE", &self.trace)
                .env("SCAN_NODE_BIN", env!("CARGO_BIN_EXE_scan_node"))
                .env("LOGNAME", "fixture")
                .env("LC_ALL", "C.UTF-8")
                .env("TZ", "UTC")
                .output()
                .unwrap()
        }

        fn emitted(&self, options: &[&str]) -> String {
            let mut args = vec![
                "--topology",
                "single",
                "--emit-manifest",
                "--model-source",
                "managed",
            ];
            args.extend_from_slice(options);
            let stdout = success(self.run(&args));
            let (_, yaml) = stdout
                .split_once("\n# ===== manifest ")
                .expect("emission block");
            format!("# ===== manifest {yaml}")
        }

        fn install(&self, topology: &str, bytes: &str) -> PathBuf {
            let path = self
                .root
                .join("output")
                .join(topology)
                .join("manifest.yaml");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
            path
        }

        fn trace(&self) -> String {
            match std::fs::read_to_string(&self.trace) {
                Ok(trace) => trace,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => panic!("{error}"),
            }
        }

        fn resolve(&self, topology: &str, options: &[&str]) -> Output {
            let mut args = vec!["--resolve-build-method", "--topology", topology];
            args.extend_from_slice(options);
            self.run(&args)
        }
    }

    fn success(out: Output) -> String {
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn refusal(out: Output, reason: &str) {
        assert_eq!(
            out.status.code(),
            Some(2),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(reason),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn method(body: &str) -> Value {
        yaml::from_str(body).unwrap()["build_method"].clone()
    }

    #[test]
    fn main_emits_the_install_choice_and_rereads_it_for_reconfiguration() {
        let capable = Fixture::new("capable-main");
        let docker = capable.emitted(&["--docker-capable=true"]);
        assert_eq!(method(&docker), "docker");
        assert_eq!(yaml::from_str(&docker).unwrap()["docker_capable"], true);
        let manifest = capable.install("single", &docker);
        assert_eq!(success(capable.resolve("single", &[])), "docker\n");
        assert_eq!(
            success(capable.resolve("single", &["--build-method", "native"])),
            "native\n"
        );
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), docker);

        let native = capable.emitted(&["--build-method", "native"]);
        assert_eq!(method(&native), "native");
        capable.install("single", &native);
        assert_eq!(method(&capable.emitted(&[])), "native");
        assert_eq!(success(capable.resolve("single", &[])), "native\n");
        let trace_before_refusal = capable.trace();
        refusal(
            capable.resolve("single", &["--build-method", "docker"]),
            "configure --build-method docker through Terraforming",
        );
        assert_eq!(capable.trace(), trace_before_refusal);
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), native);

        let changed = capable.emitted(&["--build-method", "docker"]);
        assert_eq!(method(&changed), "docker");
        assert_eq!(
            std::fs::read_to_string(&manifest).unwrap(),
            native,
            "main emission needs human application"
        );
        capable.install("single", &changed);
        assert_eq!(
            success(capable.resolve("single", &["--build-method", "docker"])),
            "docker\n"
        );
    }

    #[test]
    fn an_installed_manifest_without_docker_capable_is_uninitialized_and_emission_probes_the_daemon() {
        let fixture = Fixture::new("unconfirmed-docker");
        let native = "topology: single\nbuild_method: native\n";
        let manifest = fixture.install("single", native);
        refusal(
            fixture.resolve("single", &[]),
            "terraforming initialization update",
        );
        assert_eq!(
            success(fixture.resolve("single", &["--docker-capable", "true"])),
            "native\n",
            "a verified capability can stand in for the missing stored fact"
        );
        refusal(
            fixture.resolve(
                "single",
                &["--build-method", "docker", "--docker-capable", "true"],
            ),
            "configure --build-method docker through Terraforming",
        );
        assert_eq!(fixture.trace(), "");
        // Neither the flag nor the manifest carries the capability: the emission probes the daemon (unreachable here).
        refusal(
            fixture.run(&[
                "--topology",
                "single",
                "--emit-manifest",
                "--build-method",
                "docker",
            ]),
            "Docker capability is unavailable",
        );
        assert_eq!(fixture.trace(), "docker\n", "only the daemon probe ran");
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), native);
        let probed = fixture.emitted(&[]);
        assert_eq!(method(&probed), "native");
        let probed_yaml = yaml::from_str(&probed).unwrap();
        assert_eq!(probed_yaml["docker_capable"], false);
        assert_eq!(probed_yaml["docker_capable_source"], "probe:docker-info");

        let docker = fixture.emitted(&["--build-method", "docker", "--docker-capable", "true"]);
        assert_eq!(method(&docker), "docker");
        let docker_yaml = yaml::from_str(&docker).unwrap();
        assert_eq!(docker_yaml["docker_capable"], true);
        assert_eq!(docker_yaml["docker_capable_source"], "explicit:--docker-capable");
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), native);
        fixture.install("single", &docker);
        assert_eq!(success(fixture.resolve("single", &[])), "docker\n");
    }

    #[test]
    fn a_fresh_emission_records_the_probed_daemon_and_the_host_safety_floor() {
        let fixture = Fixture::with_docker(
            "fresh-probe",
            "case \"$1\" in info) printf '27.0.1\\n';; *) exit 99;; esac",
        );
        let emitted = fixture.emitted(&[]);
        let body = yaml::from_str(&emitted).unwrap();
        assert_eq!(body["build_method"], "docker", "{emitted}");
        assert_eq!(body["docker_capable"], true);
        assert_eq!(body["docker_capable_source"], "probe:docker-info");
        assert_eq!(body["gpu_memory_model"], "discrete");
        // A discrete fixture GPU has no field-verified floor: left required with its facts in the source.
        assert_eq!(body["host_safety"]["mem_floor_mib"], "__REQUIRED__");
        assert!(body["host_safety"]["mem_floor_source"]
            .as_str()
            .unwrap()
            .starts_with("underivable(gpu_memory_model=discrete"));
        // The CPU count (BUILD_JOBS render input) is probed and carries its probe as the source.
        assert!(body["host_safety"]["host_cpu_count"].as_u64().is_some_and(|n| n > 0), "{emitted}");
        assert!(matches!(
            body["host_safety"]["host_cpu_count_source"].as_str(),
            Some("probe:nproc" | "probe:/proc/cpuinfo")
        ));
        // The discrete-only VRAM watchdog margin has no field evidence: left required with the facts in the source (D6''').
        assert_eq!(body["host_safety"]["vram_margin_mib"], "__REQUIRED__", "{emitted}");
        assert!(body["host_safety"]["vram_margin_source"]
            .as_str()
            .unwrap()
            .starts_with("underivable(gpu_memory_model=discrete"));
        assert!(body["host_safety"].get("installed").is_none());
        fixture.install("single", &emitted);
        assert_eq!(success(fixture.resolve("single", &[])), "docker\n");
    }

    #[test]
    fn an_unknown_gpu_memory_model_is_not_emitted() {
        let fixture = Fixture::new("unknown-memory-model");
        let smi = fixture.bin.join("nvidia-smi");
        let script = std::fs::read_to_string(&smi)
            .unwrap()
            .replace("printf '16384, 12.0\\n'", "printf 'garbage, x\\n'");
        std::fs::write(&smi, script).unwrap();
        let out = fixture.run(&[
            "--topology",
            "single",
            "--emit-manifest",
            "--model-source",
            "managed",
            "--docker-capable",
            "true",
        ]);
        assert_ne!(out.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(!stdout.contains("# ===== manifest"), "{stdout}");
        assert!(stdout.contains("gpu_memory_model"), "{stdout}");
    }

    #[test]
    fn native_only_refuses_before_any_scanner_probe_or_runtime_command() {
        let fixture = Fixture::new("native-only");
        refusal(
            fixture.run(&[
                "--topology",
                "single",
                "--emit-manifest",
                "--docker-capable",
                "false",
                "--build-method",
                "docker",
            ]),
            "Docker capability is unavailable",
        );
        assert_eq!(fixture.trace(), "");

        let native = fixture.emitted(&["--docker-capable", "false"]);
        assert_eq!(method(&native), "native");
        assert_eq!(yaml::from_str(&native).unwrap()["docker_capable"], false);
        let manifest = fixture.install("single", &native);
        assert_eq!(success(fixture.resolve("single", &[])), "native\n");
        let trace_before_refusal = fixture.trace();
        assert!(trace_before_refusal
            .lines()
            .any(|command| command == "nvidia-smi"));
        refusal(
            fixture.resolve(
                "single",
                &["--build-method", "docker", "--docker-capable", "true"],
            ),
            "Docker capability is unavailable",
        );
        assert_eq!(fixture.trace(), trace_before_refusal);
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), native);
    }

    #[test]
    fn sub_assembly_uses_local_provisioning_and_confirmation_keeps_the_choice() {
        let fixture = Fixture::new("sub-policy");
        std::fs::write(
            fixture.root.join("values.yaml"),
            "topology: single\nbuild_method: docker\ndocker_capable: true\nmodel_source: managed\nnas_model_path: /srv/fixture\nnodes:\n- role: main\n  host: main.invalid\n- role: sub\n  host: sub.invalid\n",
        )
        .unwrap();
        refusal(
            fixture.run(&[
                "--assemble-sub-manifest",
                "values.yaml",
                "--docker-capable",
                "false",
                "--build-method",
                "docker",
            ]),
            "Docker capability is unavailable",
        );
        assert_eq!(fixture.trace(), "");
        let report = success(fixture.run(&[
            "--assemble-sub-manifest",
            "values.yaml",
            "--docker-capable",
            "false",
        ]));
        assert!(report.contains("\"readiness\": false"));
        let path = fixture.root.join("output/single/manifest.yaml");
        let body = std::fs::read_to_string(&path).unwrap();
        assert_eq!(method(&body), "native");
        assert_eq!(yaml::from_str(&body).unwrap()["docker_capable"], false);

        let _ = success(fixture.run(&["--assemble-sub-manifest", "values.yaml"]));
        assert_eq!(method(&std::fs::read_to_string(&path).unwrap()), "native");
        std::fs::write(
            fixture.root.join("record.json"),
            record("NVIDIA TEST", "main"),
        )
        .unwrap();
        let report = success(fixture.run(&["--confirm-sub-manifest", "record.json"]));
        assert!(report.contains("\"readiness\": true"));
        assert_eq!(method(&std::fs::read_to_string(&path).unwrap()), "native");
    }

    #[test]
    fn legacy_manifests_are_uninitialized_and_multi_authority_is_resolved_from_yaml() {
        let fixture = Fixture::new("legacy-resolve");
        refusal(fixture.resolve("single", &[]), "manifest.yaml");
        let legacy = "topology: single\n";
        let path = fixture.install("single", legacy);
        // A manifest without the two fields is an initialization defect: the run never assumes Docker (plan_26120817 D10).
        refusal(fixture.resolve("single", &[]), "terraforming initialization update");
        refusal(
            fixture.resolve("single", &["--docker-capable", "false"]),
            "terraforming initialization update",
        );
        assert_eq!(
            success(fixture.resolve("single", &["--docker-capable", "true", "--build-method", "native"])),
            "native\n",
            "explicit inputs supply both fields"
        );
        refusal(
            fixture.resolve(
                "single",
                &["--docker-capable", "false", "--build-method", "docker"],
            ),
            "Docker capability is unavailable",
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), legacy);
        fixture.install("single", "topology: single\nbuild_method: docker\n");
        refusal(fixture.resolve("single", &[]), "terraforming initialization update");
        refusal(
            fixture.resolve("single", &["--docker-capable", "false"]),
            "Docker capability is unavailable",
        );
        fixture.install("single", "topology: single\ndocker_capable: true\n");
        refusal(fixture.resolve("single", &[]), "terraforming initialization update");
        for (document, message) in [
            (
                "topology: single\nbuild_method: null\n",
                "build_method must be",
            ),
            (
                "topology: single\nbuild_method: Docker\n",
                "build_method must be",
            ),
            (
                "topology: single\ndocker_capable: 'false'\n",
                "docker_capable must be",
            ),
            (
                "topology: single\nbuild_method: docker\nbuild_method: native\n",
                "duplicate mapping key",
            ),
        ] {
            fixture.install("single", document);
            refusal(fixture.resolve("single", &[]), message);
        }
        fixture.install("multi", "topology: single\n");
        refusal(fixture.resolve("multi", &[]), "requested topology");
        fixture.install(
            "multi",
            "topology: multi\nself_role: sub\nbuild_method: docker\n",
        );
        refusal(fixture.resolve("multi", &[]), "main checkout");
        fixture.install(
            "multi",
            "topology: multi\nself_role: main\nbuild_method: 'native'\ndocker_capable: true\n",
        );
        assert_eq!(success(fixture.resolve("multi", &[])), "native\n");
        assert_eq!(fixture.trace(), "");
    }
}
