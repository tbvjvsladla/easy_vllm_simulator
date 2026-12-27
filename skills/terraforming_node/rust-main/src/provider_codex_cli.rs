//! Port of `providers/codex_cli.py` — the Codex CLI v2 adapter: JSONL, explicit permissions, native-ID resume and a
//! wall deadline. CLI grammar is isolated here. Same argv, result envelopes, classification and process handling
//! (own process group, deadline, TERM then KILL of the group, workspace flock) as the original.
//!
//! One intentional difference: the remote watchdog the SSH transport runs on the sub was a `python3 -c` program; it is
//! now the bash program [`REMOTE_WATCHDOG`] passed as `bash -c <program> a2a-watchdog <seconds> <digest> <worker argv>`
//! (same marker protocol: `adapter.framing_started`, base64 `adapter.child_line` frames, `adapter.deadline_reaped` /
//! `adapter.worker_exited`, exit 124 / the worker's status). The sub therefore needs bash, coreutils `base64` and
//! util-linux `setsid`/`flock`, never Python.

use crate::agent_control::process::{returncode, spawn, OsErr, OsErrorKind};
use crate::provider::{
    DenialReport, NormalizedObservation, NormalizedToolEvent, ProviderAdapter,
    ProviderCapabilities, ToolKind,
};
use crate::pyhelp::truthy;
use crate::pyhelp::{
    as_int, b64decode_strict, b64encode, dict, dumps_ascii, dumps_sorted_tight_unicode,
    dumps_unicode, get, get_text, int, py_eq, s, set, sha256_hex, shlex_quote, str_of, without,
};
use crate::transport::{
    build_ssh_argv, framed_watchdog_program, locked_argv as transport_locked_argv,
    locked_transport as transport_locked_transport, remote_watchdog_script, signal_process_group,
    SshTarget, WatchdogMode,
};
use crate::agent_control::{EXIT_EXECUTION_FAILED, EXIT_MALFORMED_OUTPUT, EXIT_TIMEOUT};
use agent_runtime_support::json;
use agent_runtime_support::serde_json::Value;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "c22_capture_result.rs"]
mod c22_capture_result;
mod c22_remote;

const C22_STDOUT_MAX_BYTES: usize = 4 * 1024 * 1024;

pub const PROVIDER_NAME: &str = "codex_cli";
pub const BACKEND_DEFAULT_MODEL: &[(&str, &str)] = &[("openai", "gpt-6.1-sol")];
pub const RUNNER_ALIASES: &[(&str, (&str, &str))] = &[
    ("codex-gpt-6.1-sol", ("openai", "gpt-6.1-sol")),
    ("codex-gpt-6.1-terra", ("openai", "gpt-6.1-terra")),
    ("codex-gpt-6.2-sol", ("openai", "gpt-6.2-sol")),
];

/// A model this adapter declares: a backend default or a runner alias target. The one table every Codex model
/// check reads (C22 B profiles, the canary) — there is no second list.
pub fn declared_model(model: &str) -> bool {
    BACKEND_DEFAULT_MODEL.iter().any(|(_, m)| *m == model)
        || RUNNER_ALIASES.iter().any(|(_, (_, m))| *m == model)
}

/// `SUPPORTS`.
pub fn supports() -> Value {
    let l = |x: &[&str]| Value::Array(x.iter().map(|v| s(v)).collect());
    dict(vec![
        ("schema_versions", Value::Array(vec![int(2)])),
        ("budget_units", l(&["wall_time"])),
        ("native_turn_limit", Value::Bool(false)),
        ("resume", s("explicit_native_id_with_binding")),
        ("structured_output", s("jsonl")),
        ("capabilities_mode", s("intent_only")),
        ("sandbox_modes", l(&["read-only", "workspace-write"])),
        (
            "permission_profiles",
            l(&[
                ":danger-full-access",
                crate::c22_permissions::MAIN,
                crate::c22_permissions::SUB,
            ]),
        ),
        (
            "permission_profile_verification",
            s("deployment_and_native_work_canary_required"),
        ),
        ("cancellation", s("local_process_group_and_remote_deadline")),
        ("workspace_exclusion", s("nonblocking_flock_in_output")),
    ])
}

pub const SSH_HARDENING: &[&str] = crate::transport::SSH_HARDENING;
pub const KILL_GRACE_SECONDS: f64 = crate::transport::KILL_GRACE_SECONDS;
pub const LOCK_CONFLICT_EXIT: i32 = crate::transport::LOCK_CONFLICT_EXIT;

fn text_of(v: Option<&Value>) -> String {
    v.map(str_of).unwrap_or_default()
}

/// `_locked_argv(inner, work_dir)`.
pub fn locked_argv(inner: &[String], work_dir: &str) -> Vec<String> {
    transport_locked_argv(inner, work_dir)
}

fn locked_transport(work_dir: &str, payload: &[String]) -> Vec<String> {
    transport_locked_transport(work_dir, payload)
}

/// `_inner_argv(request)`.
pub fn inner_argv(request: &Value) -> Vec<String> {
    inner_argv_with_output(request, None)
}

fn inner_argv_with_output(request: &Value, last_message: Option<&Path>) -> Vec<String> {
    let target = get(request, "target").cloned().unwrap_or(Value::Null);
    let mut argv: Vec<String> = vec![
        "codex".into(),
        "exec".into(),
        "--cd".into(),
        text_of(get(&target, "work_dir")),
    ];
    let resume = get(request, "resume_session_id")
        .filter(|r| truthy(r))
        .map(str_of);
    if resume.is_some() {
        argv.push("resume".into());
    }
    argv.extend([
        "--json".into(),
        "--model".into(),
        text_of(get(request, "model")),
        "-c".into(),
        "approval_policy=\"never\"".into(),
    ]);
    match get(request, "reasoning_effort") {
        None | Some(Value::Null) => {}
        Some(Value::String(e)) if e.eq("default") => {}
        Some(e) => {
            argv.push("-c".into());
            argv.push(format!("model_reasoning_effort={}", dumps_ascii(e)));
        }
    }
    if let Some(p) = crate::pyhelp::has(request, "permission_profile")
        .then(|| get(request, "permission_profile"))
        .flatten()
    {
        argv.push("-c".into());
        argv.push(format!("default_permissions={}", dumps_ascii(p)));
    } else if resume.is_some() {
        argv.push("-c".into());
        argv.push(format!(
            "sandbox_mode={}",
            dumps_ascii(get(request, "sandbox_mode").unwrap_or(&Value::Null))
        ));
    } else {
        argv.push("--sandbox".into());
        argv.push(text_of(get(request, "sandbox_mode")));
    }
    if let Some(path) = last_message {
        argv.extend([
            "-o".into(),
            path.to_str().expect("validated UTF-8 workspace").into(),
        ]);
    }
    argv.push("--".into());
    if let Some(r) = resume {
        argv.push(r);
    }
    argv.push(text_of(get(request, "task")));
    argv
}

