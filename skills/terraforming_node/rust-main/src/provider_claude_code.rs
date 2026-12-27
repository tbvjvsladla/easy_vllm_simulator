//! Port of `providers/claude_code.py` — the Claude Code provider adapter (v1). The ONLY place that emits Claude CLI
//! syntax (`claude -p`, `--model sonnet`, `--output-format json`); `agent_control --self-test` checks that boundary
//! against this file's source. The orchestrator calls `invoke` / `build_argv` / `reasoning_violations` /
//! `classify_runner_failure` and reads the tables (`SUPPORTS`, `RUNNER_ALIASES`, `BACKEND_TO_BINARY`,
//! `BACKEND_DEFAULT_MODEL`). The model is the caller's declaration; the model that ran is RECORDED (`model_used`).
//! Same argv, result envelopes (key order), stderr diagnostics and classification as the original.

use crate::agent_control::process::{subprocess_run, Completed, OsErrorKind, RunError, RunFn};
use crate::provider::{
    DenialReport, NormalizedObservation, NormalizedToolEvent, ProviderAdapter,
    ProviderCapabilities, ToolKind,
};
use crate::pyhelp::{
    as_int, dict, dumps_sorted_unicode, dumps_unicode, get, has, head_chars, int, is_plain_int,
    py_in, repr, repr_str, s, str_of, tail_chars,
};
use crate::pyhelp::{number_lt, truthy, type_name, WireReadError};
use crate::transport::{build_ssh_argv, remote_watchdog_script, SshTarget, WatchdogMode};
pub use crate::agent_control::{EXIT_EXECUTION_FAILED, EXIT_MALFORMED_OUTPUT, EXIT_TIMEOUT};
use agent_runtime_support::json::wire;
use agent_runtime_support::serde_json::Value;
use std::time::Instant;

pub const STATUS_COMPLETED: &str = "completed";
pub const STATUS_EXECUTION_FAILED: &str = "execution_failed";
pub const STATUS_MALFORMED_OUTPUT: &str = "malformed_output";
pub const STATUS_TIMEOUT: &str = "timeout";
pub const EXIT_SUCCESS: i64 = 0;
pub const PROVIDER_NAME: &str = "claude_code";
pub const REASON_RUNNER_UNAVAILABLE: &str = "RUNNER_UNAVAILABLE";

/// `SUPPORTS`.
pub fn supports() -> Value {
    dict(vec![
        ("schema_versions", Value::Array(vec![int(1)])),
        ("budget_units", Value::Array(vec![s("native_turns")])),
        ("native_turn_limit", Value::Bool(true)),
        ("resume", s("explicit_native_id")),
        ("structured_output", s("json")),
        ("capabilities_mode", s("automatic_approval_list")),
    ])
}

/// `BACKEND_TO_BINARY` (closed list; the request schema's `backend` enum must equal it).
pub const BACKEND_TO_BINARY: &[(&str, &str)] = &[
    ("anthropic", "claude"),
    ("kimi", "kimi-claude"),
    ("minimax", "minimax-claude"),
    ("meta", "meta-claude"),
    ("openai", "openai-claude"),
    ("claude-sub", "claude-sub"),
];

/// `BACKEND_DEFAULT_MODEL`: the model token is backend-dependent.
pub const BACKEND_DEFAULT_MODEL: &[(&str, &str)] = &[
    ("anthropic", "sonnet"),
    ("kimi", "k3[1m]"),
    ("minimax", "MiniMax-M3"),
    ("meta", "muse-spark-1.3"),
    ("openai", "gpt-5.6-sol"),
    ("claude-sub", "sonnet"),
];

/// `RUNNER_ALIASES`: alias -> (backend, model). Closed tripwire list.
pub const RUNNER_ALIASES: &[(&str, (&str, &str))] = &[
    ("opus", ("anthropic", "opus")),
    ("sonnet", ("anthropic", "sonnet")),
    ("sonnet-5.5", ("anthropic", "claude-sonnet-5-5")),
    ("haiku", ("anthropic", "haiku")),
    ("kimi-claude", ("kimi", "k3[1m]")),
    ("minimax-claude", ("minimax", "MiniMax-M3")),
    ("meta-claude", ("meta", "muse-spark-1.3")),
    ("openai-claude", ("openai", "gpt-5.6-sol")),
    ("claude-sub-sonnet", ("claude-sub", "sonnet")),
    ("claude-sub-deepseek", ("claude-sub", "deepseek-flash")),
    ("claude-sub-minimax", ("claude-sub", "minimax-m3.1-flash")),
    ("claude-sub-deepseek-pro", ("claude-sub", "deepseek-pro")),
    ("claude-sub-kimi", ("claude-sub", "kimi-k3.1-pro")),
    ("claude-sub-minimax-m3", ("claude-sub", "minimax-m3")),
];

pub const EFFORT_LEVELS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

pub fn backend_binary(backend: &str) -> Option<&'static str> {
    BACKEND_TO_BINARY
        .iter()
        .find(|(b, _)| *b == backend)
        .map(|(_, x)| *x)
}

pub fn backend_default_model(backend: &str) -> Option<&'static str> {
    BACKEND_DEFAULT_MODEL
        .iter()
        .find(|(b, _)| *b == backend)
        .map(|(_, x)| *x)
}

/// `reasoning_violations(request)`.
pub fn reasoning_violations(request: &Value) -> Vec<String> {
    match get(request, "reasoning_effort") {
        None | Some(Value::Null) => vec![],
        Some(e) => {
            let mut ok: Vec<Value> = EFFORT_LEVELS.iter().map(|x| s(x)).collect();
            ok.push(s("default"));
            if py_in(e, &ok) {
                vec![]
            } else {
                vec![
                    "$.reasoning_effort: Claude supports default, low, medium, high, xhigh, max"
                        .into(),
                ]
            }
        }
    }
}

pub const TERMINAL_REASON_API_ERROR: &str = "api_error";
const ROTATE_ON_STATUS: &[i64] = &[401, 402, 403, 408, 429, 500, 502, 503, 504, 529];
pub const RC_MISSING_BINARY: i32 = 127;
pub const RC_SSH_TRANSPORT: i32 = 255;

