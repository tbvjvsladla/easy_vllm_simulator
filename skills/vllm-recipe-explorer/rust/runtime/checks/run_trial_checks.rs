//! Characterization of the pure part of `run_trial.py`: the expected values were recorded from the original's own functions on the
//! same candidate (docker command, audit failure), plus its self-test and mock path.

use agent_runtime_support::serde_json::{self, Map, Value};
use recipe_runtime::run_trial::*;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;

const CANDIDATE: &str = r#"{"model_path_container":"/app/models/x","served_model_name":"m","max_model_len":4096,"batch":8,"max_num_batched_tokens":8192,"gpu_memory_utilization":0.9,"enforce_eager":true,"quantization":"None","moe_backend":"Auto","kv_cache_memory_bytes":1073741824,"kv_cache_quant":"fp8","tool_call_parser":"hermes","reasoning_parser":"r","model_capabilities":{"tool_call":true},"attention_backend":"FLASHINFER","extra_env":{"A":1},"serve_env":{"Z":"1","B":2}}"#;

// Rebaselined (plan_26120817 stage 2): the attention backend is the `--attention-backend` engine flag — vLLM v0.13.0 added it
// and v0.15.0 stopped reading `VLLM_ATTENTION_BACKEND`, so the original `-e VLLM_ATTENTION_BACKEND=` had no effect on any pinned vLLM.
const EXPECTED: &str = r#"docker run -d --name cn --runtime nvidia --ipc host --ulimit memlock=-1 --oom-score-adj 800 -p 8903:8903 -v /mnt/m:/app/models:ro -e MAX_JOBS=4 -e A=1 -e B=2 -e Z=1 img vllm serve /app/models/x --served-model-name m --max-model-len 4096 --max-num-seqs 8 --max-num-batched-tokens 8192 --gpu-memory-utilization 0.9 --attention-backend FLASHINFER --enforce-eager --kv-cache-memory-bytes 1073741824 --kv-cache-dtype fp8 --enable-auto-tool-choice --tool-call-parser hermes --host 0.0.0.0 --port 8903"#;

fn docker_cmd(candidate: &Map<String, Value>, image: &OsStr) -> Vec<OsString> {
    build_docker_cmd(
        candidate,
        &DockerOptions {
            image,
            container_name: OsStr::new("cn"),
            port: 8903,
            nas_mount: OsStr::new("/mnt/m"),
            tiktoken_host_path: None,
            jit_cache_root: None,
            max_jobs: Some(4),
            nas_container_root: None,
        },
    )
    .expect("docker command")
}