/// `_request_digest(request)`: sha256 of the sorted, tight, non-ASCII-preserving JSON.
pub fn request_digest(request: &Value) -> String {
    canonical_request_digest(&dumps_sorted_tight_unicode(request))
}

pub(crate) fn canonical_request_digest(preimage: &str) -> String {
    sha256_hex(preimage.as_bytes())
}

// The SSH adapter shares its runtime clock and watchdog with `crate::transport` and the C22 evidence producer.
const REMOTE_CLOCK: &str = crate::transport::REMOTE_CLOCK;

fn remote_watchdog() -> String {
    framed_watchdog_program()
}

/// `build_argv(request)` with the native argv from `inner`.
pub fn build_argv_with(request: &Value, inner: &[String]) -> Vec<String> {
    let digest = std::cell::OnceCell::new();
    build_argv_with_digest(request, inner, || {
        digest.get_or_init(|| request_digest(request)).as_str()
    })
}

fn build_argv_with_digest<'a>(
    request: &Value,
    inner: &[String],
    digest: impl FnOnce() -> &'a str,
) -> Vec<String> {
    let target = get(request, "target").cloned().unwrap_or(Value::Null);
    let work_dir = text_of(get(&target, "work_dir"));
    if text_of(get(&target, "transport")) == "local" {
        return locked_argv(inner, &work_dir);
    }
    let timeout = text_of(get(request, "timeout_seconds"));
    let script = remote_watchdog_script(
        Some(&work_dir),
        inner,
        WatchdogMode::Framed {
            timeout: &timeout,
            digest: digest(),
            binary_check: Some(("codex", r#"{"type":"adapter.runner_missing"}"#)),
        },
    );
    ssh_argv(&target, &script)
}

fn ssh_argv(target: &Value, script: &str) -> Vec<String> {
    let host = text_of(get(target, "host"));
    let user = text_of(get(target, "ssh_user"));
    let ssh_target = SshTarget {
        host: &host,
        ssh_user: Some(&user),
        work_dir: None,
    };
    build_ssh_argv(&ssh_target, script)
}

/// `build_argv(request)`.
pub fn build_argv(request: &Value) -> Vec<String> {
    build_argv_with(request, &inner_argv(request))
}

struct R {
    status: Option<&'static str>,
    exit_code: Option<i64>,
    reasons: Vec<&'static str>,
    output: Option<String>,
    session: Option<String>,
    execution_started: Value,
    raw_exit_code: Value,
    usage: Value,
    evidence: Value,
    events: Vec<Value>,
    budget_outcome: Option<&'static str>,
    model_used: Vec<String>,
}

fn base() -> R {
    R {
        status: None,
        exit_code: None,
        reasons: vec![],
        output: None,
        session: None,
        execution_started: Value::Null,
        raw_exit_code: Value::Null,
        usage: Value::Null,
        evidence: Value::Null,
        events: vec![],
        budget_outcome: None,
        model_used: vec![],
    }
}

fn result(request: &Value, r: R) -> Value {
    dict(vec![
        ("schema_version", int(2)),
        ("provider", s(PROVIDER_NAME)),
        (
            "intent",
            get(request, "intent").cloned().unwrap_or(Value::Null),
        ),
        ("status", s(r.status.unwrap_or("execution_failed"))),
        (
            "exit_code",
            int(r.exit_code.unwrap_or(EXIT_EXECUTION_FAILED)),
        ),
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
            Value::Array(r.reasons.iter().map(|x| s(x)).collect()),
        ),
        ("output", r.output.map_or(Value::Null, |o| s(&o))),
        ("session_id", r.session.map_or(Value::Null, |x| s(&x))),
        ("num_turns", Value::Null),
        ("budget_outcome", r.budget_outcome.map_or(Value::Null, s)),
        ("duration_ms", Value::Null),
        ("duration_api_ms", Value::Null),
        ("raw_exit_code", r.raw_exit_code),
        ("execution_started", r.execution_started),
        ("usage", r.usage),
        ("failure_evidence", r.evidence),
        ("raw_events", Value::Array(r.events)),
    ])
}

fn is_type(v: &Value, t: &str) -> bool {
    matches!(get(v, "type"), Some(Value::String(x)) if x.eq(t))
}

fn type_text(v: &Value) -> String {
    get_text(v, "type").unwrap_or_default()
}

fn last_message_matches(text: &str, output: &str) -> bool {
    text == output || text.strip_suffix('\n') == Some(output)
}

fn c22_artifact_with_digest(
    request: &Value,
    session: &str,
    path: &str,
    text: &str,
    digest: &str,
) -> Value {
    dict(vec![
        (
            "dispatch_id",
            get(request, "dispatch_id").cloned().unwrap_or(Value::Null),
        ),
        ("request_digest", s(digest)),
        (
            "policy_sha256",
            get(request, "permission_policy_sha256")
                .cloned()
                .unwrap_or(Value::Null),
        ),
        ("session_id", s(session)),
        ("path", s(path)),
        ("size_bytes", int(text.len() as i64)),
        ("text", s(text)),
    ])
}

#[cfg(test)]
pub(super) fn valid_c22_artifact(result: &Value, request: &Value) -> bool {
    valid_c22_artifact_with_digest(result, request, || request_digest(request))
}

pub(super) fn valid_c22_artifact_with_digest(
    result: &Value,
    request: &Value,
    digest: impl FnOnce() -> String,
) -> bool {
    let artifact = get(result, "cli_last_message");
    let live_capture = get(result, "cli_live_capture");
    if get_text(request, "permission_profile").as_deref() != Some(crate::c22_permissions::SUB)
        || !is_field(result, "status", "completed")
    {
        return artifact.is_none() && live_capture.is_none();
    }
    let Some(artifact) = artifact else {
        return false;
    };
    let (Some(text), Some(path), Some(session), Some(output)) = (
        get_text(artifact, "text"),
        get_text(artifact, "path"),
        get_text(result, "session_id"),
        get_text(result, "output"),
    ) else {
        return false;
    };
    let digest = digest();
    !session.trim().is_empty()
        && !output.trim().is_empty()
        && get_text(result, "cli_native_stdout")
            .is_some_and(|text| !text.is_empty() && text.len() <= C22_STDOUT_MAX_BYTES)
        && get_text(request, "resume_session_id").is_none_or(|id| id == session)
        && text.len() <= crate::c22_permissions::MAX_LAST_MESSAGE_BYTES
        && valid_c22_output_path(request, &path)
        && last_message_matches(&text, &output)
        && py_eq(
            artifact,
            &c22_artifact_with_digest(request, &session, &path, &text, &digest),
        )
        && match (c22_capture_result::requested(request), live_capture) {
            (false, None) => true,
            (true, Some(capture)) => {
                matches!(get(result, "raw_events"), Some(Value::Array(events))
                if c22_capture_result::valid(capture, request, &digest, &session, &path, events))
                    && matches!(get(result, "execution_started"), Some(Value::Bool(true)))
                    && as_int(get(result, "raw_exit_code")) == Some(0)
            }
            _ => false,
        }
}

fn valid_c22_output_path(request: &Value, path: &str) -> bool {
    let Some(workspace) = get(request, "target").and_then(|target| get_text(target, "work_dir"))
    else {
        return false;
    };
    let Some(dispatch) = get_text(request, "dispatch_id") else {
        return false;
    };
    let Some(nonce) = dispatch.get(..12).filter(|_| {
        dispatch.len() == 32
            && dispatch
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }) else {
        return false;
    };
    path == format!("{workspace}/output/.c22-last-message-{nonce}/final.txt")
}

fn is_field(v: &Value, key: &str, want: &str) -> bool {
    matches!(get(v, key), Some(Value::String(x)) if x.eq(want))
}

/// `parse_output(request, stdout, stderr, returncode, timed_out=, cancelled=, cancellation_signal=)`.
pub fn parse_output(
    request: &Value,
    stdout: &str,
    stderr: &str,
    rc: i32,
    timed_out: bool,
    cancelled: bool,
    cancellation_signal: Option<i32>,
) -> Value {
    parse_output_with_digest(
        request,
        stdout,
        stderr,
        (rc, timed_out, cancelled, cancellation_signal),
        &request_digest(request),
    )
}

fn parse_output_with_digest(
    request: &Value,
    stdout: &str,
    stderr: &str,
    (rc, timed_out, cancelled, cancellation_signal): (i32, bool, bool, Option<i32>),
    digest: &str,
) -> Value {
    let mut events: Vec<Value> = vec![];
    let mut malformed = false;
    let mut framed = false;
    let mut terminal_count = 0;
    let mut terminal_seen = false;
    let mut zero_exit_verified = false;
    let mut child_count = 0;
    let framing = dict(vec![
        ("type", s("adapter.framing_started")),
        ("request_digest", s(digest)),
    ]);
    let c22 = get_text(request, "permission_profile")
        .as_deref()
        .is_some_and(crate::c22_permissions::selected);
    let c22_sub = is_field(request, "permission_profile", crate::c22_permissions::SUB);
    let live_requested = c22_capture_result::requested(request);
    let mut policy_verified = false;
    let mut policy_blocked = None;
    let mut artifact_seen = false;
    let mut artifact_text = None;
    let mut live_seen = false;
    let mut live_capture = None;
    let mut native_stdout = String::new();
    for line in crate::py::splitlines(stdout) {
        if crate::py::strip(&line).is_empty() {
            continue;
        }
        let obj = match if live_requested {
            json::from_str_unique(&line).ok()
        } else {
            crate::pyhelp::load_wire(&line).ok()
        } {
            Some(o) => o,
            None => {
                malformed = true;
                continue;
            }
        };
        if !matches!(obj, Value::Object(_)) || !matches!(get(&obj, "type"), Some(Value::String(_)))
        {
            malformed = true;
            continue;
        }
        if c22_sub && policy_blocked.is_some() {
            malformed = true;
            continue;
        }
        if c22_sub && is_type(&obj, c22_remote::BLOCKED) {
            let stage = get_text(&obj, "stage").unwrap_or_default();
            let want = dict(vec![
                ("type", s(c22_remote::BLOCKED)),
                ("request_digest", s(digest)),
                ("stage", s(&stage)),
            ]);
            if !policy_verified
                && !framed
                && events.is_empty()
                && rc == c22_remote::BLOCKED_EXIT
                && c22_remote::BLOCK_REASONS.contains(&stage.as_str())
                && py_eq(&obj, &want)
            {
                policy_blocked = Some(stage);
            } else {
                malformed = true;
            }
            continue;
        }
        if c22_sub && is_type(&obj, c22_remote::VERIFIED) {
            let want = dict(vec![
                ("type", s(c22_remote::VERIFIED)),
                ("request_digest", s(digest)),
            ]);
            if !policy_verified && !framed && events.is_empty() && py_eq(&obj, &want) {
                policy_verified = true;
            } else {
                malformed = true;
            }
            continue;
        }
        if c22 && is_type(&obj, c22_remote::ARTIFACT) {
            let limit = crate::c22_permissions::MAX_LAST_MESSAGE_BYTES;
            artifact_text = (|| {
                if !c22_sub
                    || !policy_verified
                    || !framed
                    || !terminal_seen
                    || artifact_seen
                    || rc != 0
                {
                    return None;
                }
                let Value::Object(fields) = &obj else {
                    return None;
                };
                let Value::String(data) = get(&obj, "data")? else {
                    return None;
                };
                let Value::String(path_data) = get(&obj, "path_b64")? else {
                    return None;
                };
                if fields.len() != 4
                    || !is_field(&obj, "request_digest", digest)
                    || data.len() > limit.div_ceil(3) * 4
                    || path_data.len() > 8192
                {
                    return None;
                }
                let raw = b64decode_strict(data)?;
                if raw.len() > limit {
                    return None;
                }
                let path = String::from_utf8(b64decode_strict(path_data)?).ok()?;
                if !valid_c22_output_path(request, &path) {
                    return None;
                }
                Some((path, String::from_utf8(raw).ok()?))
            })();
            artifact_seen = true;
            malformed |= artifact_text.is_none();
            continue;
        }
        if live_requested && is_type(&obj, c22_capture_result::FRAME) {
            live_capture = if c22_sub
                && policy_verified
                && framed
                && zero_exit_verified
                && artifact_text.is_some()
                && !live_seen
                && !malformed
            {
                c22_capture_result::decode(&obj, request, digest)
            } else {
                None
            };
            live_seen = true;
            continue;
        }
        if is_type(&obj, "adapter.framing_started") {
            if framed
                || !events.is_empty()
                || !py_eq(&obj, &framing)
                || (c22_sub && !policy_verified)
            {
                malformed = true;
            } else {
                framed = true;
            }
            continue;
        }
        if framed && is_type(&obj, "adapter.child_line") {
            if terminal_seen {
                malformed = true;
            }
            let decoded: Option<(Value, String)> = (|| {
                let Value::Object(d) = &obj else { return None };
                if d.len() != 2 || !d.contains_key("type") || !d.contains_key("data") {
                    return None;
                }
                let Value::String(data) = get(&obj, "data")? else {
                    return None;
                };
                let text = String::from_utf8(b64decode_strict(data)?).ok()?;
                let child = if live_requested {
                    crate::pyhelp::load_wire_event(&text)?
                } else {
                    crate::pyhelp::load_wire(&text).ok()?
                };
                if !matches!(child, Value::Object(_))
                    || !matches!(get(&child, "type"), Some(Value::String(_)))
                {
                    return None;
                }
                Some((child, text))
            })();
            match decoded {
                Some((child, text)) => {
                    let lock = dict(vec![("type", s("adapter.lock_acquired"))]);
                    if type_text(&child).starts_with("adapter.")
                        && !(child_count == 0 && py_eq(&child, &lock))
                    {
                        events.push(dict(vec![
                            ("type", s("adapter.quarantined_child")),
                            ("data", get(&obj, "data").cloned().unwrap_or(Value::Null)),
                        ]));
                        malformed = true;
                    } else {
                        if c22_sub && !py_eq(&child, &lock) {
                            if text.len() >= C22_STDOUT_MAX_BYTES - native_stdout.len() {
                                malformed = true;
                            } else {
                                native_stdout.push_str(&text);
                                native_stdout.push('\n');
                            }
                        }
                        events.push(child);
                    }
                    child_count += 1;
                }
                None => {
                    events.push(dict(vec![
                        ("type", s("adapter.quarantined_child")),
                        ("data", get(&obj, "data").cloned().unwrap_or(Value::Null)),
                    ]));
                    malformed = true;
                }
            }
            continue;
        }
        if framed {
            let kind = type_text(&obj);
            if kind != "adapter.deadline_reaped" && kind != "adapter.worker_exited" {
                malformed = true;
                continue;
            }
            terminal_count += 1;
            terminal_seen = true;
            if terminal_count != 1 {
                malformed = true;
            }
            if kind == "adapter.worker_exited" {
                let want = dict(vec![
                    ("type", s("adapter.worker_exited")),
                    ("request_digest", s(digest)),
                    ("exit_code", int(rc.into())),
                ]);
                if !py_eq(&obj, &want) {
                    malformed = true;
                } else if rc == 0 && as_int(get(&obj, "exit_code")) == Some(0) {
                    zero_exit_verified = true;
                }
            }
        } else if c22_sub {
            malformed = true;
            continue;
        }
        events.push(obj);
    }
    if framed && terminal_count != 1 {
        malformed = true;
    }
    if let Some(stage) = policy_blocked.filter(|_| !malformed && !timed_out && !cancelled) {
        return c22_blocked(request, &format!("remote verification failed at {stage}"));
    }
    let (mut session, mut usage, mut message): (Option<String>, Value, Option<String>) =
        (None, Value::Null, None);
    let (mut started, mut completed, mut failed, mut denial, mut runner_missing) =
        (false, false, false, false, false);
    let mut lock_acquired = false;
    let (mut protocol_bad, mut model_used) = (false, Vec::<String>::new());
    let mut failure_messages: Vec<Value> = vec![];
    for event in &events {
        let kind = type_text(event);
        if kind == "thread.started" {
            match get(event, "thread_id") {
                Some(Value::String(v))
                    if !crate::py::strip(v).is_empty()
                        && session.as_ref().is_none_or(|x| x == v) =>
                {
                    session = Some(v.to_string());
                }
                _ => protocol_bad = true,
            }
        }
        if kind == "turn.started" || kind.starts_with("item.") {
            started = true;
        }
        if kind == "turn.completed" {
            if completed || failed {
                protocol_bad = true;
            }
            completed = true;
            match get(event, "usage") {
                None | Some(Value::Null) => {}
                Some(v @ Value::Object(_)) => usage = v.clone(),
                Some(_) => protocol_bad = true,
            }
        }
        if kind == "turn.failed" || kind == "error" {
            failed = true;
            let m = if kind == "error" {
                get(event, "message").cloned().unwrap_or(Value::Null)
            } else {
                match get(event, "error") {
                    Some(e @ Value::Object(_)) => get(e, "message").cloned().unwrap_or(Value::Null),
                    _ => Value::Null,
                }
            };
            failure_messages.push(m);
        }
        if kind == "adapter.runner_missing" {
            runner_missing = true;
        }
        if kind == "adapter.lock_acquired" {
            lock_acquired = true;
        }
        if kind == "item.completed" {
            if let Some(item @ Value::Object(_)) = get(event, "item") {
                if is_type(item, "agent_message") {
                    message = get_text(item, "text");
                }
            }
        }
        let mut codes = vec![get(event, "code").cloned().unwrap_or(Value::Null)];
        if let Some(e @ Value::Object(_)) = get(event, "error") {
            codes.push(get(e, "code").cloned().unwrap_or(Value::Null));
        }
        let deny = [
            s("permission_denied"),
            s("approval_required"),
            s("sandbox_denied"),
        ];
        if codes.iter().any(|c| deny.iter().any(|d| py_eq(c, d))) {
            denial = true;
        }
        if kind == "thread.started" || kind == "turn.completed" {
            if let Some(Value::String(o)) = get(event, "model") {
                let o = o.to_string();
                if !crate::py::strip(&o).is_empty() && !model_used.contains(&o) {
                    model_used.push(o);
                }
            }
        }
    }
    let worker_busy = rc == LOCK_CONFLICT_EXIT && events.is_empty() && !malformed;
    let observed_started = if started {
        Value::Bool(true)
    } else if runner_missing || worker_busy {
        Value::Bool(false)
    } else {
        Value::Null
    };
    let common = |r: R| R {
        session: session.clone(),
        execution_started: observed_started.clone(),
        raw_exit_code: int(rc.into()),
        usage: usage.clone(),
        events: events.clone(),
        model_used: model_used.clone(),
        ..r
    };
    let mut evidence = dict(vec![
        ("signal", s("unclassified")),
        ("rotate", Value::Bool(false)),
        ("raw_stdout", s(stdout)),
        ("raw_stderr", s(stderr)),
        ("returncode", int(rc.into())),
        ("lock_acquired", Value::Bool(lock_acquired)),
        ("malformed_jsonl", Value::Bool(malformed)),
    ]);
    let child_signal: Option<i32> = if rc < 0 {
        Some(-rc)
    } else if [130, 137, 143].contains(&rc) {
        Some(rc - 128)
    } else {
        None
    };
    if cancelled || child_signal.is_some() {
        let source = if rc < 0 {
            s("negative_returncode")
        } else if child_signal.is_some_and(|x| x != 0) {
            s("shell_exit_status")
        } else {
            Value::Null
        };
        set(
            &mut evidence,
            "termination",
            dict(vec![
                (
                    "adapter_received_signal",
                    cancellation_signal.map_or(Value::Null, |x| int(x.into())),
                ),
                (
                    "child_signal",
                    child_signal.map_or(Value::Null, |x| int(x.into())),
                ),
                ("child_signal_source", source),
            ]),
        );
    }
    let mut failure_reasons = vec!["NONZERO_EXIT"];
    if denial {
        failure_reasons.push("PERMISSION_DENIED");
    }
    let mut denial_note = if denial {
        Some("[permission_denials] Codex denied the requested operation".to_string())
    } else {
        None
    };
    if let (Some(n), Some(m)) = (&mut denial_note, &message) {
        if !crate::py::strip(m).is_empty() {
            n.push_str("\n\n");
            n.push_str(m);
        }
    }
    let sig = |e: &mut Value, x: &str| set(e, "signal", s(x));
    if cancelled {
        let named = if child_signal.is_some_and(|x| x != 0)
            || cancellation_signal.is_some_and(|x| x != 0)
        {
            "process_signal"
        } else {
            "execution_interrupted"
        };
        sig(&mut evidence, named);
        return result(
            request,
            common(R {
                reasons: failure_reasons,
                output: denial_note,
                evidence,
                budget_outcome: Some("external_interruption"),
                ..base()
            }),
        );
    }
    if worker_busy {
        sig(&mut evidence, "worker_busy");
        return result(
            request,
            common(R {
                reasons: vec!["NONZERO_EXIT"],
                evidence,
                ..base()
            }),
        );
    }
    let transport = text_of(get(
        get(request, "target").unwrap_or(&Value::Null),
        "transport",
    ));
    if timed_out || rc == 124 {
        let reaped = dict(vec![
            ("type", s("adapter.deadline_reaped")),
            ("request_digest", s(digest)),
        ]);
        let markers: Vec<&Value> = events
            .iter()
            .filter(|e| is_type(e, "adapter.deadline_reaped"))
            .collect();
        let remote_controlled = framed
            && !timed_out
            && rc == 124
            && transport == "ssh"
            && markers.len() == 1
            && py_eq(events.last().unwrap(), markers[0])
            && py_eq(markers[0], &reaped);
        let common_controlled = lock_acquired
            && !malformed
            && !protocol_bad
            && !failed
            && !completed
            && !denial
            && session.as_ref().is_some_and(|x| !x.is_empty())
            && started;
        let local_controlled = timed_out && transport == "local";
        let named = if common_controlled && (remote_controlled || local_controlled) {
            if remote_controlled {
                "controlled_remote_deadline"
            } else {
                "controlled_local_deadline"
            }
        } else {
            "wall_timeout"
        };
        sig(&mut evidence, named);
        let mut reasons = vec!["TIMEOUT"];
        if denial {
            reasons.push("PERMISSION_DENIED");
        }
        return result(
            request,
            common(R {
                status: Some("timeout"),
                exit_code: Some(EXIT_TIMEOUT),
                reasons,
                output: denial_note,
                evidence,
                budget_outcome: Some("external_interruption"),
                ..base()
            }),
        );
    }
    if child_signal.is_some() {
        sig(&mut evidence, "process_signal");
        return result(
            request,
            common(R {
                reasons: failure_reasons,
                output: denial_note,
                evidence,
                budget_outcome: Some("external_interruption"),
                ..base()
            }),
        );
    }
    if runner_missing && !started && !malformed && events.len() == 1 && rc == 127 {
        sig(&mut evidence, "missing_binary");
        set(&mut evidence, "rotate", Value::Bool(true));
        set(&mut evidence, "detail", s("Codex runner is not installed"));
        let out = format!("[runner_unavailable] {}", dumps_unicode(&evidence));
        return result(
            request,
            common(R {
                reasons: vec!["RUNNER_UNAVAILABLE"],
                output: Some(out),
                evidence,
                ..base()
            }),
        );
    }
    if denial {
        sig(&mut evidence, "permission_denied");
        return result(
            request,
            common(R {
                reasons: vec!["PERMISSION_DENIED"],
                output: denial_note,
                evidence,
                ..base()
            }),
        );
    }
    if failed {
        let cap = "Selected model is at capacity. Please try a different model.";
        let capacity = !malformed
            && !protocol_bad
            && !completed
            && rc == 1
            && !failure_messages.is_empty()
            && failure_messages
                .iter()
                .all(|m| matches!(m, Value::String(t) if t.eq(cap)));
        sig(
            &mut evidence,
            if capacity {
                "provider_capacity"
            } else {
                "native_failure"
            },
        );
        return result(
            request,
            common(R {
                reasons: vec!["IS_ERROR"],
                evidence,
                ..base()
            }),
        );
    }
    if malformed || protocol_bad {
        sig(
            &mut evidence,
            if malformed {
                "malformed_jsonl"
            } else {
                "invalid_event_sequence"
            },
        );
        let mut failure = result(
            request,
            common(R {
                status: Some("malformed_output"),
                exit_code: Some(EXIT_MALFORMED_OUTPUT),
                reasons: vec![if malformed {
                    "MALFORMED_JSON"
                } else {
                    "PROVIDER_RESULT_INVALID"
                }],
                evidence,
                ..base()
            }),
        );
        if live_requested && !native_stdout.is_empty() {
            set(&mut failure, "cli_native_stdout", s(&native_stdout));
        }
        return failure;
    }
    if rc != 0 {
        sig(
            &mut evidence,
            if transport == "ssh" && rc == 255 {
                "ssh_transport"
            } else {
                "process_failure"
            },
        );
        return result(
            request,
            common(R {
                reasons: vec!["NONZERO_EXIT"],
                evidence,
                ..base()
            }),
        );
    }
    let empty_msg = message
        .as_ref()
        .is_none_or(|m| crate::py::strip(m).is_empty());
    if session.is_none() || !started || !completed || empty_msg {
        sig(&mut evidence, "incomplete_event_stream_or_empty_message");
        return result(
            request,
            common(R {
                status: Some("malformed_output"),
                exit_code: Some(EXIT_MALFORMED_OUTPUT),
                reasons: vec!["PROVIDER_RESULT_INVALID"],
                evidence,
                ..base()
            }),
        );
    }
    if let Some(r) = get(request, "resume_session_id").filter(|r| truthy(r)) {
        if session.as_deref() != Some(str_of(r).as_str()) {
            sig(&mut evidence, "resume_not_honored");
            return result(
                request,
                common(R {
                    status: Some("malformed_output"),
                    exit_code: Some(EXIT_MALFORMED_OUTPUT),
                    reasons: vec!["PROVIDER_RESULT_INVALID"],
                    evidence,
                    ..base()
                }),
            );
        }
    }
    let mut artifact = None;
    let mut verified_capture = None;
    if c22_sub {
        match (artifact_text, &session, &message) {
            (Some((path, text)), Some(session), Some(output))
                if lock_acquired && last_message_matches(&text, output) =>
            {
                artifact = Some(c22_artifact_with_digest(
                    request, session, &path, &text, digest,
                ));
                verified_capture = live_capture.filter(|capture| {
                    c22_capture_result::valid(capture, request, digest, session, &path, &events)
                });
            }
            _ => {
                sig(&mut evidence, "cli_last_message_unverified");
                return result(
                    request,
                    common(R {
                        status: Some("malformed_output"),
                        exit_code: Some(EXIT_MALFORMED_OUTPUT),
                        reasons: vec!["PROVIDER_RESULT_INVALID"],
                        evidence,
                        ..base()
                    }),
                );
            }
        }
    }
    if live_requested && verified_capture.is_none() {
        sig(&mut evidence, "cli_live_capture_unverified");
        let mut failure = result(
            request,
            common(R {
                status: Some("malformed_output"),
                exit_code: Some(EXIT_MALFORMED_OUTPUT),
                reasons: vec!["PROVIDER_RESULT_INVALID"],
                evidence,
                ..base()
            }),
        );
        if !native_stdout.is_empty() {
            set(&mut failure, "cli_native_stdout", s(&native_stdout));
        }
        return failure;
    }
    let mut completed = result(
        request,
        common(R {
            status: Some("completed"),
            exit_code: Some(0),
            output: message,
            budget_outcome: Some("within_budget"),
            ..base()
        }),
    );
    if let Some(artifact) = artifact {
        set(&mut completed, "cli_last_message", artifact);
        set(&mut completed, "cli_native_stdout", s(&native_stdout));
    }
    if let Some(capture) = verified_capture {
        set(&mut completed, "cli_live_capture", capture);
    }
    completed
}

use libc::{SIGINT, SIGKILL, SIGTERM};

static CANCEL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(signum: i32) {
    CANCEL.store(signum, Ordering::SeqCst);
}

fn signal_group(pid: u32, sig: i32) {
    signal_process_group(pid, sig);
}

/// A started worker: the child plus readers that keep its two outputs.
pub struct Worker {
    pub child: std::process::Child,
    out: Arc<Mutex<Vec<u8>>>,
    err: Arc<Mutex<Vec<u8>>>,
    readers: Vec<std::thread::JoinHandle<()>>,
}

fn pump<R: Read + Send + 'static>(
    mut r: R,
    sink: Arc<Mutex<Vec<u8>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut buf = [0u8; 65536];
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => sink.lock().unwrap().extend_from_slice(&buf[..n]),
            }
        }
    })
}