/// `classify_runner_failure(payload, returncode, transport)`: evidence dict for a runner-plane failure, else `None`.
pub fn classify_runner_failure(
    payload: Option<&Value>,
    returncode: i32,
    transport: &str,
) -> Option<Value> {
    if transport == "ssh" && returncode == RC_SSH_TRANSPORT {
        return None;
    }
    if returncode == RC_MISSING_BINARY {
        return Some(dict(vec![
            ("signal", s("missing_binary")),
            ("returncode", int(returncode.into())),
            ("provenance", s("measured")),
            ("rotate", Value::Bool(true)),
            (
                "detail",
                s("러너 바이너리를 실행할 수 없다(원격 PATH 부재)"),
            ),
        ]));
    }
    let payload = match payload {
        Some(p @ Value::Object(_)) => p,
        _ => return None,
    };
    if !matches!(get(payload, "terminal_reason"), Some(Value::String(t)) if t.eq(TERMINAL_REASON_API_ERROR))
    {
        return None;
    }
    let status = get(payload, "api_error_status")
        .cloned()
        .unwrap_or(Value::Null);
    let rc = int(returncode.into());
    if !has(payload, "api_error_status") || !(status.is_null() || is_plain_int(Some(&status))) {
        return Some(dict(vec![
            ("signal", s("unclassified_api_error")),
            ("api_error_status", status),
            ("rotate", Value::Bool(false)),
            ("provenance", s("measured")),
            ("returncode", rc),
            (
                "detail",
                s("API error status is missing or has an unsupported type"),
            ),
        ]));
    }
    let code = as_int(Some(&status));
    let rotating = match &status {
        Value::Null => true,
        _ => code.is_some_and(|c| ROTATE_ON_STATUS.contains(&c)),
    };
    if !rotating {
        return Some(dict(vec![
            ("signal", s("api_error")),
            ("api_error_status", status),
            ("rotate", Value::Bool(false)),
            ("provenance", s("doc")),
            ("returncode", rc),
            ("detail", s("요청 거절 또는 미등록 상태 — 회전 근거가 없다")),
        ]));
    }
    let measured = matches!(status, Value::Null) || code == Some(401);
    let detail = match &status {
        Value::Null => "백엔드에 도달하지 못했다(HTTP 응답 없음)".to_string(),
        other => format!("백엔드가 HTTP {} 로 거절했다", str_of(other)),
    };
    let message = match get(payload, "result") {
        Some(r @ Value::String(_)) => r.clone(),
        _ => Value::Null,
    };
    Some(dict(vec![
        ("signal", s("api_error")),
        ("api_error_status", status),
        ("rotate", Value::Bool(true)),
        ("provenance", s(if measured { "measured" } else { "doc" })),
        ("returncode", rc),
        ("detail", s(&detail)),
        ("message", message),
    ]))
}

/// `CAPABILITY_TO_TOOL`.
fn capability_tools(name: &str) -> &'static [&'static str] {
    match name {
        "read" => &["Read"],
        "execute" => &["Bash"],
        "edit" => &["Edit"],
        "write" => &["Write"],
        "search" => &["WebSearch", "WebFetch"],
        _ => &[],
    }
}

fn text_of(v: Option<&Value>) -> String {
    v.map(str_of).unwrap_or_default()
}

fn capture(request: &Value) -> bool {
    matches!(
        get(request, "capture_native_events"),
        Some(Value::Bool(true))
    )
}

/// `_inner_argv(request)`.
pub fn inner_argv(request: &Value) -> Vec<String> {
    let caps: Vec<String> = match get(request, "capabilities") {
        Some(Value::Array(l)) => l.iter().map(str_of).collect(),
        _ => vec![],
    };
    // `allowed_commands` narrows `execute` from the whole Bash tool to one `Bash(<pattern>)` rule per entry
    let commands: Option<Vec<String>> = match get(request, "allowed_commands") {
        Some(Value::Array(l)) => Some(l.iter().map(|p| format!("Bash({})", str_of(p))).collect()),
        _ => None,
    };
    let allowed: Vec<String> = caps
        .iter()
        .flat_map(|c| match (c.as_str(), &commands) {
            ("execute", Some(rules)) => rules.clone(),
            _ => capability_tools(c).iter().map(|t| t.to_string()).collect(),
        })
        .collect();
    let backend = match get(request, "backend") {
        Some(b) if truthy(b) => str_of(b),
        _ => "anthropic".into(),
    };
    let runner = backend_binary(&backend).unwrap_or("claude").to_string();
    let mut args = vec![
        "-p".to_string(),
        text_of(get(request, "task")),
        "--model".into(),
        text_of(get(request, "model")),
        "--output-format".into(),
        if capture(request) {
            "stream-json".into()
        } else {
            "json".into()
        },
        "--max-turns".into(),
        text_of(get(request, "max_turns")),
        "--allowedTools".into(),
        allowed.join(","),
    ];
    if capture(request) {
        args.push("--verbose".into());
    }
    match get(request, "reasoning_effort") {
        None | Some(Value::Null) => {}
        Some(Value::String(e)) if e.eq("default") => {}
        Some(e) => {
            args.push("--effort".into());
            args.push(str_of(e));
        }
    }
    if let Some(Value::String(r)) = get(request, "resume_session_id") {
        let r = crate::py::strip(r).to_owned();
        if !r.is_empty() {
            args.push("--resume".into());
            args.push(r);
        }
    }
    if backend == "anthropic" {
        let mut v = vec![runner];
        v.extend(args);
        return v;
    }
    let mut v = vec![
        "bash".to_string(),
        "-ic".into(),
        format!("{runner} \"$@\""),
        runner,
    ];
    v.extend(args);
    v
}

pub const SSH_HARDENING: &[&str] = crate::transport::SSH_HARDENING;
pub const REMOTE_ENV: &[&str] = &["CLAUDE_CODE_RETRY_WATCHDOG=1"];

/// `build_argv(request)`; `Err` = the original's `ValueError` for an unsupported transport.
pub fn build_argv(request: &Value) -> Result<Vec<String>, String> {
    let target = get(request, "target").cloned().unwrap_or(Value::Null);
    let inner = inner_argv(request);
    let transport = text_of(get(&target, "transport"));
    if transport == "local" {
        return Ok(inner);
    }
    if transport == "ssh" {
        let timeout_str = get(request, "timeout_seconds")
            .filter(|v| number_lt(&int(0), v))
            .map(|timeout| match timeout.as_f64().filter(|_| timeout.is_f64()) {
                Some(f) => (f.trunc() as i64).to_string(),
                None => str_of(timeout),
            });
        let work_dir = get(&target, "work_dir")
            .filter(|w| truthy(w))
            .map(str_of);
        let host = text_of(get(&target, "host"));
        let ssh_user = get(&target, "ssh_user")
            .filter(|u| truthy(u))
            .map(str_of);
        let ssh_target = SshTarget {
            host: &host,
            ssh_user: ssh_user.as_deref(),
            work_dir: work_dir.as_deref(),
        };
        let script = remote_watchdog_script(
            work_dir.as_deref(),
            &inner,
            WatchdogMode::ClaudeLegacy {
                env: REMOTE_ENV,
                timeout: timeout_str.as_deref(),
            },
        );
        return Ok(build_ssh_argv(&ssh_target, &script));
    }
    Err(format!("unsupported transport: {}", repr_str(&transport)))
}

