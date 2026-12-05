//! The pure part of `scripts/run_trial.py` (single-trial runner): the `vllm serve` argument list, the `docker run -d` command, the
//! emit audit, the `docker inspect` state parser, the host-floor gmu cap, the mock/dry-run result and the health poll with its
//! container-liveness check. The session part (a real docker run: memory watchdog, budget declaration, functional smoke, log
//! capture) lives in `run_trial_session`.

use crate::error::{Error, ErrorKind};
use crate::model_dyn::{json_float, json_text};
use crate::model_files::{ModelJson, ModelObject, ModelValue};
use crate::pyexpr::Res;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::repr_text::exact::float_repr;
use agent_runtime_support::serde_json::{json, Map, Value};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::ffi::OsStringExt;
use std::time::{Duration, Instant};

pub const PROVENANCE_MEASURED: &str = "measured";
pub const PROVENANCE_MOCK: &str = "mock";
pub const PROVENANCE_DRY_RUN: &str = "dry-run";

/// A real trial has no default image (plan_26111708 B L1): the old default `vllm-src-022:clean` named an image this node does
/// not hold, so a run without `--image` pulled and failed. The image is the measured thing's identity — it is named or the run
/// does not start (status 2, the argument-error status). This is the one text of that refusal.
pub const MISSING_IMAGE: &str = "--image 미지정 — 실서빙 트라이얼(--dry-run·--mock-profile 아님)은 docker 이미지를 명시해야 한다: --image <IMAGE_TAG> (셀 env 의 IMAGE_TAG 또는 `docker image ls` 로 확인한 로컬 보유 이미지). 기본값은 없다 — 옛 기본값 vllm-src-022:clean 은 이 노드에 없어 pull 실패로 끝났다(plan_26111708 B L1).";

/// The trial image, or the refusal text when it is absent or empty (see [`MISSING_IMAGE`]).
pub fn require_image(image: Option<&OsStr>) -> Result<&OsStr, &'static str> {
    image.filter(|text| !text.is_empty()).ok_or(MISSING_IMAGE)
}

pub const DEFAULT_TIMEOUT: f64 = 900.0;
pub const DEFAULT_PORT: i64 = 8903;
pub const NAS_MOUNT: &str = "/mnt/models";
pub const CONTAINER_MODELS: &str = "/app/models";
pub const CONTAINER_ENCODINGS: &str = "/encodings";
pub const HEALTH_POLL_INTERVAL: f64 = 3.0;
/// The host safety floor the trial watchdog trips under (single owner; lowering it is not a remedy).
pub const HOST_FLOOR_MIB: i64 = 10240;
pub const HOST_FLOOR_HEADROOM_MIB: i64 = 2048;
pub const MIN_MEASURE_KV_MIB: i64 = 4096;
/// Self-test fixture overhead only: production requires a declared overhead.
const FIXTURE_OVERHEAD_MIB: i64 = 12288; // antipattern-ok: G-B1-overhead-default

fn s(text: &str) -> Text<'static> {
    Text::from(text.to_string())
}

fn field<'a>(candidate: ModelObject<'a>, key: &str) -> ModelValue<'a> {
    candidate.field(key)
}

fn truthy(candidate: ModelObject<'_>, key: &str) -> bool {
    field(candidate, key).is_truthy()
}