impl Worker {
    /// `subprocess.Popen(argv, cwd=cwd, stdin=DEVNULL, stdout=PIPE, stderr=PIPE, start_new_session=True)`.
    pub fn start(argv: &[String], cwd: Option<&str>) -> Result<Worker, OsErr> {
        let mut child = spawn(argv, cwd, true)?;
        let out = Arc::new(Mutex::new(vec![]));
        let err = Arc::new(Mutex::new(vec![]));
        let readers = vec![
            pump(child.stdout.take().unwrap(), out.clone()),
            pump(child.stderr.take().unwrap(), err.clone()),
        ];
        Ok(Worker {
            child,
            out,
            err,
            readers,
        })
    }

    fn finished(&mut self) -> Option<i32> {
        if self.readers.iter().all(|h| h.is_finished()) {
            if let Ok(Some(st)) = self.child.try_wait() {
                return Some(returncode(st));
            }
        }
        None
    }

    /// `communicate(timeout)`: `Ok(rc)` once both outputs are closed and the child exited; `Err(None)` on timeout,
    /// `Err(Some(sig))` when a cancellation signal arrived.
    fn communicate(
        &mut self,
        timeout: Option<f64>,
        watch_cancel: bool,
    ) -> Result<i32, Option<i32>> {
        let start = Instant::now();
        loop {
            if let Some(rc) = self.finished() {
                return Ok(rc);
            }
            if watch_cancel {
                let c = CANCEL.swap(0, Ordering::SeqCst);
                if c != 0 {
                    return Err(Some(c));
                }
            }
            if timeout.is_some_and(|t| start.elapsed().as_secs_f64() >= t) {
                return Err(None);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// `_stop_process(process)`: TERM the group, wait `grace`, KILL the group, KILL again in any case.
    pub fn stop(&mut self, grace: f64) -> i32 {
        let pid = self.child.id();
        signal_group(pid, SIGTERM);
        let rc = match self.communicate(Some(grace), false) {
            Ok(rc) => rc,
            Err(_) => {
                signal_group(pid, SIGKILL);
                self.communicate(None, false).unwrap_or(-SIGKILL)
            }
        };
        signal_group(pid, SIGKILL);
        rc
    }

    fn take(self) -> (Vec<u8>, Vec<u8>) {
        for h in self.readers {
            let _ = h.join();
        }
        let o = std::mem::take(&mut *self.out.lock().unwrap());
        let e = std::mem::take(&mut *self.err.lock().unwrap());
        (o, e)
    }
}

type InnerArgv<'a> = dyn Fn(&Value) -> Vec<String> + 'a;

/// Knobs the self-test replaces (`_inner_argv`, `KILL_GRACE_SECONDS` in the original).
pub struct Config<'a> {
    pub inner: Option<&'a InnerArgv<'a>>,
    pub grace: f64,
}

impl Default for Config<'_> {
    fn default() -> Self {
        Config {
            inner: None,
            grace: KILL_GRACE_SECONDS,
        }
    }
}

/// `invoke(request)`.
pub fn invoke(request: &Value) -> Value {
    invoke_with(request, &Config::default())
}

fn launch_failure(request: &Value, e: &OsErr, local: bool, cwd: Option<&str>) -> Value {
    let missing = e.kind() == OsErrorKind::NotFound
        && e.filename == "codex"
        && local
        && Some(e.filename.as_str()) != cwd;
    let evidence = dict(vec![
        (
            "signal",
            s(if missing {
                "missing_binary"
            } else {
                "launch_failure"
            }),
        ),
        ("rotate", Value::Bool(missing)),
        ("detail", s(&e.text())),
        ("filename", s(&e.filename)),
    ]);
    result(
        request,
        R {
            reasons: vec![if missing {
                "RUNNER_UNAVAILABLE"
            } else {
                "NONZERO_EXIT"
            }],
            output: missing.then(|| format!("[runner_unavailable] {}", dumps_ascii(&evidence))),
            execution_started: Value::Bool(false),
            evidence,
            ..base()
        },
    )
}

fn c22_blocked(request: &Value, detail: &str) -> Value {
    result(
        request,
        R {
            reasons: vec!["NONZERO_EXIT"],
            execution_started: Value::Bool(false),
            evidence: dict(vec![
                ("signal", s(crate::relay::core::C22_PROVISIONING_SIGNAL)),
                ("rotate", Value::Bool(false)),
                ("detail", s(detail)),
            ]),
            ..base()
        },
    )
}

/// The CLI owns one file in a private attempt directory outside the profile's write roots.
struct LastMessage(PathBuf);

impl LastMessage {
    fn new(output_dir: &Path) -> io::Result<Self> {
        if output_dir.canonicalize()? != output_dir {
            return Err(io::Error::other("c22 output directory must be canonical"));
        }
        let mut nonce = [0u8; 16];
        File::open("/dev/urandom")?.read_exact(&mut nonce)?;
        let nonce: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
        let dir = output_dir.join(format!(".c22-last-message-{nonce}"));
        DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Self(dir))
    }