/// `_diag`: one diagnosis line (+ provider tails) on standard error; never fails.
pub fn diag(
    request: &Value,
    code: &str,
    message: &str,
    stderr: Option<&str>,
    stdout: Option<&str>,
) {
    let target = get(request, "target").cloned().unwrap_or(Value::Null);
    let role = get(&target, "role")
        .map(str_of)
        .unwrap_or_else(|| "None".into());
    let transport = get(&target, "transport")
        .map(str_of)
        .unwrap_or_else(|| "None".into());
    eprintln!("[agent-control] {code}: {message} (target={role}/{transport})");
    for (label, blob) in [("stderr", stderr), ("stdout", stdout)] {
        let t = crate::py::strip(blob.unwrap_or(""));
        if !t.is_empty() {
            eprintln!(
                "[agent-control]   provider {label} tail: {}",
                tail_chars(t, 2000)
            );
        }
    }
}

fn nonneg_int(v: Option<&Value>) -> Value {
    match v {
        Some(n) if n.is_u64() => n.clone(),
        _ => Value::Null,
    }
}

/// `_durations(payload)`.
fn durations(payload: Option<&Value>) -> (Value, Value) {
    match payload {
        Some(p @ Value::Object(_)) => (
            nonneg_int(get(p, "duration_ms")),
            nonneg_int(get(p, "duration_api_ms")),
        ),
        _ => (Value::Null, Value::Null),
    }
}

pub struct Res {
    pub model_used: Vec<String>,
    pub output: Option<String>,
    pub session_id: Value,
    pub num_turns: Value,
    pub budget_outcome: Option<&'static str>,
    pub duration_ms: Value,
    pub duration_api_ms: Value,
}

/// `_result(request, status=..., exit_code=..., reason_codes=..., ...)`.
pub fn result(request: &Value, status: &str, exit_code: i64, reasons: &[&str], r: Res) -> Value {
    dict(vec![
        (
            "schema_version",
            get(request, "schema_version").cloned().unwrap_or(int(1)),
        ),
        ("provider", s(PROVIDER_NAME)),
        (
            "intent",
            get(request, "intent").cloned().unwrap_or(Value::Null),
        ),
        ("status", s(status)),
        ("exit_code", int(exit_code)),
        (
            "model_requested",
            get(request, "model").cloned().unwrap_or(Value::Null),
        ),
        (
            "model_used",
            Value::Array(r.model_used.iter().map(|m| s(m)).collect()),
        ),
        (
            "reason_codes",
            Value::Array(reasons.iter().map(|x| s(x)).collect()),
        ),
        ("output", r.output.map_or(Value::Null, |o| s(&o))),
        ("session_id", r.session_id),
        ("num_turns", r.num_turns),
        ("budget_outcome", r.budget_outcome.map_or(Value::Null, s)),
        ("duration_ms", r.duration_ms),
        ("duration_api_ms", r.duration_api_ms),
    ])
}

fn res0() -> Res {
    Res {
        model_used: vec![],
        output: None,
        session_id: Value::Null,
        num_turns: Value::Null,
        budget_outcome: None,
        duration_ms: Value::Null,
        duration_api_ms: Value::Null,
    }
}

fn sess_turns(p: &Value) -> (Value, Value) {
    let sess = match get(p, "session_id") {
        Some(v @ Value::String(_)) => v.clone(),
        _ => Value::Null,
    };
    // `isinstance(x, int)` includes bool here (the original does not exclude it).
    let turns = match get(p, "num_turns") {
        Some(v) if is_plain_int(Some(v)) || v.is_boolean() => v.clone(),
        _ => Value::Null,
    };
    (sess, turns)
}

fn runner_unavailable(
    request: &Value,
    evidence: &Value,
    payload: Option<&Value>,
    stderr: Option<&str>,
) -> Value {
    let p = match payload {
        Some(x @ Value::Object(_)) => x.clone(),
        _ => dict(vec![]),
    };
    let (sess, turns) = sess_turns(&p);
    let (d, da) = durations(Some(&p));
    let backend = match get(request, "backend") {
        Some(b) if truthy(b) => str_of(b),
        _ => "anthropic".into(),
    };
    let model = get(request, "model")
        .map(str_of)
        .unwrap_or_else(|| "None".into());
    let detail = get(evidence, "detail")
        .map(str_of)
        .unwrap_or_else(|| "None".into());
    let rotate = get(evidence, "rotate")
        .map(str_of)
        .unwrap_or_else(|| "None".into());
    diag(
        request,
        "RUNNER_UNAVAILABLE",
        &format!("러너(backend={backend} model={model})가 실행하지 못했다 — {detail}. 회전 가능={rotate}"),
        stderr,
        None,
    );
    let note = format!("[runner_unavailable] {}", dumps_sorted_unicode(evidence));
    result(
        request,
        STATUS_EXECUTION_FAILED,
        EXIT_EXECUTION_FAILED,
        &[REASON_RUNNER_UNAVAILABLE],
        Res {
            output: Some(note),
            session_id: sess,
            num_turns: turns,
            duration_ms: d,
            duration_api_ms: da,
            ..res0()
        },
    )
}

struct NativeStream {
    terminal: Option<Value>,
    events: Vec<Value>,
    malformed: bool,
}

fn native_stream(stdout: &str) -> NativeStream {
    let mut stream = NativeStream {
        terminal: None,
        events: Vec::new(),
        malformed: false,
    };
    let mut result_count = 0;
    for line in crate::py::splitlines(stdout) {
        if crate::py::strip(&line).is_empty() {
            continue;
        }
        let Ok(event @ Value::Object(_)) = crate::pyhelp::load_wire(&line) else {
            stream.malformed = true;
            continue;
        };
        match get(&event, "type").and_then(Value::as_str) {
            Some("result") => {
                result_count += 1;
                stream.terminal = Some(event.clone());
            }
            Some(_) => {}
            None => {
                stream.malformed = true;
                continue;
            }
        }
        stream.events.push(event);
    }
    if result_count != 1 {
        stream.terminal = None;
    }
    stream.malformed |= stream.terminal.is_none()
        || stream
            .events
            .last()
            .and_then(|event| get(event, "type"))
            .and_then(Value::as_str)
            != Some("result");
    stream
}

