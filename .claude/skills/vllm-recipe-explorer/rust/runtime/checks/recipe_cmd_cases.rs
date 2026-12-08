//! `recipe.py estimate` port: the Flag gate runs before the config is read (exit 4 on a tree with no manifest), the unported
//! sub-commands stop with status 2 and a named message, and an empty command line is a usage error.

use agent_runtime_support::serde_json::{self, Value};
use recipe_runtime::recipe_cmd::recipe_main;
use std::path::Path;
use std::process::Command;

fn args(items: &[&str]) -> Vec<std::ffi::OsString> {
    items
        .iter()
        .copied()
        .map(std::ffi::OsString::from)
        .collect()
}

fn isolate_fixture_repo(root: &Path) {
    let output = Command::new("git")
        .args(["init", "--quiet", "--initial-branch=single-node"])
        .arg(root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A checkout without `output/<topology>/manifest.yaml`.
fn bare_skill_root() -> (std::path::PathBuf, std::path::PathBuf) {
    // One directory per call: the tests run in parallel in one process and each removes its own base (a shared base raced).
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let base = std::env::temp_dir().join(format!("recipe_cmd_cases_{}_{n}", std::process::id()));
    let skill = base.join("x").join("y").join("z");
    std::fs::create_dir_all(&skill).unwrap();
    isolate_fixture_repo(&base);
    (base, skill)
}

#[test]
fn flag_gate_precedes_config_load() {
    let (base, root) = bare_skill_root();
    let run = recipe_main(
        &args(&["estimate", "--auto", "--config", "does/not/exist.yaml"]),
        Some("80"),
        &root,
    );
    assert_eq!(run.status, 4);
    assert!(run.stderr.contains("manifest 부재"));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn no_subcommand_stops_with_the_unported_message() {
    let (base, root) = bare_skill_root();
    for name in ["simulate", "estimate", "generate"] {
        let run = recipe_main(&args(&[name]), Some("80"), &root);
        assert_eq!(run.status, 2);
        assert!(!run.stderr.contains("미이식"), "{name}");
    }
    let _ = std::fs::remove_dir_all(base);
}

/// Reference: `python3 recipe.py simulate` / `simulate --config x.yaml` (COLUMNS=80) end with this error line and exit 2.
#[test]
fn simulate_argument_errors_match_the_original() {
    let (base, root) = bare_skill_root();
    let run = recipe_main(&args(&["simulate"]), Some("80"), &root);
    assert_eq!(run.status, 2);
    let err = run.stderr;
    assert!(err.contains("recipe.sh simulate: error: the following arguments are required: --config, --candidate"), "{err}");
    let run = recipe_main(
        &args(&["simulate", "--config", "x.yaml"]),
        Some("80"),
        &root,
    );
    assert_eq!(run.status, 2);
    let err = run.stderr;
    assert!(
        err.contains(
            "recipe.sh simulate: error: the following arguments are required: --candidate"
        ),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(base);
}

/// Reference: `python3 recipe.py generate` / `generate --config x.yaml` (COLUMNS=80) print the argparse usage plus this error
/// line and exit 2; the Flag gate does not run before argument parsing.
#[test]
fn generate_argument_errors_match_the_original() {
    let (base, root) = bare_skill_root();
    let run = recipe_main(&args(&["generate"]), Some("80"), &root);
    assert_eq!(run.status, 2);
    let err = run.stderr;
    assert!(err.contains("recipe.sh generate: error: the following arguments are required: --config, --recipe-id"), "{err}");
    let run = recipe_main(
        &args(&["generate", "--config", "x.yaml"]),
        Some("80"),
        &root,
    );
    assert_eq!(run.status, 2);
    let err = run.stderr;
    assert!(
        err.contains(
            "recipe.sh generate: error: the following arguments are required: --recipe-id"
        ),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn missing_command_is_a_usage_error() {
    let (base, root) = bare_skill_root();
    let run = recipe_main(&[], Some("80"), &root);
    assert_eq!(run.status, 2);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn estimate_requires_a_candidate_source() {
    let (base, root) = bare_skill_root();
    let run = recipe_main(
        &args(&["estimate", "--config", "c.yaml"]),
        Some("80"),
        &root,
    );
    assert_eq!(run.status, 2);
    let _ = std::fs::remove_dir_all(base);
}

// ── plan_26111708 B L1 · L4 · L10 ────────────────────────────────────────────────────────────────────────────────────────

/// L1: on a terraformed tree a real trial (no `--dry-run`, no `--mock-profile`) without `--image` fails loudly (exit 2) and
/// names what to pass; the docker-free paths and a named image are never refused for the image. On an unterraformed tree the
/// Flag gate answers first (exit 4, policy:TERRAFORM_FLAG_GATE) whatever the image.
#[test]
fn simulate_without_an_image_fails_loudly_and_only_for_a_real_trial() {
    let (base, root) = bare_skill_root();
    let run = recipe_main(
        &args(&["simulate", "--config", "x.yaml", "--candidate", "c.json"]),
        Some("80"),
        &root,
    );
    assert_eq!(
        run.status, 4,
        "the Flag gate precedes the image check: {}",
        run.stderr
    );
    let _ = std::fs::remove_dir_all(base);

    let tree = GenerateTree::new("l1-image", "single", 0);
    let simulate = |extra: &[&str]| {
        let mut argv = vec![
            "simulate",
            "--config",
            tree.config.as_str(),
            "--candidate",
            "c.json",
        ];
        argv.extend_from_slice(extra);
        recipe_main(&args(&argv), Some("80"), &tree.skill)
    };
    let run = simulate(&[]);
    assert_eq!(run.status, 2);
    let err = run.stderr;
    assert!(
        err.contains("--image 미지정") && err.contains("--image <IMAGE_TAG>"),
        "{err}"
    );
    let run = simulate(&["--image", ""]);
    assert_eq!(run.status, 2, "an empty image is no image");
    // Only the docker-free paths here: a named image on a terraformed tree would go on to a real trial (never in a test).
    for extra in [&["--dry-run"][..], &["--mock-profile", "m.json"][..]] {
        let run = simulate(extra);
        let err = run.stderr;
        assert!(!err.contains("--image 미지정"), "{extra:?}: {err}");
    }
    let _ = std::fs::remove_dir_all(&tree.base);
}

#[test]
fn simulate_rejects_invalid_candidate_json_before_opening_simlog() {
    let tree = candidate_tree("candidate-json");
    let input = tree.base.join("candidate.json");
    for candidate in [
        r#"{"metadata":{"bad":NaN}}"#,
        r#"{"metadata":{"bad":Infinity}}"#,
        r#"{"metadata":{"bad":-Infinity}}"#,
        r#"{"metadata":{"bad":1e400}}"#,
        r#"{"metadata":{"first":"\ud800","bad":NaN,"bad":1}}"#,
        r#"{"metadata":{"first":"\ud800","bad":-1e400,"bad":1}}"#,
    ] {
        std::fs::write(&input, candidate).unwrap();
        let run = simulate_dry_run(&tree, &input, "invalid-candidate");
        let err = run.stderr;
        assert_eq!(run.status, 1, "{candidate}: {err}");
        assert!(err.contains("--candidate 파싱 실패"), "{candidate}: {err}");
        assert!(!tree.base.join("docs/simlog").exists(), "{candidate}");
        assert_eq!(std::fs::read_to_string(&input).unwrap(), candidate);
    }
}

#[test]
fn simulate_preserves_exact_candidate_until_the_yaml_write() {
    let tree = candidate_tree("candidate-yaml");
    let input = tree.base.join("candidate.json");
    for (name, candidate) in [
        (
            "wide",
            r#"{"max_model_len":4096,"metadata":{"value":184467440737095516170}}"#,
        ),
        (
            "nested",
            r#"{"max_model_len":4096,"metadata":[{"value":-9223372036854775809}]}"#,
        ),
        (
            "surrogate",
            r#"{"max_model_len":4096,"metadata":{"value":"\ud800"}}"#,
        ),
    ] {
        std::fs::write(&input, candidate).unwrap();
        let exact = recipe_runtime::model_files::load_json_file(&input).unwrap();
        let error = exact.project_checked().unwrap_err();
        let raised = recipe_runtime::escalation::Raised::new(
            "RepresenterError",
            "yaml.representer",
            error.to_string(),
        );

        let run = simulate_dry_run(&tree, &input, name);
        let stderr = run.stderr;
        assert_eq!(run.status, 1, "{name}: {stderr}");
        assert!(run.stdout.is_empty(), "{name}");
        assert!(
            stderr.ends_with(&format!("simlog 기록 실패: {raised:?}\n")),
            "{name}: {stderr}"
        );
        let dir = tree.base.join("docs/simlog").join(name);
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "trial01_candidate.yaml",
                "trial01_profile.json",
                "trial01_vllm.log"
            ]
        );
        assert_eq!(
            std::fs::read(dir.join("trial01_profile.json")).unwrap(),
            b"null"
        );
        for file in ["trial01_candidate.yaml", "trial01_vllm.log"] {
            assert_eq!(
                std::fs::metadata(dir.join(file)).unwrap().len(),
                0,
                "{name}: {file}"
            );
        }
        assert_eq!(std::fs::read_to_string(&input).unwrap(), candidate);
    }
}

#[test]
fn simulate_keeps_last_finite_candidate_value_at_the_first_key_position() {
    let tree = candidate_tree("candidate-duplicate");
    let input = tree.base.join("candidate.json");
    std::fs::write(&input, r#"{"max_model_len":4096,"batch":1,"metadata":{"z":184467440737095516170,"a":-0,"z":3},"batch":2}"#).unwrap();
    // Baseline simulate loaded this open record as an open JSON record.
    let baseline = recipe_runtime::model_files::load_json_file(&input).unwrap();
    let baseline = baseline.project_checked().unwrap();
    let run = simulate_dry_run(&tree, &input, "duplicate-candidate");
    assert_eq!(run.status, 3, "{}", run.stderr);
    let dir = tree.base.join("docs/simlog/duplicate-candidate");
    let yaml = std::fs::read_to_string(dir.join("trial01_candidate.yaml")).unwrap();
    let rendered = agent_runtime_support::yaml::from_str(&yaml).unwrap();
    let rendered = rendered.as_object().unwrap();
    let baseline = baseline.as_object().unwrap();
    assert!(rendered.iter().take(baseline.len()).eq(baseline.iter()));
    assert_eq!(rendered.get("batch"), Some(&Value::from(2)));
    assert!(rendered["metadata"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .eq(["z", "a"]));
    assert_eq!(rendered["metadata"]["z"], 3);
    assert_eq!(rendered["metadata"]["a"].as_i64(), Some(0));
    for name in [
        "trial01_vllm.log",
        "trial01_profile.json",
        "trial01_smoke.json",
        "run_summary.json",
    ] {
        assert!(dir.join(name).is_file(), "{name}");
    }
}

#[test]
fn simulate_matches_soft_candidates_at_the_original_decimal_precision() {
    let tree = candidate_tree("soft-precision");
    let input = tree.base.join("candidate.json");
    let mock = tree.base.join("mock.json");
    std::fs::write(
        &input,
        r#"{"max_model_len":4096,"attention_backend":0.12345678901234567,
             "attention_backend_candidates":[0.12345678901234566,"right",0.12345678901234568,"wrong"]}"#,
    ).unwrap();
    std::fs::write(
        &mock,
        r#"{"vllm_profile":{"weights_gib":8,"non_kv_overhead_gib":2},
             "functional":{"passed":false,"completion_ok":false}}"#,
    )
    .unwrap();
    let run = recipe_main(
        &args(&[
            "simulate",
            "--config",
            &tree.config,
            "--candidate",
            input.to_str().unwrap(),
            "--mock-profile",
            mock.to_str().unwrap(),
            "--run-id",
            "soft-precision",
            "--cap",
            "1",
        ]),
        Some("80"),
        &tree.skill,
    );
    assert_eq!(run.status, 3, "{}", run.stderr);
    let history = std::fs::read_to_string(
        tree.base
            .join("docs/simlog/soft-precision/correction_history.jsonl"),
    )
    .unwrap();
    assert!(
        history.contains(r#""attention_backend": 0.12345678901234566"#),
        "{history}"
    );
    assert!(
        history.contains(r#""after": {"attention_backend": "right"}"#),
        "{history}"
    );
}

#[test]
fn simulate_preserves_exact_mock_profile_and_smoke_values() {
    let tree = candidate_tree("exact-profile");
    let candidate = tree.base.join("candidate.json");
    let mock = tree.base.join("mock.json");
    std::fs::write(&candidate, r#"{"max_model_len":4096}"#).unwrap();
    std::fs::write(
        &mock,
        r#"{"vllm_profile":{"weights_gib":30,"non_kv_overhead_gib":5,
             "metadata":{"values":[184467440737095516170,NaN,-0,0.12345678901234567]}},
             "functional":{"passed":false,"completion_ok":false,"metadata":-9223372036854775809}}"#,
    )
    .unwrap();

    let run = recipe_main(
        &args(&[
            "simulate",
            "--config",
            &tree.config,
            "--candidate",
            candidate.to_str().unwrap(),
            "--mock-profile",
            mock.to_str().unwrap(),
            "--run-id",
            "exact-profile",
            "--cap",
            "1",
        ]),
        Some("80"),
        &tree.skill,
    );
    assert_eq!(run.status, 3, "{}", run.stderr);
    let dir = tree.base.join("docs/simlog/exact-profile");
    assert_eq!(
        std::fs::read_to_string(dir.join("trial01_profile.json")).unwrap(),
        concat!(
            "{\n  \"weights_gib\": 30,\n  \"non_kv_overhead_gib\": 5,\n",
            "  \"metadata\": {\n    \"values\": [\n      184467440737095516170,\n",
            "      NaN,\n      0,\n      0.12345678901234566\n    ]\n  }\n}"
        ),
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("trial01_smoke.json")).unwrap(),
        "{\n  \"passed\": false,\n  \"completion_ok\": false,\n  \"metadata\": -9223372036854775809\n}",
    );
}

fn simulate_dry_run(
    tree: &GenerateTree,
    candidate: &std::path::Path,
    run_id: &str,
) -> recipe_runtime::cli::Run {
    recipe_main(
        &args(&[
            "simulate",
            "--config",
            &tree.config,
            "--candidate",
            candidate.to_str().unwrap(),
            "--dry-run",
            "--run-id",
            run_id,
        ]),
        Some("80"),
        &tree.skill,
    )
}

fn candidate_tree(label: &str) -> GenerateTree {
    let tree = GenerateTree::new(label, "single", 0);
    let mut config: Value = serde_json::from_slice(&std::fs::read(&tree.config).unwrap()).unwrap();
    config["test_device_total_gib"] = Value::from(96);
    config["safety_margin"] = Value::from(0.9);
    std::fs::write(&tree.config, config.to_string()).unwrap();
    let vocab = ".claude/skills/adversarial-benchmark/rust/src/campaign_validator.rs";
    let owner = tree.base.join(vocab);
    std::fs::create_dir_all(owner.parent().unwrap()).unwrap();
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../..")
            .join(vocab),
        owner,
    )
    .unwrap();
    tree
}

/// A terraformed checkout with a manifest in `output/single`, a model, a config and an estimate snapshot.
struct GenerateTree {
    base: std::path::PathBuf,
    skill: std::path::PathBuf,
    config: String,
}

impl GenerateTree {
    fn new(label: &str, manifest_topology: &str, nodes: usize) -> GenerateTree {
        let base = std::env::temp_dir().join(format!(
            "recipe_cmd_generate_{}_{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let skill = base.join("x").join("y").join("z");
        std::fs::create_dir_all(skill.join("feedback")).unwrap();
        isolate_fixture_repo(&base);
        std::fs::create_dir_all(base.join("output/single")).unwrap();
        let mut manifest = format!(
            "topology: {manifest_topology}\ngpus_per_node: 1\ngpu_model: \"NVIDIA GB10\"\ngpu_memory_model: unified\nmodel_source: managed\nterraforming:\n  complete: true\n  branch_verified: true\n"
        );
        if nodes > 0 {
            manifest.push_str("nodes:\n");
            for index in 0..nodes {
                manifest.push_str(&format!(
                    "  - role: {}\n",
                    if index == 0 { "main" } else { "sub" }
                ));
            }
        }
        std::fs::write(base.join("output/single/manifest.yaml"), manifest).unwrap();
        let model = base.join("nas/Org/Model");
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(
            model.join("config.json"),
            r#"{"model_type": "llama", "architectures": ["LlamaForCausalLM"], "hidden_size": 64, "num_hidden_layers": 2,
               "num_attention_heads": 4, "num_key_value_heads": 2, "vocab_size": 128, "max_position_embeddings": 4096,
               "torch_dtype": "bfloat16"}"#,
        )
        .unwrap();
        let config = base.join("config.yaml");
        std::fs::write(
            &config,
            format!(
                r#"{{"target_model": {{"path": "/app/models/Org/Model"}}, "nas_host_root": "{}", "vram_budget_gb": 96,
                    "serving": {{"config_name": "cell", "port": 18080, "served_model_name": "served"}}}}"#,
                base.join("nas").display()
            ),
        )
        .unwrap();
        std::fs::write(
            skill.join("feedback/.last_ranking.json"),
            r#"{"model_id": "Org/Model", "tp": 2, "result": {"ranked": [{"id": "r1", "quantization": null, "max_model_len": 4096, "gpu_memory_utilization": 0.9}]}}"#,
        )
        .unwrap();
        GenerateTree {
            base,
            skill,
            config: config.to_str().unwrap().to_string(),
        }
    }

    fn generate(&self) -> recipe_runtime::cli::Run {
        recipe_main(
            &args(&[
                "generate",
                "--config",
                &self.config,
                "--recipe-id",
                "r1",
                "--image",
                "easy-vllm:0.32.0-cu133-aarch64-source",
            ]),
            Some("80"),
            &self.skill,
        )
    }

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.base.join("output/single").join(relative)).unwrap_or_default()
    }
}

impl Drop for GenerateTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// L4 · L10 (single): the yaml listens on the compose container port, the env keeps the host port, one serving container.
#[test]
fn generate_on_a_single_manifest_listens_on_the_container_port() {
    let tree = GenerateTree::new("single", "single", 0);
    let run = tree.generate();
    assert_eq!(run.status, 0, "{}", run.stderr);
    let yaml = tree.read("configs/cell.yaml");
    let env = tree.read("envs/.env.cell");
    assert!(yaml.lines().any(|l| l == "port: 8000"), "{yaml}");
    assert!(
        !yaml.contains("tensor-parallel-size") && !yaml.contains("distributed-executor-backend"),
        "{yaml}"
    );
    assert!(
        env.lines().any(|l| l == "SERVING_PORT=18080")
            && env
                .lines()
                .any(|l| l == "CONTAINER_NAME=cell-serving-container"),
        "{env}"
    );
    assert!(
        !env.contains("MASTER_CONTAINER_NAME") && !env.contains("TIKTOKEN_ENABLED"),
        "{env}"
    );
}

#[test]
fn generate_preserves_an_exact_ranking_record() {
    let tree = GenerateTree::new("exact-ranking", "single", 0);
    let feedback = tree.base.join("x/y/z/feedback");
    let snapshot = feedback.join(".last_ranking.json");
    let ranking = r#"{"tp":2,"vram_budget_gb":-0,"result":{"ranked":[
        {"id":"r1","max_model_len":4096,"gpu_memory_utilization":0.9,
         "estimated_total_gib":184467440737095516170,"warning":NaN}
    ],"failed":{"invalid_bucket":true}}}"#;
    std::fs::write(&snapshot, ranking).unwrap();

    let run = tree.generate();
    assert_eq!(run.status, 0, "{}", run.stderr);
    assert!(!tree.read("configs/cell.yaml").is_empty());
    let record = std::fs::read_to_string(feedback.join("recipe_feedback.jsonl")).unwrap();
    assert!(record.contains(r#""vram_budget_gb": 0, "estimated_vram_gb": 184467440737095516170,"#));
    assert!(record.contains(r#""error_type": NaN,"#));
    assert_eq!(std::fs::read_to_string(snapshot).unwrap(), ranking);
}

/// L10 (multi): the manifest's topology (not the branch) gives TP/Ray, the host-network port and the multi env keys.
#[test]
fn generate_on_a_multi_manifest_emits_the_distributed_shape() {
    let tree = GenerateTree::new("multi", "multi", 2);
    let run = tree.generate();
    assert_eq!(run.status, 0, "{}", run.stderr);
    let yaml = tree.read("configs/cell.yaml");
    let env = tree.read("envs/.env.cell");
    for line in [
        "port: 18080",
        "tensor-parallel-size: 2",
        "distributed-executor-backend: ray",
    ] {
        assert!(yaml.lines().any(|l| l == line), "{line}\n{yaml}");
    }
    for line in [
        "SERVING_PORT=18080",
        "MASTER_CONTAINER_NAME=cell-master-container",
        "SLAVE_CONTAINER_NAME=cell-slave-container",
        "IMAGE_TAG=easy-vllm:0.32.0-cu133-aarch64-source",
        "BUILD_DOCKERFILE=Dockerfile.source-build",
        "VLLM_REF=v0.32.0",
    ] {
        assert!(env.lines().any(|l| l == line), "{line}\n{env}");
    }
    assert!(
        !env.contains("TIKTOKEN_ENABLED") && !env.lines().any(|l| l.starts_with("CONTAINER_NAME=")),
        "{env}"
    );
}

/// L10 negatives: a topology the manifest does not name as single/multi, and a multi manifest whose TP is 1, stop with 5 and
/// write nothing (no silent single).
#[test]
fn generate_refuses_a_topology_it_cannot_shape() {
    for (label, topology, nodes) in [("unknown", "dual", 0), ("multi-tp1", "multi", 0)] {
        let tree = GenerateTree::new(label, topology, nodes);
        // The multi-tp1 snapshot must not carry a TP of its own: TP comes from the manifest (nodes × gpus_per_node).
        if label == "multi-tp1" {
            let snapshot = tree.skill.join("feedback/.last_ranking.json");
            std::fs::write(snapshot, r#"{"model_id": "Org/Model", "result": {"ranked": [{"id": "r1", "quantization": null, "max_model_len": 4096, "gpu_memory_utilization": 0.9}]}}"#).unwrap();
        }
        let run = tree.generate();
        assert_eq!(run.status, 5, "{label}: {}", run.stderr);
        assert!(tree.read("configs/cell.yaml").is_empty(), "{label}");
    }
}