    fn path(&self) -> PathBuf {
        self.0.join("final.txt")
    }

    fn read(&self) -> io::Result<String> {
        const MAX_BYTES: u64 = crate::c22_permissions::MAX_LAST_MESSAGE_BYTES as u64;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.path())?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(io::Error::other(
                "c22 last message is not a private regular file",
            ));
        }
        let mut text = String::new();
        file.take(MAX_BYTES + 1).read_to_string(&mut text)?;
        if text.len() as u64 > MAX_BYTES {
            return Err(io::Error::other(
                "c22 last message exceeds the evidence size limit",
            ));
        }
        Ok(text)
    }

    fn record(&self, digest: &str, result: &mut Value, profile: &str) {
        if get_text(result, "status").as_deref() != Some("completed") {
            return;
        }
        let mut record = || -> io::Result<()> {
            let text = self.read()?;
            let message = get_text(result, "output").unwrap_or_default();
            if !last_message_matches(&text, &message) {
                return Err(io::Error::other(
                    "c22 last message differs from the native JSONL final message",
                ));
            }
            let session = get(result, "session_id").cloned().unwrap_or(Value::Null);
            if let Value::Object(fields) = result {
                if let Some(Value::Array(events)) = fields.get_mut("raw_events") {
                    events.push(dict(vec![
                        ("type", s("adapter.cli_last_message")),
                        ("request_digest", s(digest)),
                        ("session_id", session),
                        ("permission_profile", s(profile)),
                        (
                            "path",
                            s(self.path().to_str().expect("validated UTF-8 workspace")),
                        ),
                        ("text", s(&text)),
                    ]));
                    return Ok(());
                }
            }
            Err(io::Error::other(
                "c22 result lacks the native evidence stream",
            ))
        };
        if let Err(error) = record() {
            set(result, "status", s("malformed_output"));
            set(result, "exit_code", int(5));
            set(
                result,
                "reason_codes",
                Value::Array(vec![s("PROVIDER_RESULT_INVALID")]),
            );
            set(result, "output", Value::Null);
            set(result, "budget_outcome", Value::Null);
            set(
                result,
                "failure_evidence",
                dict(vec![
                    ("signal", s("cli_last_message_unverified")),
                    ("rotate", Value::Bool(false)),
                    ("detail", s(&error.to_string())),
                ]),
            );
        }
    }
}