/// `subprocess.run(..., text=True)` decoding: strict UTF-8 with universal newlines.
fn text_mode(b: &[u8]) -> Option<String> {
    agent_runtime_support::encoding::decode_file_utf8(b)
        .ok()
        .map(std::borrow::Cow::into_owned)
}

/// `invoke(request)` with the real process.
pub fn invoke(request: &Value) -> Value {
    invoke_with(request, &subprocess_run)
}

/// `invoke(request)` with an injectable `subprocess.run`.
pub fn invoke_with(request: &Value, run: RunFn) -> Value {
    let mut request = request.clone();
    let mut selection = None;
    let with_events = |mut result: Value, events: &[Value], req: &Value| {
        if capture(req) {
            crate::pyhelp::set(
                &mut result,
                "raw_events",
                Value::Array(events.to_vec()),
            );
        }
        result
    };
    if matches!(get(&request, "reasoning_effort"), Some(Value::String(e)) if e.eq("default")) {
        let started = Instant::now();
        let mut probe = request.clone();
        crate::pyhelp::set(&mut probe, "task", s("/effort status"));
        crate::pyhelp::set(&mut probe, "capture_native_events", Value::Bool(true));
        let probe = crate::pyhelp::without(&probe, "reasoning_effort");
        let mut events = vec![];
        let policy = invoke_inner(&probe, Some(&mut events), run);
        let terminal = events
            .iter()
            .rev()
            .find(|e| matches!(get(e, "type"), Some(Value::String(t)) if t.eq("result")))
            .cloned()
            .unwrap_or_else(|| dict(vec![]));
        let status = match get(&policy, "output") {
            Some(o) if truthy(o) => str_of(o),
            _ => String::new(),
        };
        let m = effort_match(crate::py::strip(&status));
        let resume = get(&request, "resume_session_id").cloned();
        let completed =
            matches!(get(&policy, "status"), Some(Value::String(t)) if t.eq(STATUS_COMPLETED));
        let local_effort =
            matches!(get(&terminal, "local_command"), Some(Value::String(t)) if t.eq("effort"));
        let resume_bad = match &resume {
            Some(r) if truthy(r) => !crate::pyhelp::py_eq(
                get(&policy, "session_id").unwrap_or(&Value::Null),
                r,
            ),
            _ => false,
        };
        if !completed || !local_effort || m.is_none() || resume_bad {
            if !completed {
                return with_events(policy, &events, &request);
            }
            diag(
                &request,
                "PROVIDER_RESULT_INVALID",
                "Native effort policy could not be resolved from /effort status",
                None,
                None,
            );
            return with_events(
                result(
                    &request,
                    STATUS_MALFORMED_OUTPUT,
                    EXIT_MALFORMED_OUTPUT,
                    &["PROVIDER_RESULT_INVALID"],
                    res0(),
                ),
                &events,
                &request,
            );
        }
        let (mode, current) = m.unwrap();
        let displayed = match current {
            Some(c) => Value::from(c.as_str()),
            None if mode == "auto" => Value::Null,
            None => Value::from(mode.as_str()),
        };
        selection = Some(dict(vec![
            ("requested", s("default")),
            ("resolved", displayed),
            ("source", s("target-native:/effort status")),
            ("native_status", s(&status)),
            ("mode", s("native-default")),
            ("upstream_observed", Value::Null),
        ]));
        let timeout = get(&request, "timeout_seconds").and_then(crate::relay::pv::num);
        let remaining = timeout.unwrap_or(0.0) - started.elapsed().as_secs_f64();
        if remaining < 1.0 {
            return with_events(
                result(
                    &request,
                    STATUS_TIMEOUT,
                    EXIT_TIMEOUT,
                    &["TIMEOUT"],
                    Res {
                        budget_outcome: Some("external_interruption"),
                        ..res0()
                    },
                ),
                &events,
                &request,
            );
        }
        crate::pyhelp::set(
            &mut request,
            "timeout_seconds",
            int((remaining as i64).max(1)),
        );
    }
    let mut events = vec![];
    let cap = capture(&request);
    let mut res = invoke_inner(&request, if cap { Some(&mut events) } else { None }, run);
    if let Some(sel) = selection {
        crate::pyhelp::set(&mut res, "reasoning_selection", sel);
    }
    if cap {
        crate::pyhelp::set(&mut res, "raw_events", Value::Array(events));
        if captured_work_started(&request, &res) {
            crate::pyhelp::set(&mut res, "execution_started", Value::Bool(true));
        }
    }
    res
}

/// `re.fullmatch(r"Effort level: (auto|low|medium|high|xhigh|max)(?: \(currently (low|...|max)\))?", text)`.
fn effort_match(text: &str) -> Option<(String, Option<String>)> {
    let rest = text.strip_prefix("Effort level: ")?;
    let modes = ["auto", "low", "medium", "high", "xhigh", "max"];
    for m in modes {
        if let Some(after) = rest.strip_prefix(m) {
            if after.is_empty() {
                return Some((m.into(), None));
            }
            if let Some(inner) = after
                .strip_prefix(" (currently ")
                .and_then(|x| x.strip_suffix(')'))
            {
                if modes[1..].contains(&inner) {
                    return Some((m.into(), Some(inner.into())));
                }
            }
        }
    }
    None
}

fn is_type(v: &Value, t: &str) -> bool {
    matches!(get(v, "type"), Some(Value::String(x)) if x.eq(t))
}

fn subtype_is(v: &Value, t: &str) -> bool {
    matches!(get(v, "subtype"), Some(Value::String(x)) if x.eq(t))
}

fn opt_repr(v: Option<&Value>) -> String {
    v.map(repr).unwrap_or_else(|| "None".into())
}