fn capabilities(candidate: ModelObject<'_>) -> Option<ModelValue<'_>> {
    candidate
        .get("model_capabilities")
        .filter(|caps| caps.is_truthy())
}

fn capability(caps: Option<ModelValue<'_>>, key: &str) -> Res<bool> {
    let Some(caps) = caps else {
        return Ok(false);
    };
    Ok(caps.get(key)?.is_truthy())
}

fn int_text(value: ModelValue<'_>) -> Res<Text<'static>> {
    Ok(s(&value.int()?.to_string()))
}

fn push(args: &mut Vec<Text<'static>>, flag: &str, value: Text<'static>) {
    args.push(s(flag));
    args.push(value);
}

/// `_kv_dtype_flag(candidate)`: `str(kv_cache_quant)` or `None`.
pub fn kv_dtype_flag(candidate: &Map<String, Value>) -> Option<String> {
    kv_dtype_from_fields(ModelObject::Native(candidate))
        .map(|text| text.into_utf8().expect("serde_json strings are UTF-8"))
}

fn kv_dtype_from_fields(candidate: ModelObject<'_>) -> Option<Text<'static>> {
    let q = field(candidate, "kv_cache_quant");
    q.is_truthy().then(|| q.display_text())
}

/// `_build_serve_args(candidate)`.
pub fn build_serve_args(candidate: &Map<String, Value>) -> Res<Vec<String>> {
    Ok(serve_args_for(ModelObject::Native(candidate))?
        .into_iter()
        .map(|arg| arg.into_utf8().expect("serde_json strings are UTF-8"))
        .collect())
}

fn serve_args_for(candidate: ModelObject<'_>) -> Res<Vec<Text<'static>>> {
    let mut model_path = field(candidate, "model_path_container");
    if !model_path.is_truthy() {
        model_path = field(candidate, "model_path");
    }
    let model_path = if model_path.is_truthy() {
        model_path.display_text()
    } else {
        s(CONTAINER_MODELS)
    };
    let mut args = vec![s("vllm"), s("serve"), model_path];

    let served = field(candidate, "served_model_name");
    if served.is_truthy() {
        push(&mut args, "--served-model-name", served.display_text());
    }
    for (key, flag) in [
        ("max_model_len", "--max-model-len"),
        ("batch", "--max-num-seqs"),
        ("max_num_batched_tokens", "--max-num-batched-tokens"),
    ] {
        let value = field(candidate, key);
        if !value.is_null() {
            push(&mut args, flag, int_text(value)?);
        }
    }
    let gmu = field(candidate, "gpu_memory_utilization");
    if !gmu.is_null() {
        push(
            &mut args,
            "--gpu-memory-utilization",
            s(&float_repr(gmu.float()?)),
        );
    }
    let gdn = field(candidate, "gdn_prefill_backend");
    if gdn.is_truthy() {
        push(&mut args, "--gdn-prefill-backend", gdn.display_text());
    }
    if truthy(candidate, "enforce_eager") {
        args.push(s("--enforce-eager"));
    }
    if truthy(candidate, "language_model_only") {
        args.push(s("--language-model-only"));
    }
    let quant = field(candidate, "quantization");
    if quant.is_truthy()
        && !crate::pyexpr::lower(&quant.display_text())
            .as_str()
            .eq(&Some("none"))
    {
        push(&mut args, "--quantization", quant.display_text());
    }
    let moe = field(candidate, "moe_backend");
    if moe.is_truthy()
        && !crate::pyexpr::lower(&moe.display_text())
            .as_str()
            .eq(&Some("auto"))
    {
        push(&mut args, "--moe-backend", moe.display_text());
    }
    let kv_bytes = field(candidate, "kv_cache_memory_bytes");
    if !kv_bytes.is_null() {
        push(&mut args, "--kv-cache-memory-bytes", int_text(kv_bytes)?);
    }
    if let Some(dtype) = kv_dtype_from_fields(candidate) {
        push(&mut args, "--kv-cache-dtype", dtype);
    }
    let caps = capabilities(candidate);
    let tcp = field(candidate, "tool_call_parser");
    if tcp.is_truthy() && capability(caps, "tool_call")? {
        args.push(s("--enable-auto-tool-choice"));
        push(&mut args, "--tool-call-parser", tcp.display_text());
    }
    let rp = field(candidate, "reasoning_parser");
    if rp.is_truthy() && capability(caps, "reasoning")? {
        push(&mut args, "--reasoning-parser", rp.display_text());
    }
    push(&mut args, "--host", s("0.0.0.0"));
    push(&mut args, "--port", s(&DEFAULT_PORT.to_string()));
    Ok(args)
}

/// `_needs_tiktoken(candidate)`.
pub fn needs_tiktoken(candidate: &Map<String, Value>) -> Res<bool> {
    tiktoken_for(ModelObject::Native(candidate))
}

fn tiktoken_for(candidate: ModelObject<'_>) -> Res<bool> {
    let caps = capabilities(candidate);
    Ok(capability(caps, "tool_call")? || capability(caps, "reasoning")?)
}

/// The arguments of `_build_docker_cmd` after the candidate.
pub struct DockerOptions<'a> {
    pub image: &'a OsStr,
    pub container_name: &'a OsStr,
    pub port: i64,
    pub nas_mount: &'a OsStr,
    pub tiktoken_host_path: Option<&'a OsStr>,
    pub jit_cache_root: Option<&'a OsStr>,
    pub max_jobs: Option<i64>,
    pub nas_container_root: Option<&'a OsStr>,
}

fn joined(parts: &[&Text<'_>]) -> Text<'static> {
    let mut out = Text::default();
    for part in parts {
        out.push_text(part);
    }
    out
}

/// `_build_docker_cmd(...)`. The stderr warning of the original (a tiktoken requirement without a host path) is appended to
/// `warnings`; creating the JIT cache directories is the one file-system effect, as in the original.
pub fn build_docker_cmd(
    candidate: &Map<String, Value>,
    options: &DockerOptions,
    warnings: &mut Vec<String>,
) -> Res<Vec<OsString>> {
    let command = docker_cmd_for(ModelObject::Native(candidate), options, warnings)?;
    Ok(os_command(&command))
}

pub(crate) fn os_command(command: &[Text<'_>]) -> Vec<OsString> {
    command
        .iter()
        .map(|arg| OsString::from_vec(arg.to_os_bytes().unwrap_or_default().into_owned()))
        .collect()
}

// Keep wire values intact until the emit audit, which also sees non-scalar JSON text.
pub(crate) fn docker_cmd_for(
    candidate: ModelObject<'_>,
    options: &DockerOptions,
    warnings: &mut Vec<String>,
) -> Res<Vec<Text<'static>>> {
    let wire = |arg: &OsStr| Text::from_os_bytes(arg.as_encoded_bytes()).into_owned();
    let mut cmd: Vec<Text<'static>> = ["docker", "run", "-d", "--name"]
        .iter()
        .map(|t| s(t))
        .collect();
    cmd.push(wire(options.container_name));
    for t in [
        "--runtime",
        "nvidia",
        "--ipc",
        "host",
        "--ulimit",
        "memlock=-1",
        "--oom-score-adj",
        "800",
        "-p",
    ] {
        cmd.push(s(t));
    }
    cmd.push(s(&format!("{}:{}", options.port, DEFAULT_PORT)));
    cmd.push(s("-v"));
    let root = options
        .nas_container_root
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| OsStr::new(CONTAINER_MODELS));
    cmd.push(joined(&[
        &wire(options.nas_mount),
        &s(":"),
        &wire(root),
        &s(":ro"),
    ]));

    match options.tiktoken_host_path.filter(|p| !p.is_empty()) {
        Some(path) => {
            cmd.push(s("-v"));
            cmd.push(joined(&[
                &wire(path),
                &s(&format!(":{}:ro", CONTAINER_ENCODINGS)),
            ]));
            for env in [
                format!("TIKTOKEN_ENCODINGS_BASE={}", CONTAINER_ENCODINGS),
                format!("TIKTOKEN_RS_CACHE_DIR={}", CONTAINER_ENCODINGS),
                "TIKTOKEN_ENABLED=1".to_string(),
            ] {
                cmd.push(s("-e"));
                cmd.push(s(&env));
            }
        }
        None => {
            if tiktoken_for(candidate)? {
                warnings.push("[run_trial] WARN: candidate가 tiktoken(harmony/o200k)을 요구하나 tiktoken_host_path 미설정 — 폐쇄망 스모크 실패 가능(config.tiktoken_host_path 설정 권장).\n".to_owned());
            }
        }
    }

    if let Some(root) = options.jit_cache_root.filter(|r| !r.is_empty()) {
        for sub in ["vllm", "flashinfer"] {
            let mut host_dir = root.to_os_string();
            host_dir.push("/");
            host_dir.push(sub);
            let _ = std::fs::create_dir_all(&host_dir);
            cmd.push(s("-v"));
            cmd.push(joined(&[
                &wire(&host_dir),
                &s(&format!(":/root/.cache/{}", sub)),
            ]));
        }
    }
    if let Some(jobs) = options.max_jobs.filter(|j| *j != 0) {
        cmd.push(s("-e"));
        cmd.push(s(&format!("MAX_JOBS={}", jobs)));
    }

    let backend = field(candidate, "attention_backend");
    if backend.is_truthy() {
        cmd.push(s("-e"));
        cmd.push(joined(&[
            &s("VLLM_ATTENTION_BACKEND="),
            &backend.display_text(),
        ]));
    }
    if let Some(extra) = candidate.get("extra_env").filter(|extra| extra.is_truthy()) {
        for (key, value) in extra.mapping("items")?.iter() {
            cmd.push(s("-e"));
            cmd.push(joined(&[&Text::from(key), &s("="), &value.display_text()]));
        }
    }
    for (k, v) in crate::recipe_set::serve_env_field_pairs(field(candidate, "serve_env")) {
        cmd.push(s("-e"));
        cmd.push(joined(&[&k, &s("="), &v]));
    }
    cmd.push(wire(options.image));
    cmd.extend(serve_args_for(candidate)?);
    Ok(cmd)
}

/// `_audit_emitted(candidate, docker_cmd)`: `Err` is the `RuntimeError` of a serve field missing from the command.
pub fn audit_emitted(candidate: &Map<String, Value>, docker_cmd: &[OsString]) -> Res<()> {
    let command: Vec<_> = docker_cmd
        .iter()
        .map(|arg| Text::from_os_bytes(arg.as_encoded_bytes()))
        .collect();
    audit_fields(ModelObject::Native(candidate), &command)
}

pub(crate) fn audit_fields(candidate: ModelObject<'_>, docker_cmd: &[Text<'_>]) -> Res<()> {
    let mut cmd_str = Text::default();
    for (i, part) in docker_cmd.iter().enumerate() {
        if i > 0 {
            cmd_str.push_str(" ");
        }
        cmd_str.push_text(part);
    }
    let caps = capabilities(candidate);
    let mut flags: Vec<(&'static str, Text<'static>)> = [
        ("gpu_memory_utilization", "--gpu-memory-utilization"),
        ("max_model_len", "--max-model-len"),
        ("batch", "--max-num-seqs"),
        ("max_num_batched_tokens", "--max-num-batched-tokens"),
        ("kv_cache_memory_bytes", "--kv-cache-memory-bytes"),
        ("kv_cache_quant", "--kv-cache-dtype"),
        ("attention_backend", "VLLM_ATTENTION_BACKEND="),
        ("moe_backend", "--moe-backend"),
    ]
    .iter()
    .map(|(k, f)| (*k, s(f)))
    .collect();
    for (k, _) in crate::recipe_set::serve_env_field_pairs(field(candidate, "serve_env")) {
        flags.push(("serve_env", joined(&[&k, &s("=")])));
    }
    if truthy(candidate, "enforce_eager") {
        flags.push(("enforce_eager", s("--enforce-eager")));
    }
    if truthy(candidate, "language_model_only") {
        flags.push(("language_model_only", s("--language-model-only")));
    }
    if truthy(candidate, "gdn_prefill_backend") {
        flags.push(("gdn_prefill_backend", s("--gdn-prefill-backend")));
    }
    let quant = field(candidate, "quantization");
    if quant.is_truthy()
        && !crate::pyexpr::lower(&quant.display_text())
            .as_str()
            .eq(&Some("none"))
    {
        flags.push(("quantization", s("--quantization")));
    }
    if truthy(candidate, "tool_call_parser") && capability(caps, "tool_call")? {
        flags.push(("tool_call_parser", s("--tool-call-parser")));
    }
    if truthy(candidate, "reasoning_parser") && capability(caps, "reasoning")? {
        flags.push(("reasoning_parser", s("--reasoning-parser")));
    }
    let mut missing: Vec<String> = Vec::new();
    for (key, flag) in &flags {
        if candidate.get(key).is_some_and(|value| !value.is_null()) && !contains(&cmd_str, flag) {
            missing.push(format!(
                "{}(기대 {})",
                key,
                flag.as_str().map(str::to_owned).unwrap_or_default()
            ));
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    Err(Error::new(
        ErrorKind::Runtime,
        format!(
            "emit-audit 실패 — candidate 의 비-null serve 필드가 cmd 에 누락됨: {} | 이 가드는 gmu 미emit 같은 회귀류 클래스를 차단한다(§9.3).",
            missing.join(", ")
        ),
    ))
}

fn contains(haystack: &Text<'static>, needle: &Text<'static>) -> bool {
    if let (Some(haystack), Some(needle)) = (haystack.as_str(), needle.as_str()) {
        return haystack.contains(needle);
    }
    let (h, n) = (
        haystack.code_points().collect::<Vec<_>>(),
        needle.code_points().collect::<Vec<_>>(),
    );
    n.is_empty() || h.windows(n.len()).any(|w| w == n)
}

/// The liveness reading of one `docker inspect`: `running` | `dead` | `absent` | `unknown`.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerState {
    pub state: &'static str,
    pub detail: String,
    pub exit_code: Option<String>,
    pub oom_killed: Option<bool>,
}

fn clip(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// `parse_inspect_state(returncode, stdout, stderr)`.
pub fn parse_inspect_state(returncode: i32, stdout: &str, stderr: &str) -> ContainerState {
    let out = stdout.trim();
    let err = stderr.trim();
    let plain = |state: &'static str, detail: String| ContainerState {
        state,
        detail,
        exit_code: None,
        oom_killed: None,
    };
    if returncode != 0 {
        let low = err.to_lowercase();
        if low.contains("no such object") || low.contains("no such container") {
            return plain("absent", clip(err, 200));
        }
        let detail = if err.is_empty() {
            format!("rc={}", returncode)
        } else {
            clip(err, 200)
        };
        return plain("unknown", detail);
    }
    let parts: Vec<&str> = out.split_whitespace().collect();
    if parts.is_empty() {
        return plain("unknown", "빈 inspect 출력".to_string());
    }
    let state = match parts[0].to_lowercase().as_str() {
        "true" => "running",
        "false" => "dead",
        _ => "unknown",
    };
    ContainerState {
        state,
        detail: out.to_string(),
        exit_code: parts.get(1).map(|p| p.to_string()),
        oom_killed: parts.get(2).map(|p| p.to_lowercase() == "true"),
    }
}

/// `_container_state(name)`: one `docker inspect` (20 s limit); a missing CLI or a timeout is `unknown`.
pub fn container_state(name: &str) -> ContainerState {
    let child = std::process::Command::new("docker")
        .args([
            "inspect",
            "-f",
            "{{.State.Running}} {{.State.ExitCode}} {{.State.OOMKilled}}",
            name,
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => {
            return ContainerState {
                state: "unknown",
                detail: format!("OSError: {}", error),
                exit_code: None,
                oom_killed: None,
            }
        }
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let (mut out, mut err) = (String::new(), String::new());
                if let Some(mut pipe) = child.stdout.take() {
                    let mut bytes = Vec::new();
                    let _ = pipe.read_to_end(&mut bytes);
                    out = String::from_utf8_lossy(&bytes).into_owned();
                }
                if let Some(mut pipe) = child.stderr.take() {
                    let mut bytes = Vec::new();
                    let _ = pipe.read_to_end(&mut bytes);
                    err = String::from_utf8_lossy(&bytes).into_owned();
                }
                return parse_inspect_state(status.code().unwrap_or(-1), &out, &err);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return ContainerState {
                    state: "unknown",
                    detail: "TimeoutExpired: docker inspect".to_string(),
                    exit_code: None,
                    oom_killed: None,
                };
            }
        }
    }
}

/// What `_poll_health` returns (a dict in the original).
#[derive(Clone, Debug)]
pub struct HealthWait {
    pub healthy: bool,
    pub outcome: &'static str,
    pub waited_s: f64,
    pub polls: i64,
    pub container_state: Option<&'static str>,
    pub container_detail: Option<String>,
    pub unknown_polls: i64,
}

impl HealthWait {
    pub fn to_value(&self) -> Value {
        json!({
            "healthy": self.healthy,
            "outcome": self.outcome,
            "waited_s": (self.waited_s * 1000.0).round() / 1000.0,
            "polls": self.polls,
            "container_state": self.container_state,
            "container_detail": self.container_detail,
            "unknown_polls": self.unknown_polls,
        })
    }
}

/// One `GET /health` on the loopback port; true only for HTTP 200 (connection refused and timeouts are "not ready yet").
fn health_ok(port: i64) -> bool {
    let Ok(mut addrs) = format!("127.0.0.1:{}", port).to_socket_addrs() else {
        return false;
    };
    let Some(addr) = addrs.next() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(5)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let request = format!(
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        port
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut head = [0u8; 32];
    let mut got = 0;
    while got < 12 {
        match stream.read(&mut head[got..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    got >= 12
        && (&head[..9] == b"HTTP/1.1 " || &head[..9] == b"HTTP/1.0 ")
        && head[9..12] == *b"200"
}

/// `_poll_health(port, timeout, container_name)`: poll `/health` until HTTP 200, leaving at once when the container is dead or
/// absent. `state_of` is the liveness probe (`container_state` in production) and `interval` the poll gap; `log` receives the
/// stderr lines of the original.
pub fn poll_health(
    port: i64,
    timeout: f64,
    container_name: Option<&str>,
    state_of: &mut dyn FnMut(&str) -> ContainerState,
    interval: f64,
    log: &mut dyn FnMut(&str),
) -> HealthWait {
    let started = Instant::now();
    let deadline = started + Duration::from_secs_f64(timeout.max(0.0));
    let mut polls = 0i64;
    let mut unknown_polls = 0i64;
    let mut last_state: Option<&'static str> = None;
    let mut last_detail: Option<String> = None;
    let done =
        |healthy: bool, outcome: &'static str, polls, last_state, last_detail, unknown_polls| {
            HealthWait {
                healthy,
                outcome,
                waited_s: started.elapsed().as_secs_f64(),
                polls,
                container_state: last_state,
                container_detail: last_detail,
                unknown_polls,
            }
        };
    while Instant::now() < deadline {
        polls += 1;
        if health_ok(port) {
            return done(
                true,
                "healthy",
                polls,
                last_state,
                last_detail,
                unknown_polls,
            );
        }
        if let Some(name) = container_name.filter(|n| !n.is_empty()) {
            let info = state_of(name);
            last_state = Some(info.state);
            last_detail = Some(info.detail.clone());
            if info.state == "dead" || info.state == "absent" {
                log(&format!(
                    "[run_trial] 컨테이너 사망 감지({}) — /health 폴링 즉시 중단 (경과 {:.1}s / 타임아웃 {:.0}s). detail={}\n",
                    info.state,
                    started.elapsed().as_secs_f64(),
                    timeout,
                    info.detail
                ));
                return done(
                    false,
                    "container_died",
                    polls,
                    last_state,
                    last_detail,
                    unknown_polls,
                );
            }
            if info.state == "unknown" {
                unknown_polls += 1;
                if unknown_polls == 1 || unknown_polls % 20 == 0 {
                    log(&format!(
                        "[run_trial] ⚠ 컨테이너 생존조회 실패({}회째) — 폴링 계속(위양성 방지). {}\n",
                        unknown_polls, info.detail
                    ));
                }
            }
        }
        std::thread::sleep(Duration::from_secs_f64(interval));
    }
    done(
        false,
        "timeout",
        polls,
        last_state,
        last_detail,
        unknown_polls,
    )
}

/// The record `host_floor_gmu_cap` returns (a dict in the original).
#[derive(Clone, Debug)]
pub struct GmuCap {
    pub gmu: Option<f64>,
    pub applied: bool,
    pub reason: String,
    pub cap: Option<f64>,
    pub requested: Option<f64>,
    pub mem_total_mib: Option<i64>,
    pub mem_available_mib: Option<i64>,
    pub floor_mib: i64,
    pub headroom_mib: i64,
    pub weights_mib: Option<i64>,
    pub overhead_mib: Option<i64>,
}

impl GmuCap {
    pub fn to_value(&self) -> Res<Value> {
        let f = |value: Option<f64>| {
            value
                .map(json_float)
                .transpose()
                .map(|v| v.unwrap_or(Value::Null))
        };
        Ok(json!({
            "gmu": f(self.gmu)?,
            "applied": self.applied,
            "reason": self.reason,
            "cap": f(self.cap)?,
            "requested": f(self.requested)?,
            "mem_total_mib": self.mem_total_mib,
            "mem_available_mib": self.mem_available_mib,
            "floor_mib": self.floor_mib,
            "headroom_mib": self.headroom_mib,
            "weights_mib": self.weights_mib,
            "overhead_mib": self.overhead_mib,
        }))
    }
}

/// `host_floor_gmu_cap(...)`: cap a measuring trial's gmu to the host safety floor (never lowering the floor).
pub fn host_floor_gmu_cap(
    requested_gmu: Option<f64>,
    mem_total_mib: Option<i64>,
    mem_available_mib: Option<i64>,
    floor_mib: i64,
    weights_mib: Option<i64>,
    overhead_mib: Option<i64>,
) -> GmuCap {
    let mut info = GmuCap {
        gmu: requested_gmu,
        applied: false,
        reason: String::new(),
        cap: None,
        requested: requested_gmu,
        mem_total_mib,
        mem_available_mib,
        floor_mib,
        headroom_mib: HOST_FLOOR_HEADROOM_MIB,
        weights_mib,
        overhead_mib,
    };
    let Some(requested) = requested_gmu else {
        info.reason = "gmu_unset".into();
        return info;
    };
    let (total, avail) = match (mem_total_mib, mem_available_mib) {
        (Some(t), Some(a)) if t != 0 && a != 0 && t > 0 => (t, a),
        _ => {
            info.reason = "meminfo_unavailable".into();
            return info;
        }
    };
    let cap = (avail - floor_mib - HOST_FLOOR_HEADROOM_MIB) as f64 / total as f64;
    let cap = ((cap * 10000.0).trunc() as i64) as f64 / 10000.0;
    info.cap = Some(cap);
    if cap >= requested {
        info.reason = "not_needed".into();
        return info;
    }
    if cap <= 0.0 {
        info.reason = "cap_nonpositive".into();
        return info;
    }
    let Some(weights) = weights_mib else {
        info.reason = "weights_unknown".into();
        return info;
    };
    let allowed = cap * total as f64;
    let need = weights + overhead_mib.unwrap_or(0) + MIN_MEASURE_KV_MIB;
    if allowed < need as f64 {
        info.reason = format!(
            "cap_infeasible(allowed={}MiB < need={}MiB)",
            allowed.trunc() as i64,
            need
        );
        return info;
    }
    info.gmu = Some(cap);
    info.applied = true;
    info.reason = "capped_to_host_floor".into();
    info
}

/// `_mock_result(...)`: the dry-run/mock record; it never claims measured provenance.
pub fn mock_result(
    candidate: Value,
    trial_number: i64,
    vllm_profile: Value,
    functional: Value,
    log_path: &Text<'static>,
    provenance: &str,
) -> Res<Map<String, Value>> {
    require_mock_provenance(provenance)?;
    let load_ok = !vllm_profile.is_null();
    Ok(mock_fields(
        Value::from(trial_number),
        candidate,
        Value::Bool(load_ok),
        (vllm_profile, functional),
        Value::String(json_text(log_path)?),
        Value::from(provenance),
        Value::Null,
    )
    .into_iter()
    .map(|(key, value)| (key.into(), value))
    .collect())
}

fn require_mock_provenance(provenance: &str) -> Res<()> {
    if provenance == PROVENANCE_MEASURED {
        return Err(Error::new(
            ErrorKind::Value,
            "mock result must never claim measured provenance",
        ));
    }
    Ok(())
}

fn mock_fields<V: Clone>(
    trial_number: V,
    candidate: V,
    load_ok: V,
    (vllm_profile, functional): (V, V),
    log_path: V,
    provenance: V,
    null: V,
) -> [(&'static str, V); 9] {
    [
        ("trial_number", trial_number),
        ("candidate", candidate),
        ("load_ok", load_ok),
        ("vllm_profile", vllm_profile),
        ("functional", functional),
        ("log_path", log_path),
        ("error_excerpt", null.clone()),
        ("provenance", provenance),
        ("health_wait", null),
    ]
}

pub(crate) fn mock_trial_record(
    candidate: ModelJson,
    trial_number: i64,
    mock: ModelJson,
    log_path: &Text<'static>,
    provenance: &str,
) -> Res<ModelJson> {
    match (candidate, mock) {
        (ModelJson::Native(candidate), ModelJson::Native(mock))
            if log_path.as_str().map(str::to_owned).is_some() =>
        {
            let (profile, functional) = split_mock_profile(mock);
            let fields = mock_result(
                candidate,
                trial_number,
                profile,
                functional,
                log_path,
                provenance,
            )?;
            Ok(ModelJson::Native(Value::Object(fields)))
        }
        (candidate, mock) => {
            require_mock_provenance(provenance)?;
            let wrapped = mock.value().object().filter(|fields| {
                fields.get("vllm_profile").is_some() || fields.get("functional").is_some()
            });
            let profile = match wrapped {
                Some(fields) => (
                    fields.field("vllm_profile").to_owned().into_record(),
                    fields.field("functional").to_owned().into_record(),
                ),
                None => (mock.into_record(), Record::Null),
            };
            let load_ok = !matches!(profile.0, Record::Null);
            let log_path =
                Record::String(agent_runtime_support::json::wire::Text::from_code_points(
                    log_path.code_points().collect::<Vec<_>>(),
                ));
            let fields = mock_fields(
                Record::Integer(trial_number.to_string()),
                candidate.into_record(),
                Record::Bool(load_ok),
                profile,
                log_path,
                Record::String(provenance.to_owned().into()),
                Record::Null,
            );
            Ok(ModelJson::Wire(Record::Object(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.to_owned().into(), value))
                    .collect(),
            )))
        }
    }
}

fn split_mock_profile(blob: Value) -> (Value, Value) {
    match blob {
        Value::Object(mut fields)
            if fields.contains_key("vllm_profile") || fields.contains_key("functional") =>
        {
            (
                fields.shift_remove("vllm_profile").unwrap_or(Value::Null),
                fields.shift_remove("functional").unwrap_or(Value::Null),
            )
        }
        profile => (profile, Value::Null),
    }
}

/// `_self_test()`: the report line on success, the failure lines otherwise.
pub fn self_test(log_lines: &mut String) -> Result<String, Vec<String>> {
    let mut failures: Vec<String> = Vec::new();
    fn check(failures: &mut Vec<String>, name: &str, ok: bool, detail: String) {
        if !ok {
            failures.push(format!("{}: {}", name, detail));
        }
    }
    // A port nothing listens on.
    let port = {
        let listener =
            std::net::TcpListener::bind("127.0.0.1:0").map(|l| l.local_addr().map(|a| a.port()));
        match listener {
            Ok(Ok(p)) => p as i64,
            _ => 1,
        }
    };
    let mut log_buf = String::new();
    let mut quiet = |line: &str| log_buf.push_str(line);
    let mut never = |_: &str| -> ContainerState { unreachable_state() };
    let r = poll_health(port, 0.15, None, &mut never, 0.01, &mut quiet);
    check(
        &mut failures,
        "C1.healthy",
        !r.healthy,
        format!("got={}", r.healthy),
    );
    check(
        &mut failures,
        "C1.outcome",
        r.outcome == "timeout",
        format!("got={}", r.outcome),
    );

    let mut dead = |_: &str| ContainerState {
        state: "dead",
        detail: "false 137 true".into(),
        exit_code: None,
        oom_killed: None,
    };
    let r = poll_health(port, 30.0, Some("probe"), &mut dead, 0.01, &mut quiet);
    check(
        &mut failures,
        "C2.outcome",
        r.outcome == "container_died",
        format!("got={}", r.outcome),
    );
    check(
        &mut failures,
        "C2.healthy",
        !r.healthy,
        format!("got={}", r.healthy),
    );
    check(
        &mut failures,
        "C2.container_state",
        r.container_state == Some("dead"),
        format!("got={:?}", r.container_state),
    );
    if r.waited_s >= 5.0 {
        failures.push(format!(
            "C2.early_exit: {:.2}s 소요 — 즉시 이탈이 아니다",
            r.waited_s
        ));
    }
    let mut absent = |_: &str| ContainerState {
        state: "absent",
        detail: "No such object".into(),
        exit_code: None,
        oom_killed: None,
    };
    let r = poll_health(port, 30.0, Some("probe"), &mut absent, 0.01, &mut quiet);
    check(
        &mut failures,
        "C3.outcome",
        r.outcome == "container_died",
        format!("got={}", r.outcome),
    );
    let mut unknown = |_: &str| ContainerState {
        state: "unknown",
        detail: "daemon busy".into(),
        exit_code: None,
        oom_killed: None,
    };
    let r = poll_health(port, 0.15, Some("probe"), &mut unknown, 0.01, &mut quiet);
    check(
        &mut failures,
        "C4.outcome",
        r.outcome == "timeout",
        format!("got={}", r.outcome),
    );
    if r.unknown_polls < 1 {
        failures.push("C4.unknown_polls: 조회 실패가 기록되지 않았다(침묵 금지 위반)".into());
    }
    let state = |rc, out: &str, err: &str| parse_inspect_state(rc, out, err);
    fn c6(failures: &mut Vec<String>, name: &str, got: &str, want: &str) {
        if got != want {
            failures.push(format!("{}: got={:?} want={:?}", name, got, want));
        }
    }
    c6(
        &mut failures,
        "C6.running",
        state(0, "true 0 false", "").state,
        "running",
    );
    c6(
        &mut failures,
        "C6.dead",
        state(0, "false 137 false", "").state,
        "dead",
    );
    if state(0, "false 137 true", "").oom_killed != Some(true) {
        failures.push("C6.oom: got!=True".into());
    }
    c6(
        &mut failures,
        "C6.absent",
        state(1, "", "Error: No such object: x").state,
        "absent",
    );
    c6(
        &mut failures,
        "C6.unknown_rc",
        state(1, "", "daemon down").state,
        "unknown",
    );
    c6(
        &mut failures,
        "C6.unknown_empty",
        state(0, "", "").state,
        "unknown",
    );

    let (total, weights, floor) = (124610i64, 52989i64, HOST_FLOOR_MIB);
    let avail = 119215i64;
    let b = host_floor_gmu_cap(
        Some(0.90),
        Some(total),
        Some(avail),
        floor,
        Some(weights),
        Some(FIXTURE_OVERHEAD_MIB),
    );
    if !b.applied {
        failures.push("B1.applied: got=false want=true".into());
    }
    let bg = b.gmu.unwrap_or(f64::NAN);
    if !(bg < 0.90) {
        failures.push(format!("B1.cap: 캡이 요청값을 낮추지 않았다({})", bg));
    }
    let landed = avail as f64 - bg * total as f64;
    if !(landed >= floor as f64) {
        failures.push(format!(
            "B1.floor: 캡 후 착지 {:.0}MiB < 바닥 {}MiB — 캡이 제 목적을 못 한다",
            landed, floor
        ));
    }
    if b.floor_mib != floor {
        failures.push("B2.floor_untouched".into());
    }
    let b3 = host_floor_gmu_cap(
        Some(0.50),
        Some(total),
        Some(avail),
        floor,
        Some(weights),
        Some(FIXTURE_OVERHEAD_MIB),
    );
    if b3.applied || b3.reason != "not_needed" || b3.gmu != Some(0.50) {
        failures.push(format!(
            "B3: applied={} reason={} gmu={:?}",
            b3.applied, b3.reason, b3.gmu
        ));
    }
    let b4 = host_floor_gmu_cap(
        Some(0.90),
        Some(total),
        Some(70000),
        floor,
        Some(weights),
        Some(FIXTURE_OVERHEAD_MIB),
    );
    if b4.applied || !b4.reason.starts_with("cap_infeasible") {
        failures.push(format!("B4: applied={} reason={}", b4.applied, b4.reason));
    }
    for (name, g) in [
        (
            "weights_unknown",
            host_floor_gmu_cap(Some(0.90), Some(total), Some(avail), floor, None, None),
        ),
        (
            "meminfo_unavailable",
            host_floor_gmu_cap(Some(0.90), None, None, floor, None, None),
        ),
        (
            "gmu_unset",
            host_floor_gmu_cap(None, Some(total), Some(avail), floor, None, None),
        ),
        (
            "cap_nonpositive",
            host_floor_gmu_cap(Some(0.90), Some(total), Some(floor), floor, Some(1), None),
        ),
    ] {
        if g.reason != name || g.applied {
            failures.push(format!(
                "B5.{}: reason={} applied={}",
                name, g.reason, g.applied
            ));
        }
        if g.gmu != g.requested {
            failures.push(format!("B5.{}: applied=False 인데 gmu 가 바뀌었다", name));
        }
    }
    for (name, g) in [("B3", &b3), ("B4", &b4)] {
        if !g.applied && g.gmu != g.requested {
            failures.push(format!("{}: applied=False 인데 gmu 가 바뀌었다", name));
        }
    }
    let plan_literal = (total - floor - weights - FIXTURE_OVERHEAD_MIB) as f64 / total as f64;
    if !(plan_literal * (total as f64) < weights as f64) {
        failures.push("B6: plan 리터럴 식이 weights 를 담는다".into());
    }
    if !(bg > plan_literal) {
        failures.push(format!(
            "B6: 교정된 캡({:.4})이 리터럴 식({:.4})보다 크지 않다",
            bg, plan_literal
        ));
    }
    drop(quiet);
    log_lines.push_str(&log_buf);
    if failures.is_empty() {
        Ok("[run_trial --self-test] OK — C1~C6(생존검사) · B1~B6(gmu 캡) 통과 (plan_26082223 결함 C·B)\n".to_string())
    } else {
        Err(failures)
    }
}

fn unreachable_state() -> ContainerState {
    ContainerState {
        state: "unknown",
        detail: "probe called without container name".into(),
        exit_code: None,
        oom_killed: None,
    }
}