impl Drop for LastMessage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `invoke(request)` with replaceable knobs.
pub fn invoke_with(request: &Value, cfg: &Config) -> Value {
    let digest = std::cell::OnceCell::new();
    invoke_with_digest(request, cfg, || {
        digest.get_or_init(|| request_digest(request)).as_str()
    })
}

pub(crate) fn invoke_with_digest<'a>(
    request: &Value,
    cfg: &Config,
    digest: impl Fn() -> &'a str,
) -> Value {
    let target = get(request, "target").cloned().unwrap_or(Value::Null);
    let local = text_of(get(&target, "transport")) == "local";
    let cwd = if local {
        Some(text_of(get(&target, "work_dir")))
    } else {
        None
    };
    let profile =
        get_text(request, "permission_profile").filter(|p| crate::c22_permissions::selected(p));
    let sub_policy = match &profile {
        Some(p) => {
            match crate::c22_permissions::validate(request, &crate::agent_control::repo_root(), p) {
                Ok(policy) => policy,
                Err(detail) => return c22_blocked(request, &detail),
            }
        }
        None => None,
    };
    let secs =
        crate::pyhelp::as_int(get(request, "timeout_seconds")).unwrap_or(0) as f64;
    let timeout = secs + if local { 0.0 } else { 8.0 + cfg.grace };
    let mut last_message = None;
    if let Some(c) = &cwd {
        let out_dir = if c.ends_with('/') {
            format!("{c}output")
        } else {
            format!("{c}/output")
        };
        if let Err(e) = std::fs::create_dir(&out_dir) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return launch_failure(
                    request,
                    &OsErr::new(e.raw_os_error().unwrap_or(2), &out_dir),
                    local,
                    cwd.as_deref(),
                );
            }
        }
        if profile.is_some() {
            match LastMessage::new(Path::new(&out_dir)) {
                Ok(capture) => last_message = Some(capture),
                Err(error) => {
                    return c22_blocked(
                        request,
                        &format!("c22 B cannot reserve CLI output: {error}"),
                    )
                }
            }
        }
    }
    let output_path = last_message.as_ref().map(LastMessage::path);
    let inner = match (cfg.inner, &profile) {
        (Some(f), None) => f(request),
        _ => inner_argv_with_output(request, output_path.as_deref()),
    };
    let argv = match &sub_policy {
        Some(policy) => ssh_argv(
            &target,
            &c22_remote::command(request, policy, &inner, digest()),
        ),
        None => build_argv_with_digest(request, &inner, &digest),
    };
    if local {
        let exe = &inner[0];
        if crate::agent_control::process::resolve(exe, None).is_err() {
            let mut e = OsErr::new(libc::ENOENT, exe);
            e.strerror = "runner executable not found".into();
            return launch_failure(request, &e, local, cwd.as_deref());
        }
    }
    let mut worker = match Worker::start(&argv, cwd.as_deref()) {
        Ok(w) => w,
        Err(e) => return launch_failure(request, &e, local, cwd.as_deref()),
    };
    CANCEL.store(0, Ordering::SeqCst);
    let previous = unsafe {
        let handler = on_signal as *const () as libc::sighandler_t;
        [
            (SIGTERM, libc::signal(SIGTERM, handler)),
            (SIGINT, libc::signal(SIGINT, handler)),
        ]
    };
    let restore = || unsafe {
        for (n, p) in previous {
            libc::signal(n, p);
        }
    };
    let (mut timed_out, mut cancelled, mut cancellation_signal) = (false, false, None);
    let rc = match worker.communicate(Some(timeout), true) {
        Ok(rc) => rc,
        Err(None) => {
            timed_out = true;
            worker.stop(cfg.grace)
        }
        Err(Some(sig)) => {
            cancelled = true;
            cancellation_signal = Some(sig);
            restore();
            worker.stop(cfg.grace)
        }
    };
    restore();
    let (stdout, stderr) = worker.take();
    let (text, diagnostics, invalid) =
        match (std::str::from_utf8(&stdout), std::str::from_utf8(&stderr)) {
            (Ok(a), Ok(b)) => (a.to_string(), b.to_string(), false),
            _ => (
                String::from_utf8_lossy(&stdout).into_owned(),
                String::from_utf8_lossy(&stderr).into_owned(),
                true,
            ),
        };
    let mut res = parse_output_with_digest(
        request,
        &text,
        &diagnostics,
        (rc, timed_out, cancelled, cancellation_signal),
        digest(),
    );
    if invalid {
        if c22_capture_result::requested(request) {
            res = without(&without(&res, "cli_live_capture"), "cli_last_message");
        }
        let mut evidence = match get(&res, "failure_evidence") {
            Some(e @ Value::Object(_)) => e.clone(),
            _ => dict(vec![
                ("signal", s("invalid_utf8")),
                ("rotate", Value::Bool(false)),
            ]),
        };
        set(&mut evidence, "raw_stdout_base64", s(&b64encode(&stdout)));
        set(&mut evidence, "raw_stderr_base64", s(&b64encode(&stderr)));
        set(&mut res, "failure_evidence", evidence);
        if !timed_out && !cancelled {
            set(&mut res, "status", s("malformed_output"));
            set(&mut res, "exit_code", int(5));
            set(
                &mut res,
                "reason_codes",
                Value::Array(vec![s("MALFORMED_JSON")]),
            );
            set(&mut res, "output", Value::Null);
            set(&mut res, "budget_outcome", Value::Null);
        }
    }
    if let (Some(capture), Some(profile)) = (last_message, profile) {
        capture.record(digest(), &mut res, &profile);
    }
    res
}