/// `_invoke(request, observation)`: runs the provider binary; fail-closed (never raises).
fn invoke_inner(request: &Value, observation: Option<&mut Vec<Value>>, run: RunFn) -> Value {
    let argv = build_argv(request).unwrap_or_default();
    let target = get(request, "target").cloned().unwrap_or(Value::Null);
    let transport = text_of(get(&target, "transport"));
    let cwd = if transport == "local" {
        get(&target, "work_dir")
            .filter(|w| !matches!(w, Value::Null))
            .map(str_of)
    } else {
        None
    };
    let timeout = get(request, "timeout_seconds").and_then(crate::relay::pv::num);
    let completed: Completed = match run(&argv, cwd.as_deref(), timeout) {
        Ok(c) => c,
        Err(RunError::Timeout { stdout }) => {
            if let Some(obs) = observation {
                let text = text_mode(&stdout);
                *obs = match text {
                    Some(t) => native_stream(&t).events,
                    None => vec![],
                };
            }
            diag(
                request,
                "TIMEOUT",
                &format!(
                    "provider exceeded timeout_seconds={}",
                    opt_repr(get(request, "timeout_seconds"))
                ),
                None,
                None,
            );
            return result(
                request,
                STATUS_TIMEOUT,
                EXIT_TIMEOUT,
                &["TIMEOUT"],
                Res {
                    budget_outcome: Some("external_interruption"),
                    ..res0()
                },
            );
        }
        Err(RunError::Os(e)) => {
            let argv0 = argv.first().cloned().unwrap_or_default();
            if e.kind() == OsErrorKind::NotFound
                && e.filename == argv0
                && Some(&e.filename) != cwd.as_ref()
            {
                if transport == "ssh" {
                    diag(
                        request,
                        "NONZERO_EXIT",
                        "SSH executable is unavailable",
                        None,
                        None,
                    );
                    return result(
                        request,
                        STATUS_EXECUTION_FAILED,
                        EXIT_EXECUTION_FAILED,
                        &["NONZERO_EXIT"],
                        res0(),
                    );
                }
                let ev = dict(vec![
                    ("signal", s("missing_binary")),
                    ("rotate", Value::Bool(true)),
                    ("provenance", s("measured")),
                    ("binary", s(&argv0)),
                    (
                        "detail",
                        s(&format!(
                            "{} 를 실행할 수 없다(PATH 부재)",
                            repr_str(&argv0)
                        )),
                    ),
                ]);
                return runner_unavailable(request, &ev, None, None);
            }
            diag(
                request,
                "NONZERO_EXIT",
                &format!(
                    "provider could not be executed: {}: {} · argv[0]={}",
                    e.class(),
                    e.text(),
                    repr_str(&argv0)
                ),
                None,
                None,
            );
            return result(
                request,
                STATUS_EXECUTION_FAILED,
                EXIT_EXECUTION_FAILED,
                &["NONZERO_EXIT"],
                res0(),
            );
        }
    };
    let (mut stdout, stderr) = match (text_mode(&completed.stdout), text_mode(&completed.stderr)) {
        (Some(o), Some(e)) => (o, e),
        _ => {
            diag(
                request,
                "MALFORMED_JSON",
                "provider stdout was not valid UTF-8",
                None,
                None,
            );
            return result(
                request,
                STATUS_MALFORMED_OUTPUT,
                EXIT_MALFORMED_OUTPUT,
                &["MALFORMED_JSON"],
                res0(),
            );
        }
    };
    let rc = completed.returncode;
    if let Some(obs) = observation {
        let NativeStream {
            terminal,
            events,
            malformed,
        } = native_stream(&stdout);
        *obs = events;
        if malformed {
            diag(
                request,
                "MALFORMED_JSON",
                "native event stream is incomplete or malformed",
                None,
                None,
            );
            return result(
                request,
                STATUS_MALFORMED_OUTPUT,
                EXIT_MALFORMED_OUTPUT,
                &["MALFORMED_JSON"],
                res0(),
            );
        }
        stdout = dumps_unicode(&terminal.unwrap_or(Value::Null));
    }
    if rc != 0 {
        let payload = match crate::pyhelp::load_wire(&stdout) {
            Ok(c @ Value::Object(_)) if is_type(&c, "result") => Some(c),
            _ => None,
        };
        if let Some(ev) = classify_runner_failure(payload.as_ref(), rc, &transport) {
            return runner_unavailable(request, &ev, payload.as_ref(), Some(&stderr));
        }
        if let Some(p) = &payload {
            let (sess, turns) = sess_turns(p);
            let (d, da) = durations(Some(p));
            if subtype_is(p, "error_during_execution") {
                diag(
                    request,
                    "NONZERO_EXIT",
                    &format!(
                        "provider 가 실행 도중 중단됐다(subtype=error_during_execution · rc={rc})."
                    ),
                    Some(&stderr),
                    None,
                );
                return result(
                    request,
                    STATUS_EXECUTION_FAILED,
                    EXIT_EXECUTION_FAILED,
                    &["NONZERO_EXIT"],
                    Res {
                        session_id: sess,
                        num_turns: turns,
                        budget_outcome: Some("external_interruption"),
                        duration_ms: d,
                        duration_api_ms: da,
                        ..res0()
                    },
                );
            }
            if subtype_is(p, "error_max_turns") {
                diag(request, "TURN_BUDGET_EXHAUSTED",
                     &format!("provider 가 max_turns={} 를 소진했다(num_turns={}). checkpoint와 남은 과업을 확인하고 session_id로 이어라; \
                               관측과 남은 작업에 맞게 다음 호출 예산을 선언한다(scope ⊥ budget).",
                              text_or_none(get(request, "max_turns")), str_of(&turns)),
                     None, None);
                return result(
                    request,
                    STATUS_EXECUTION_FAILED,
                    EXIT_EXECUTION_FAILED,
                    &["NONZERO_EXIT"],
                    Res {
                        session_id: sess,
                        num_turns: turns,
                        budget_outcome: Some("exhausted"),
                        duration_ms: d,
                        duration_api_ms: da,
                        ..res0()
                    },
                );
            }
            diag(
                request,
                "NONZERO_EXIT",
                &format!(
                    "provider exited {rc} · subtype={} errors={}",
                    opt_repr(get(p, "subtype")),
                    text_or_none(get(p, "errors"))
                ),
                Some(&stderr),
                None,
            );
            return result(
                request,
                STATUS_EXECUTION_FAILED,
                EXIT_EXECUTION_FAILED,
                &["NONZERO_EXIT"],
                Res {
                    session_id: sess,
                    num_turns: turns,
                    budget_outcome: Some("aborted"),
                    duration_ms: d,
                    duration_api_ms: da,
                    ..res0()
                },
            );
        }
        let note = if transport == "ssh" && rc == 255 {
            " (ssh transport: 255 = 전송 실패, host key/키인증/네트워크를 먼저 본다)"
        } else {
            ""
        };
        diag(
            request,
            "NONZERO_EXIT",
            &format!("provider exited {rc}{note}"),
            Some(&stderr),
            Some(&stdout),
        );
        return result(
            request,
            STATUS_EXECUTION_FAILED,
            EXIT_EXECUTION_FAILED,
            &["NONZERO_EXIT"],
            Res {
                budget_outcome: if rc == 124 || rc == 143 {
                    Some("external_interruption")
                } else {
                    None
                },
                ..res0()
            },
        );
    }
    let payload = match crate::pyhelp::load_wire(&stdout) {
        Ok(p) => p,
        Err(e) => {
            let class = match e {
                WireReadError::Syntax(wire::Error::Syntax { .. }) => "JSONDecodeError",
                WireReadError::Syntax(wire::Error::TooDeep { .. }) => "RecursionError",
                _ => "ValueError",
            };
            let msg = match &e {
                WireReadError::Syntax(wire::Error::TooDeep { .. }) => e
                    .to_string()
                    .trim_start_matches("RecursionError: ")
                    .to_string(),
                _ => e.to_string(),
            };
            diag(
                request,
                "MALFORMED_JSON",
                &format!("provider stdout 을 JSON 으로 읽지 못했다: {class}: {msg}"),
                Some(&stderr),
                Some(&stdout),
            );
            return result(
                request,
                STATUS_MALFORMED_OUTPUT,
                EXIT_MALFORMED_OUTPUT,
                &["MALFORMED_JSON"],
                res0(),
            );
        }
    };
    if !matches!(payload, Value::Object(_)) {
        diag(
            request,
            "MALFORMED_JSON",
            &format!(
                "provider stdout 이 JSON 객체가 아니다(type={})",
                type_name(&payload)
            ),
            Some(&stderr),
            Some(&stdout),
        );
        return result(
            request,
            STATUS_MALFORMED_OUTPUT,
            EXIT_MALFORMED_OUTPUT,
            &["MALFORMED_JSON"],
            res0(),
        );
    }
    if !is_type(&payload, "result") {
        let mut keys: Vec<_> = payload.as_object().unwrap().keys().collect();
        keys.sort_unstable();
        let keys: Vec<_> = keys.into_iter().take(12).map(|key| repr_str(key)).collect();
        diag(
            request,
            "PROVIDER_RESULT_INVALID",
            &format!(
                "봉투가 result 가 아니다 — type={} subtype={} keys=[{}]",
                opt_repr(get(&payload, "type")),
                opt_repr(get(&payload, "subtype")),
                keys.join(", ")
            ),
            Some(&stderr),
            Some(&stdout),
        );
        return result(
            request,
            STATUS_MALFORMED_OUTPUT,
            EXIT_MALFORMED_OUTPUT,
            &["PROVIDER_RESULT_INVALID"],
            res0(),
        );
    }
    let (sess, turns) = sess_turns(&payload);
    let (dur, dur_api) = durations(Some(&payload));
    if has(&payload, "permission_denials") {
        let denials = get(&payload, "permission_denials")
            .cloned()
            .unwrap_or(Value::Null);
        let Value::Array(list) = denials else {
            return result(
                request,
                STATUS_MALFORMED_OUTPUT,
                EXIT_MALFORMED_OUTPUT,
                &["PROVIDER_RESULT_INVALID"],
                res0(),
            );
        };
        if !list.is_empty() {
            let mut det = vec![];
            for d in list.iter().take(10) {
                if matches!(d, Value::Object(_)) {
                    let name = match get(d, "tool_name") {
                        Some(n) if truthy(n) => str_of(n),
                        _ => "?".into(),
                    };
                    let input = match get(d, "tool_input") {
                        Some(i) if truthy(i) => i.clone(),
                        _ => dict(vec![]),
                    };
                    det.push(format!(
                        "{name} {}",
                        head_chars(&dumps_unicode(&input), 240)
                    ));
                } else {
                    det.push(head_chars(&str_of(d), 240));
                }
            }
            let mut note = format!(
                "[permission_denials] {}건 — 거부된 도구 호출:\n  - {}",
                list.len(),
                det.join("\n  - ")
            );
            if let Some(Value::String(said)) = get(&payload, "result") {
                if !said.is_empty() {
                    note.push_str("\n\n[서브가 남긴 말]\n");
                    note.push_str(&said.to_string());
                }
            }
            return result(
                request,
                STATUS_EXECUTION_FAILED,
                EXIT_EXECUTION_FAILED,
                &["PERMISSION_DENIED"],
                Res {
                    // the model that ran is recorded on this path too (it was dropped: model_used=[] on every denial)
                    model_used: match get(&payload, "modelUsage") {
                        Some(Value::Object(mu)) => mu.keys().cloned().collect(),
                        _ => vec![],
                    },
                    output: Some(note),
                    session_id: sess,
                    num_turns: turns,
                    duration_ms: dur,
                    duration_api_ms: dur_api,
                    ..res0()
                },
            );
        }
    }
    if matches!(get(&payload, "is_error"), Some(Value::Bool(true))) {
        if let Some(ev) = classify_runner_failure(Some(&payload), rc, &transport) {
            return runner_unavailable(request, &ev, Some(&payload), Some(&stderr));
        }
        let res_text = head_chars(&text_or_none(get(&payload, "result")), 300);
        diag(
            request,
            "IS_ERROR",
            &format!(
                "provider 가 is_error=true 로 끝냈다 — terminal_reason={} result={}",
                opt_repr(get(&payload, "terminal_reason")),
                repr_str(&res_text)
            ),
            Some(&stderr),
            None,
        );
        return result(
            request,
            STATUS_EXECUTION_FAILED,
            EXIT_EXECUTION_FAILED,
            &["IS_ERROR"],
            Res {
                session_id: sess,
                num_turns: turns,
                duration_ms: dur,
                duration_api_ms: dur_api,
                ..res0()
            },
        );
    }
    if subtype_is(&payload, "error_max_turns") {
        diag(request, "TURN_BUDGET_EXHAUSTED",
             &format!("provider 가 max_turns={} 를 소진했다(num_turns={}). \
                       checkpoint와 남은 과업을 확인하고 관측에 맞게 다음 호출 예산을 선언해 이어라(scope ⊥ budget).",
                      text_or_none(get(request, "max_turns")), str_of(&turns)),
             None, None);
        return result(
            request,
            STATUS_EXECUTION_FAILED,
            EXIT_EXECUTION_FAILED,
            &["NONZERO_EXIT"],
            Res {
                session_id: sess,
                num_turns: turns,
                budget_outcome: Some("exhausted"),
                duration_ms: dur,
                duration_api_ms: dur_api,
                ..res0()
            },
        );
    }
    let result_text = match get(&payload, "result") {
        Some(Value::String(t)) if !t.is_empty() => Some(t.to_string()),
        _ => None,
    };
    if !matches!(get(&payload, "is_error"), Some(Value::Bool(false)))
        || !subtype_is(&payload, "success")
        || result_text.is_none()
    {
        let rtype = get(&payload, "result").map(type_name).unwrap_or("NoneType");
        diag(request, "PROVIDER_RESULT_INVALID",
             &format!("result 봉투가 성공 형태가 아니다 — is_error={} subtype={} result_type={rtype} session={} turns={}",
                      opt_repr(get(&payload, "is_error")), opt_repr(get(&payload, "subtype")), str_of(&sess),
                      str_of(&turns)),
             Some(&stderr), Some(&stdout));
        return result(
            request,
            STATUS_MALFORMED_OUTPUT,
            EXIT_MALFORMED_OUTPUT,
            &["PROVIDER_RESULT_INVALID"],
            Res {
                session_id: sess,
                num_turns: turns,
                budget_outcome: Some("unknown"),
                duration_ms: dur,
                duration_api_ms: dur_api,
                ..res0()
            },
        );
    }
    let mut model_ids = vec![];
    match get(&payload, "modelUsage") {
        Some(Value::Object(mu)) if !mu.is_empty() => {
            // keys of a JSON object are always strings
            model_ids = mu.iter().map(|(k, _)| k.to_string()).collect();
        }
        _ => diag(request, "MODEL_METADATA_ABSENT",
                  "provider 가 modelUsage 를 주지 않았다 — 어느 모델이 돌았는지 기록할 수 없다(차단하지 않는다 · model_used=[]).",
                  None, None),
    }
    let budget = if is_plain_int(get(&payload, "num_turns"))
        || matches!(get(&payload, "num_turns"), Some(Value::Bool(_)))
    {
        "within_budget"
    } else {
        "unknown"
    };
    let observed = !capture(request)
        && sess.as_str().is_some_and(|s| !s.trim().is_empty())
        && turns.as_i64().is_some_and(|n| n > 0);
    let mut completed = result(
        request,
        STATUS_COMPLETED,
        EXIT_SUCCESS,
        &[],
        Res {
            model_used: model_ids,
            output: result_text,
            session_id: sess,
            num_turns: turns,
            budget_outcome: Some(budget),
            duration_ms: dur,
            duration_api_ms: dur_api,
        },
    );
    if observed {
        crate::pyhelp::set(&mut completed, "execution_started", Value::Bool(true));
    }
    completed
}