#[test]
fn docker_command_matches_the_original() {
    let candidate = serde_json::from_str(CANDIDATE).unwrap();
    let cmd: Vec<String> = docker_cmd(&candidate, OsStr::new("img"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    assert_eq!(cmd.join(" "), EXPECTED);
}

#[test]
fn docker_command_keeps_the_image_argument_bytes() {
    let image = OsStr::from_bytes(b"image-\xff");
    let cmd = docker_cmd(&Map::new(), image);
    assert!(cmd.iter().any(|arg| arg == image));
}

#[test]
fn audit_names_the_dropped_moe_backend() {
    let candidate = serde_json::from_str(CANDIDATE).unwrap();
    // `moe_backend: Auto` is deliberately not emitted, yet the original audit still demands the flag for a non-null field.
    let failure =
        audit_emitted(&candidate, &docker_cmd(&candidate, OsStr::new("img"))).unwrap_err();
    assert_eq!(failure.line(), "RuntimeError: emit-audit 실패 — candidate 의 비-null serve 필드가 cmd 에 누락됨: moe_backend(기대 --moe-backend) | 이 가드는 gmu 미emit 같은 회귀류 클래스를 차단한다(§9.3).");
}

#[test]
fn self_test_passes() {
    let mut log = String::new();
    assert!(self_test(&mut log).is_ok());
    assert!(log.contains("컨테이너 사망 감지(dead)"));
}

#[test]
fn mock_result_never_claims_measured() {
    let candidate = Value::Object(Map::new());
    assert!(mock_result(
        candidate,
        1,
        Value::Null,
        Value::Null,
        "l",
        PROVENANCE_MEASURED
    )
    .is_err());
}

/// camp-26120915: a harmony candidate (gpt-oss parsers) with no tiktoken host directory is refused before the container starts —
/// a trial that fetched the encodings at run time passed a smoke the compose serve plane then failed with 500.
#[test]
fn a_harmony_candidate_without_tiktoken_encodings_is_refused() {
    let harmony: Map<String, Value> = serde_json::from_str(
        r#"{"model_path_container":"/app/models/x","served_model_name":"m","reasoning_parser":"openai_gptoss","tool_call_parser":"openai","model_capabilities":{"tool_call":true,"reasoning":true}}"#,
    )
    .unwrap();
    let options = |path: Option<&'static OsStr>| DockerOptions {
        image: OsStr::new("img"),
        container_name: OsStr::new("cn"),
        port: 8903,
        nas_mount: OsStr::new("/mnt/m"),
        tiktoken_host_path: path,
        jit_cache_root: None,
        max_jobs: Some(4),
        nas_container_root: None,
    };
    let missing = build_docker_cmd(&harmony, &options(None)).unwrap_err();
    assert!(missing.line().contains("config.tiktoken_host_path 가 없다"), "{}", missing.line());
    let empty_dir = std::env::temp_dir().join(format!("tiktoken-empty-{}", std::process::id()));
    std::fs::create_dir_all(&empty_dir).unwrap();
    let empty: &'static OsStr = Box::leak(empty_dir.clone().into_os_string().into_boxed_os_str());
    let absent_file = build_docker_cmd(&harmony, &options(Some(empty))).unwrap_err();
    assert!(absent_file.line().contains("o200k_base.tiktoken 가 없다"), "{}", absent_file.line());
    std::fs::write(empty_dir.join("o200k_base.tiktoken"), b"x").unwrap();
    let cmd = build_docker_cmd(&harmony, &options(Some(empty))).expect("declared encodings mount");
    assert!(cmd.iter().any(|a| a == "TIKTOKEN_ENCODINGS_BASE=/encodings"));
    // a reasoning model outside the harmony path needs no encodings (the old capability test flagged it)
    let qwen: Map<String, Value> = serde_json::from_str(
        r#"{"model_path_container":"/app/models/x","served_model_name":"m","reasoning_parser":"qwen3","model_capabilities":{"reasoning":true}}"#,
    )
    .unwrap();
    build_docker_cmd(&qwen, &options(None)).expect("no tiktoken requirement");
    let _ = std::fs::remove_dir_all(&empty_dir);
}

// serve_flags passthrough (camp-26123121 · MiniCPM-o-5_5 needs trust-remote-code / mm limits / chat-template kwargs that have no
// first-class knob): the trial command and the triplet yaml carry the same flags with vLLM `load_config_file` semantics.
const FLAGGED: &str = r#"{"model_path_container":"/app/models/x","max_model_len":4096,"serve_flags":{"trust-remote-code":true,"limit-mm-per-prompt":{"image":2,"audio":1},"enable-prefix-caching":false,"default-chat-template-kwargs":{"enable_thinking":false}}}"#;

#[test]
fn serve_flags_reach_the_trial_command_sorted() {
    let candidate: Map<String, Value> = serde_json::from_str(FLAGGED).unwrap();
    let cmd: Vec<String> = docker_cmd(&candidate, OsStr::new("img"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    let joined = cmd.join(" ");
    assert!(joined.ends_with(r#"--max-model-len 4096 --default-chat-template-kwargs {"enable_thinking":false} --no-enable-prefix-caching --limit-mm-per-prompt {"image":2,"audio":1} --trust-remote-code --host 0.0.0.0 --port 8903"#), "{joined}");
    let raw: Vec<OsString> = cmd.into_iter().map(OsString::from).collect();
    audit_emitted(&candidate, &raw).expect("audit sees every serve flag");
}

#[test]
fn serve_flags_reach_the_triplet_yaml() {
    let recipe: Value = serde_json::from_str(r#"{"max_model_len":4096,"gpu_memory_utilization":0.9,"serve_flags":{"trust-remote-code":true,"enable-prefix-caching":false,"limit-mm-per-prompt":{"image":2}}}"#).unwrap();
    let yaml = recipe_runtime::recipe_set::build_yaml_value("/app/models/x", "x", &recipe, 8000).unwrap();
    for line in ["no-enable-prefix-caching: true", r#"limit-mm-per-prompt: {"image":2}"#, "trust-remote-code: true"] {
        assert!(yaml.lines().any(|l| l == line), "missing {line:?} in\n{yaml}");
    }
    assert!(!yaml.lines().any(|l| l == "enable-prefix-caching: false"), "false bool must not reach the yaml as a dropped key\n{yaml}");
}

#[test]
fn serve_flags_refuse_reserved_malformed_and_null() {
    for bad in [
        r#"{"serve_flags":{"max-model-len":4096}}"#,
        r#"{"serve_flags":{"no-enforce-eager":true}}"#,
        r#"{"serve_flags":{"--trust-remote-code":true}}"#,
        r#"{"serve_flags":{"Trust_Remote_Code":true}}"#,
        r#"{"serve_flags":{"trust-remote-code":null}}"#,
        r#"{"serve_flags":"trust-remote-code"}"#,
    ] {
        let candidate: Map<String, Value> = serde_json::from_str(bad).unwrap();
        assert!(build_serve_args(&candidate).is_err(), "accepted {bad}");
    }
    let empty: Map<String, Value> = serde_json::from_str(r#"{"serve_flags":{}}"#).unwrap();
    assert!(build_serve_args(&empty).unwrap().iter().all(|a| !a.starts_with("--trust")));
}

// repo root of the trial program (camp-26123121): found by the owning skill directory, not by a fixed component count — the
// old count named the checkout's parent under the canonical `skills/<skill>` layout and the trial started unprotected.
#[test]
fn owning_root_finds_the_checkout_in_both_layouts() {
    let base = std::env::temp_dir().join(format!("owning-root-{}", std::process::id()));
    let exe = base.join("repo/skills/vllm-recipe-explorer/rust/runtime/target/release");
    std::fs::create_dir_all(&exe).unwrap();
    let found = recipe_runtime::run_trial_session::owning_root(&exe.join("run_trial"));
    assert_eq!(found.as_deref(), Some(base.join("repo").as_path()));
    assert_eq!(recipe_runtime::run_trial_session::owning_root(&base.join("elsewhere/run_trial")), None);
    let _ = std::fs::remove_dir_all(&base);
}