fn unwrap_codex_shell_word(w: &str) -> String {
    let b = w.as_bytes();
    if w.len() >= 2 && b[0] == b'\'' && b[w.len() - 1] == b'\'' {
        return w[1..w.len() - 1].replace("'\\''", "'");
    }
    if w.len() >= 2 && b[0] == b'"' && b[w.len() - 1] == b'"' {
        let mut out = String::new();
        let mut it = w[1..w.len() - 1].chars().peekable();
        while let Some(ch) = it.next() {
            if ch == '\\' && matches!(it.peek(), Some('"' | '\\' | '$' | '`')) {
                out.push(it.next().expect("peeked escape target"));
            } else {
                out.push(ch);
            }
        }
        return out;
    }
    w.to_string()
}

/// Extracts normalized command execution records from a Codex CLI result envelope.
pub fn extract_observation(result: &Value) -> NormalizedObservation {
    let events = result
        .get("raw_events")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut tool_events = Vec::new();
    for event in events {
        if get_text(event, "type").as_deref() != Some("item.completed") {
            continue;
        }
        let item = &event["item"];
        if get_text(item, "type").as_deref() != Some("command_execution") {
            continue;
        }
        let raw_cmd = get_text(item, "command").unwrap_or_default();
        let target = match raw_cmd
            .strip_prefix("/bin/bash -lc ")
            .or_else(|| raw_cmd.strip_prefix("bash -lc "))
        {
            Some(inner) => unwrap_codex_shell_word(inner),
            None => raw_cmd,
        };
        let status = get_text(item, "status").unwrap_or_default();
        let denied = status == "declined";
        let output = get_text(item, "aggregated_output").unwrap_or_default();
        tool_events.push(NormalizedToolEvent {
            kind: ToolKind::Command,
            target,
            executed: !denied,
            denied,
            exit_code: None,
            output,
            denial_key: None,
            raw_label: String::new(),
        });
    }
    NormalizedObservation {
        tool_events,
        orphan_denials: Vec::new(),
        unmatched_result_denials: 0,
        requires_observed_denial_step: false,
    }
}