fn text_or_none(v: Option<&Value>) -> String {
    v.map(str_of).unwrap_or_else(|| "None".into())
}

/// Only a complete, session-bound work probe may assert start in captured mode.
pub(crate) fn captured_work_started(request: &Value, result: &Value) -> bool {
    let Some(plan) = crate::bootstrap_canary::permission_plan(request) else {
        return false;
    };
    let Some(events) = result["raw_events"].as_array() else {
        return false;
    };
    let Some(last) = events.last() else {
        return false;
    };
    let Some(init) = events.iter().find(|e| e["subtype"] == "init") else {
        return false;
    };
    let sid = &result["session_id"];
    capture(request)
        && request["provider"] == "claude_code"
        && plan["phase"] == "work"
        && result["provider"] == request["provider"]
        && result["status"] == "completed"
        && result["exit_code"] == 0
        && result["reason_codes"].as_array().is_some_and(Vec::is_empty)
        && sid.as_str().is_some_and(|s| !s.trim().is_empty())
        && result["num_turns"].as_i64().is_some_and(|n| n > 0)
        && events.iter().all(|e| &e["session_id"] == sid)
        && events.iter().filter(|e| e["subtype"] == "init").count() == 1
        && events.iter().take_while(|e| e["subtype"] != "init").all(|e| e["type"] == "system")
        && init["type"] == "system"
        && init["model"] == request["model"]
        && init["cwd"] == request["target"]["work_dir"]
        && last["type"] == "result"
        && events.iter().filter(|e| e["type"] == "result").count() == 1
        && last["subtype"] == "success"
        && last["is_error"] == false
        && last["num_turns"] == result["num_turns"]
        && last["result"] == result["output"]
        && last["usage"]["output_tokens"].as_u64().is_some_and(|n| n > 0)
        && last["permission_denials"].as_array().is_some_and(Vec::is_empty)
        && crate::bootstrap_canary::tool_receipts(result, &plan["argv"]).len() == 1
}