fn codex_reported_denial_count(result: &Value) -> Option<i64> {
    let mut turns = result
        .get("raw_events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|event| get_text(event, "type").as_deref() == Some("turn.completed"));
    let reported = turns.next()?.get("permission_denials")?;
    if turns.next().is_some() {
        return None;
    }
    match reported {
        Value::Array(list) if list.iter().all(Value::is_object) => i64::try_from(list.len()).ok(),
        n => n.as_i64().filter(|n| *n >= 0),
    }
}

/// Provider adapter unit type for Codex CLI (`codex_cli`).
#[derive(Debug, Clone, Copy, Default)]
pub struct CodexCliAdapter;

impl ProviderAdapter for CodexCliAdapter {
    fn name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            schema_version: 2,
            wall_time_only: true,
            native_turn_limit: false,
            supports_write_deny_plane: false,
            supports_c22_profiles: true,
            supports_capture_native_events: false,
            uses_effect_only_bundle_i: true,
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

    fn request_violations(&self, _request: &Value) -> Option<Vec<String>> {
        None
    }

    fn invoke(&self, request: &Value) -> Value {
        invoke(request)
    }

    fn classify_runner_failure(
        &self,
        _payload: Option<&Value>,
        returncode: i32,
        transport: &str,
        _stderr: &str,
    ) -> Option<Value> {
        if transport == "ssh" && returncode == 255 {
            return None;
        }
        if returncode == 127 {
            return Some(dict(vec![
                ("signal", s("missing_binary")),
                ("rotate", Value::Bool(true)),
                ("returncode", int(127)),
                ("detail", s("Codex runner is not installed")),
            ]));
        }
        None
    }

    fn extract_observation(&self, result: &Value) -> NormalizedObservation {
        extract_observation(result)
    }

    fn denial_report(&self, result: &Value) -> DenialReport {
        let denied = result["reason_codes"]
            .as_array()
            .is_some_and(|codes| codes.iter().any(|c| c == "PERMISSION_DENIED"));
        match codex_reported_denial_count(result).filter(|n| (*n > 0) == denied) {
            Some(n) => DenialReport {
                count: Some(n),
                source: "provider_reported",
            },
            None => DenialReport {
                count: None,
                source: "unreported",
            },
        }
    }
}

#[cfg(test)]
mod launch_failure_tests {
    use super::*;

    #[test]
    fn rotates_only_when_the_local_codex_binary_is_missing() {
        for (errno, filename, local, cwd, rotates) in [
            (libc::ENOENT, "codex", true, None, true),
            (libc::ENOENT, "codex", true, Some("codex"), false),
            (libc::ENOENT, "codex", false, None, false),
            (libc::ENOENT, "ssh", true, None, false),
            (libc::EACCES, "codex", true, None, false),
        ] {
            let error = OsErr::new(errno, filename);
            let outcome = launch_failure(&Value::Null, &error, local, cwd);
            let evidence = &outcome["failure_evidence"];
            let (signal, reason) = if rotates {
                ("missing_binary", "RUNNER_UNAVAILABLE")
            } else {
                ("launch_failure", "NONZERO_EXIT")
            };
            assert_eq!(evidence["signal"], signal);
            assert_eq!(evidence["rotate"], rotates);
            assert_eq!(evidence["detail"], error.text());
            assert_eq!(outcome["reason_codes"], Value::Array(vec![s(reason)]));
            assert_eq!(
                evidence
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                ["signal", "rotate", "detail", "filename"]
            );
        }
    }
}