fn claude_content_text(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Array(items) => items
            .iter()
            .map(|b| b.get("text").and_then(Value::as_str).unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn claude_tool_target(name: &str, input: &Value) -> (ToolKind, String) {
    if matches!(name, "Write" | "Edit") {
        if let Some(path) = input["file_path"].as_str() {
            return (ToolKind::Write, path.to_owned());
        }
    }
    if name == "Bash" {
        if let Some(cmd) = input["command"].as_str() {
            return (ToolKind::Command, cmd.to_owned());
        }
    }
    if let Some(cmd) = input["command"].as_str() {
        return (ToolKind::Command, cmd.to_owned());
    }
    (ToolKind::Other, String::new())
}

/// Extracts normalized native tool calls and permission denials from a Claude Code result envelope.
pub fn extract_observation(result: &Value) -> NormalizedObservation {
    let events = result
        .get("raw_events")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    struct UseRec {
        id: String,
        kind: ToolKind,
        target: String,
        raw_label: String,
        output: String,
        executed: bool,
    }
    struct DenialRec {
        tool_use_id: String,
        kind: ToolKind,
        target: String,
        raw_label: String,
        matched: bool,
    }
    let mut uses: Vec<UseRec> = Vec::new();
    let mut denials: Vec<DenialRec> = Vec::new();
    for event in events {
        for d in event
            .get("permission_denials")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = d.get("tool_name").and_then(Value::as_str).unwrap_or("");
            let input = &d["tool_input"];
            let (kind, target) = claude_tool_target(name, input);
            denials.push(DenialRec {
                tool_use_id: d
                    .get("tool_use_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                kind,
                target,
                raw_label: format!("{name} {input}"),
                matched: false,
            });
        }
        for block in event["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
        {
            match block.get("type").and_then(Value::as_str).unwrap_or("") {
                "tool_use" => {
                    let name = block.get("name").and_then(Value::as_str).unwrap_or("");
                    let input = &block["input"];
                    let (kind, target) = match name {
                        "Write" | "Edit" => input["file_path"]
                            .as_str()
                            .map(|p| (ToolKind::Write, p.to_owned()))
                            .unwrap_or((ToolKind::Other, String::new())),
                        "Bash" => input["command"]
                            .as_str()
                            .map(|c| (ToolKind::Command, c.to_owned()))
                            .unwrap_or((ToolKind::Other, String::new())),
                        _ => (ToolKind::Other, String::new()),
                    };
                    if kind != ToolKind::Other {
                        uses.push(UseRec {
                            id: block
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                            kind,
                            target,
                            raw_label: format!("{name} {input}"),
                            output: String::new(),
                            executed: false,
                        });
                    }
                }
                "tool_result" => {
                    let tid = block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let text = claude_content_text(&block["content"]);
                    let ok = block["is_error"] != Value::Bool(true);
                    for u in uses.iter_mut().filter(|u| u.id == tid) {
                        u.output.push_str(&text);
                        if ok {
                            u.executed = true;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut tool_events = Vec::with_capacity(uses.len());
    for u in uses {
        let mut denied = false;
        for d in denials.iter_mut() {
            let id_match = if d.tool_use_id.is_empty() {
                d.kind == u.kind && d.target == u.target
            } else {
                d.tool_use_id == u.id
            };
            if id_match {
                d.matched = true;
                denied = true;
            }
        }
        tool_events.push(NormalizedToolEvent {
            kind: u.kind,
            target: u.target,
            executed: if denied { false } else { u.executed },
            denied,
            exit_code: None,
            output: u.output,
            denial_key: None,
            raw_label: u.raw_label,
        });
    }
    let orphan_denials = denials
        .into_iter()
        .filter(|d| !d.matched)
        .map(|d| NormalizedToolEvent {
            kind: d.kind,
            target: d.target,
            executed: false,
            denied: true,
            exit_code: None,
            output: String::new(),
            denial_key: None,
            raw_label: d.raw_label,
        })
        .collect();
    NormalizedObservation {
        tool_events,
        orphan_denials,
        unmatched_result_denials: 0,
        requires_observed_denial_step: false,
    }
}

/// Provider adapter unit type for Claude Code (`claude_code`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ClaudeCodeAdapter;

impl ProviderAdapter for ClaudeCodeAdapter {
    fn name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            schema_version: 1,
            wall_time_only: false,
            native_turn_limit: true,
            supports_write_deny_plane: true,
            supports_c22_profiles: false,
            supports_capture_native_events: true,
            uses_effect_only_bundle_i: false,
            strict_denial_requires_no_exec: false,
            supports_local_settings_file: false,
            prompt_byte_limit: None,
        }
    }

    fn supports(&self) -> Value {
        supports()
    }

    fn runner_aliases(&self) -> &'static [crate::agent_control::RunnerAlias] {
        RUNNER_ALIASES
    }

    fn backend_default_models(&self) -> &'static [(&'static str, &'static str)] {
        BACKEND_DEFAULT_MODEL
    }

    fn request_violations(&self, request: &Value) -> Option<Vec<String>> {
        Some(reasoning_violations(request))
    }

    fn invoke(&self, request: &Value) -> Value {
        invoke(request)
    }

    fn classify_runner_failure(
        &self,
        payload: Option<&Value>,
        returncode: i32,
        transport: &str,
        _stderr: &str,
    ) -> Option<Value> {
        classify_runner_failure(payload, returncode, transport)
    }

    fn extract_observation(&self, result: &Value) -> NormalizedObservation {
        extract_observation(result)
    }

    fn denial_report(&self, result: &Value) -> DenialReport {
        let denied = result["reason_codes"]
            .as_array()
            .is_some_and(|codes| codes.iter().any(|c| c == "PERMISSION_DENIED"));
        let listed = if denied {
            result["output"]
                .as_str()
                .filter(|out| out.starts_with("[permission_denials]"))
                .map(|out| {
                    out.split("\n\n[서브가 남긴 말]")
                        .next()
                        .unwrap_or("")
                        .lines()
                        .filter(|line| line.starts_with("  - "))
                        .count() as i64
                })
        } else {
            None
        };
        if let Some(n) = listed.filter(|n| *n > 0) {
            DenialReport {
                count: Some(n),
                source: "provider_reported",
            }
        } else if !denied {
            DenialReport {
                count: Some(0),
                source: "provider_reported",
            }
        } else {
            DenialReport {
                count: None,
                source: "unreported",
            }
        }
    }
}

#[test]
fn captured_work_requires_session_tool_and_terminal_evidence() {
    use agent_runtime_support::serde_json::json;
    use crate::bootstrap_canary::{PLAN_PREFIX, PROBE_REL};
    let nonce = "abc0123456789abc0123456789abc012";
    let argv = ["bash", PROBE_REL, "--workspace", "/work", "--topology", "single", "--role", "sub", "--nonce", nonce];
    let target = json!({"role":"sub","work_dir":"/work"});
    let plan = json!({"schema_version":1,"phase":"work","topology":"single",
        "target":target,"nonce":nonce,"argv":argv,"native_probes":null});
    let req = json!({"provider":"claude_code","model":"sonnet","target":target,
        "capture_native_events":true,"task":format!("{PLAN_PREFIX}{plan}")});
    let res = json!({"provider":"claude_code","status":"completed","num_turns":2,
        "session_id":"session","exit_code":0,"reason_codes":[],"output":"{}",
        "raw_events":[
            {"session_id":"session","type":"system","subtype":"init","model":"sonnet","cwd":"/work"},
            {"session_id":"session","type":"assistant","message":{"content":[{
                "type":"tool_use","name":"Bash","id":"probe","input":{"command":argv.join(" ")}}]}},
            {"session_id":"session","type":"user","message":{"content":[{
                "type":"tool_result","tool_use_id":"probe","content":"packet","is_error":false}]}},
            {"session_id":"session","type":"result","subtype":"success","num_turns":2,
             "usage":{"output_tokens":1},"permission_denials":[],"is_error":false,"result":"{}"}
        ]});
    assert!(captured_work_started(&req, &res));
    for (index, field) in [(0,"model"),(1,"session_id"),(2,"message"),(3,"permission_denials"),(3,"usage")] {
        let mut bad = res.clone();
        bad["raw_events"][index][field] = Value::Null;
        assert!(!captured_work_started(&req, &bad), "{field}");
    }
    let mut other = req.clone();
    other["task"] = s("discovery");
    assert!(!captured_work_started(&other, &res));
}
