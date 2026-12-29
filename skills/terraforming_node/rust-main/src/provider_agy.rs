//! Antigravity print-mode adapter. Only a stream with one verified conversation can be resumed.
use crate::agent_control::process::{OsErrorKind, RunError};
use crate::provider::common::{
    classify_http_status, extract_http_status_from_text, is_connection_error_text, validate_effort,
};
use crate::provider::{
    DenialReport, NormalizedObservation, NormalizedToolEvent, ProviderAdapter,
    ProviderCapabilities, ToolKind,
};
use crate::transport::{
    build_ssh_argv, remote_watchdog_script, run_in_session, SshTarget, WatchdogMode,
    KILL_GRACE_SECONDS,
};
use agent_runtime_support::serde_json::{self, json, Value};
use std::{collections::HashSet, path::Path};

pub const PROVIDER_NAME: &str = "agy";
const MAX_ARG_BYTES: usize = 100_000;
const MODEL: &str = "gemini-4-neon-medium";
pub const BACKEND_DEFAULT_MODEL: &[(&str, &str)] = &[("google", MODEL)];
pub const RUNNER_ALIASES: &[crate::agent_control::RunnerAlias] = &[("agy", ("google", MODEL))];
const AGY_SSH_CLIENT_BUFFER_SECONDS: f64 = 8.0;
const ALLOWED_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

pub fn supports() -> Value {
    json!({"schema_versions":[2],"budget_units":["wall_time"],"native_turn_limit":false,"resume":"explicit_native_id","structured_output":"stream-json","capabilities_mode":"workspace_settings"})
}

/// Provider adapter unit type for Antigravity CLI (`agy`).
#[derive(Debug, Clone, Copy, Default)]
pub struct AgyAdapter;

impl ProviderAdapter for AgyAdapter {
    fn name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            schema_version: 2,
            wall_time_only: true,
            native_turn_limit: false,
            supports_write_deny_plane: true,
            supports_c22_profiles: false,
            supports_capture_native_events: false,
            uses_effect_only_bundle_i: false,
            strict_denial_requires_no_exec: true,
            supports_local_settings_file: true,
            prompt_byte_limit: Some(MAX_ARG_BYTES),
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
        Some(violations(request))
    }

    fn invoke(&self, request: &Value) -> Value {
        invoke(request)
    }

    fn classify_runner_failure(
        &self,
        payload: Option<&Value>,
        returncode: i32,
        transport: &str,
        stderr: &str,
    ) -> Option<Value> {
        classify_runner_failure(payload, returncode, transport, stderr)
    }

    fn extract_observation(&self, result: &Value) -> NormalizedObservation {
        extract_observation(result)
    }

    fn denial_report(&self, result: &Value) -> DenialReport {
        let denied = result["reason_codes"]
            .as_array()
            .is_some_and(|codes| codes.iter().any(|c| c == "PERMISSION_DENIED"));
        if denied {
            DenialReport {
                count: result["failure_evidence"]["permission_denials"].as_i64(),
                source: "provider_reported",
            }
        } else {
            DenialReport {
                count: Some(0),
                source: "provider_reported",
            }
        }
    }
}

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn argv(req: &Value) -> Option<Vec<String>> {
    let task = req["task"].as_str()?;
    let timeout = req["timeout_seconds"].as_u64()?;
    if task.len() > MAX_ARG_BYTES || task.contains('\0') || !(1..=3600).contains(&timeout) {
        return None;
    }
    let target = &req["target"];
    let cwd = target["work_dir"].as_str()?;
    let settings = format!("{cwd}/.agents/agy-settings.local.json");
    let mut args = vec![
        "agy".into(),
        "-p".into(),
        task.into(),
        "--output-format".into(),
        "stream-json".into(),
        "--settings".into(),
        settings.clone(),
        "--print-timeout".into(),
        format!("{}s", timeout.saturating_sub(3).max(1)),
        "--model".into(),
        req["model"].as_str()?.into(),
    ];
    if let Some(id) = req["resume_session_id"].as_str() {
        if !uuid(id) {
            return None;
        }
        args.extend(["--conversation".into(), id.into()]);
    }
    if let Some(effort) = req["reasoning_effort"].as_str().filter(|e| *e != "default") {
        if !validate_effort(Some(effort), ALLOWED_EFFORTS) {
            return None;
        }
        args.extend(["--effort".into(), effort.into()]);
    }
    match target["transport"].as_str()? {
        "local" => Path::new(&settings).is_file().then_some(args),
        "ssh" => {
            let ssh_target = SshTarget {
                host: target["host"].as_str()?,
                ssh_user: Some(target["ssh_user"].as_str()?),
                work_dir: Some(cwd),
            };
            let script = remote_watchdog_script(
                Some(cwd),
                &args,
                WatchdogMode::Passthrough {
                    timeout,
                    required_file: Some(&settings),
                },
            );
            let ssh = build_ssh_argv(&ssh_target, &script);
            ssh.iter()
                .all(|arg| arg.len() <= MAX_ARG_BYTES)
                .then_some(ssh)
        }
        _ => None,
    }
}

/// How agy 1.6.5 opens the error of a refused tool call: by a permission rule, and by a `PreToolUse` hook. The hook answers
/// first, so a command both refuse carries the hook's message.
const DENIAL_MESSAGES: [&str; 2] = ["permission check failed", "tool call denied by pre-tool hook"];

pub fn denied(step: &Value) -> bool {
    step["step_type"] == "tool"
        && step["state"] == "ERROR"
        && step["tool_info"]["error"]["message"]
            .as_str()
            .is_some_and(|m| DENIAL_MESSAGES.iter().any(|d| m.starts_with(d)))
}

fn stream(stdout: &[u8]) -> Option<Vec<Value>> {
    let mut events = Vec::new();
    for line in std::str::from_utf8(stdout)
        .ok()?
        .lines()
        .filter(|s| !s.trim().is_empty())
    {
        let event: Value = serde_json::from_str(line).ok()?;
        let kind = event["event"].as_str()?;
        if matches!(kind, "init" | "step_update" | "result") && !event[kind].is_object() {
            return None;
        }
        events.push(event);
    }
    Some(events)
}

// Match each result entry at most once against distinct denied tool steps.
pub(crate) fn denial_counts(events: &[Value]) -> (usize, usize) {
    let mut indices = HashSet::new();
    let mut steps: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "step_update")
        .map(|e| &e["step_update"])
        .filter(|step| {
            denied(step)
                && step
                    .get("step_index")
                    .is_none_or(|i| indices.insert(i.to_string()))
        })
        .collect();
    let total = steps.len();
    let mut unmatched = 0;
    let mut actions: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "result")
        .filter_map(|e| e["result"]["denied_actions"].as_array())
        .flatten()
        .collect();
    // An index identifies one step. Within a tool, exact parameters narrow the name-only set.
    actions.sort_unstable_by_key(|action| {
        (
            action["step_index"].is_null(),
            action.get("parameters").is_none(),
        )
    });
    for action in actions {
        let name = action.get("action").unwrap_or(action);
        let index = action.get("step_index").filter(|i| !i.is_null());
        let found = steps.iter().position(|step| {
            let tool = &step["tool_info"];
            (index.is_some() || name.is_string())
                && index.is_none_or(|i| step["step_index"] == *i)
                && (!name.is_string()
                    || tool["name"] == *name
                    || (tool["name"] == "run_command" && *name == "command"))
                && action
                    .get("parameters")
                    .is_none_or(|params| tool["parameters"] == *params)
        });
        if let Some(i) = found {
            steps.swap_remove(i);
        } else {
            unmatched += 1;
        }
    }
    (total + unmatched, unmatched)
}

fn collect_payload_diagnostics(payload: Option<&Value>, out: &mut Vec<String>) -> bool {
    let Some(val) = payload else {
        return true;
    };
    match val {
        Value::Array(events) => {
            let mut has_result = false;
            for event in events {
                match event["event"].as_str() {
                    Some("result") => {
                        has_result = true;
                        let body = &event["result"];
                        for key in ["error", "message", "response"] {
                            if let Some(s) = body[key].as_str() {
                                out.push(s.to_owned());
                            } else if let Some(msg) = body[key]["message"].as_str() {
                                out.push(msg.to_owned());
                            }
                        }
                    }
                    Some("step_update") => {
                        let step = &event["step_update"];
                        if let Some(msg) = step["tool_info"]["error"]["message"].as_str() {
                            out.push(msg.to_owned());
                        }
                    }
                    _ => {}
                }
            }
            events.is_empty() || !has_result
        }
        Value::Object(obj) => {
            for key in ["error", "message", "response"] {
                if let Some(s) = obj.get(key).and_then(Value::as_str) {
                    out.push(s.to_owned());
                } else if let Some(msg) = obj
                    .get(key)
                    .and_then(|v| v.get("message"))
                    .and_then(Value::as_str)
                {
                    out.push(msg.to_owned());
                }
            }
            if let Some(arr) = obj.get("errors").and_then(Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        out.push(s.to_owned());
                    }
                }
            }
            obj.is_empty()
        }
        _ => false,
    }
}

fn parse_agy_error_lines(text: &str, returncode: i32) -> (Option<Value>, String) {
    let mut classified = None;
    let mut remaining = Vec::new();
    for line in text.lines() {
        let Some(idx) = line.find("AGY_ERROR:") else {
            remaining.push(line);
            continue;
        };
        let rest = line[idx + "AGY_ERROR:".len()..].trim();
        let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(rest) else {
            remaining.push(line);
            continue;
        };
        if classified.is_none() {
            let code_ok = obj
                .get("error_code")
                .and_then(Value::as_u64)
                .and_then(|n| u16::try_from(n).ok());
            let kind_ok = match obj.get("code_kind") {
                None | Some(Value::Null) => true,
                Some(Value::String(k)) => k == "http",
                _ => false,
            };
            if let (Some(code), true) = (code_ok, kind_ok) {
                if let Some(cls) = classify_http_status(code) {
                    classified = Some(json!({
                        "signal": cls.signal,
                        "api_error_status": cls.status,
                        "rotate": cls.rotate,
                        "returncode": returncode,
                        "provenance": "measured",
                        "detail": format!("AGY_ERROR HTTP {}", cls.status),
                    }));
                }
            }
        }
    }
    (classified, remaining.join("\n"))
}

fn has_resource_exhausted_429(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("resource_exhausted") {
        let after = lower[from + rel + "resource_exhausted".len()..].trim_start();
        if let Some(inside) = after.strip_prefix('(') {
            let inside = inside.trim_start();
            if let Some(after_code) = inside.strip_prefix("code") {
                let after_code = after_code.trim_start();
                if let Some(after_429) = after_code.strip_prefix("429") {
                    if after_429.trim_start().starts_with(')') {
                        return true;
                    }
                }
            }
        }
        from += rel + "resource_exhausted".len();
    }
    false
}

/// Classifies an AGY runner-plane failure, mirroring Campaign A `adapters/agy.ts`.
///
/// Returns `None` for SSH transport errors (`rc == 255`), task-level errors, or unrecognized output.
pub fn classify_runner_failure(
    payload: Option<&Value>,
    returncode: i32,
    transport: &str,
    stderr: &str,
) -> Option<Value> {
    if transport == "ssh" && returncode == 255 {
        return None;
    }
    if returncode == 127 {
        return Some(json!({
            "signal": "missing_binary",
            "rotate": true,
            "returncode": 127,
            "provenance": "measured",
            "detail": "agy runner binary is unavailable (rc=127)",
        }));
    }
    let mut parts = Vec::new();
    let zero_events = collect_payload_diagnostics(payload, &mut parts);
    if !stderr.is_empty() {
        parts.push(stderr.to_owned());
    }
    let combined = parts.join("\n");
    let (agy_err, remaining) = parse_agy_error_lines(&combined, returncode);
    if agy_err.is_some() {
        return agy_err;
    }
    if has_resource_exhausted_429(&combined) {
        return Some(json!({
            "signal": "api_error",
            "api_error_status": 429,
            "rotate": true,
            "returncode": returncode,
            "provenance": "measured",
            "detail": "AGY backend returned RESOURCE_EXHAUSTED (code 429)",
        }));
    }
    if zero_events
        && returncode != 0
        && stderr.to_ascii_lowercase().contains("authentication required")
    {
        return Some(json!({
            "signal": "agy_auth_required",
            "rotate": true,
            "returncode": returncode,
            "provenance": "measured",
            "detail": "AGY authentication required (zero events)",
        }));
    }
    if let Some(status) = extract_http_status_from_text(&remaining) {
        if let Some(cls) = classify_http_status(status) {
            return Some(json!({
                "signal": cls.signal,
                "api_error_status": cls.status,
                "rotate": cls.rotate,
                "returncode": returncode,
                "provenance": "doc",
                "detail": format!("AGY backend returned HTTP {}", cls.status),
            }));
        }
    }
    if is_connection_error_text(&combined) {
        return Some(json!({
            "signal": "api_error",
            "api_error_status": Value::Null,
            "rotate": true,
            "returncode": returncode,
            "provenance": "measured",
            "detail": "AGY backend unreachable (connection error)",
        }));
    }
    None
}

fn evaluate(req: &Value, rc: Option<i32>, events: &[Value], stderr: &str) -> Value {
    let mut id = None;
    let mut model = None;
    let mut terminal = None;
    let mut valid = true;
    for e in events {
        let body = match e["event"].as_str() {
            Some("init") => {
                valid &= model.is_none() && e["init"]["model"].is_string();
                model = e["init"]["model"].as_str();
                e
            }
            Some("step_update") => &e["step_update"],
            Some("result") => {
                valid &= terminal.replace(&e["result"]).is_none();
                &e["result"]
            }
            _ => continue,
        };
        let next = body["conversation_id"].as_str();
        valid &= next.is_some_and(uuid) && (id.is_none() || next == id);
        id = next;
    }
    valid &= terminal.is_some()
        && model.is_some()
        && model == req["model"].as_str()
        && (req["resume_session_id"].is_null() || req["resume_session_id"].as_str() == id);
    let result = terminal.unwrap_or(&Value::Null);
    let notices = stderr.lines().filter(|l| l.contains("auto-denied")).count();
    let (mut count, _) = denial_counts(events);
    if count == 0 {
        count = notices
    }
    let output = result["response"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            result
                .get("structured_output")
                .filter(|v| !v.is_null())
                .map(Value::to_string)
        });
    let is_print_timeout =
        valid && result["status"] == "ERROR" && result["finished_reason"] == "print_timeout";
    let is_remote_deadline = count == 0 && !is_print_timeout && rc == Some(124) && !valid;
    let transport = req["target"]["transport"].as_str().unwrap_or("");
    let runner_failure = if count == 0
        && !is_print_timeout
        && !is_remote_deadline
        && (!valid || rc != Some(0) || result["status"] != "SUCCESS")
    {
        rc.and_then(|code| {
            let payload = Value::Array(events.to_vec());
            classify_runner_failure(Some(&payload), code, transport, stderr)
        })
    } else {
        None
    };
    let rotating_runner = runner_failure
        .as_ref()
        .is_some_and(|ev| ev["rotate"] == Value::Bool(true));

    let (status, code, reasons, budget): (&str, i32, Vec<&str>, Value) = if count > 0 {
        (
            "execution_failed",
            4,
            vec!["PERMISSION_DENIED"],
            Value::from("aborted"),
        )
    } else if rotating_runner {
        (
            "execution_failed",
            4,
            vec!["RUNNER_UNAVAILABLE"],
            Value::Null,
        )
    } else if is_remote_deadline {
        (
            "timeout",
            124,
            vec!["TIMEOUT"],
            Value::from("external_interruption"),
        )
    } else if !valid {
        (
            "malformed_output",
            5,
            vec!["MALFORMED_JSON"],
            Value::from("unknown"),
        )
    } else if is_print_timeout {
        ("timeout", 124, vec!["TIMEOUT"], Value::from("exhausted"))
    } else if rc != Some(0) || result["status"] != "SUCCESS" {
        (
            "execution_failed",
            4,
            vec![if rc == Some(0) {
                "IS_ERROR"
            } else {
                "NONZERO_EXIT"
            }],
            Value::from("aborted"),
        )
    } else if output.is_none() {
        (
            "malformed_output",
            5,
            vec!["MALFORMED_JSON"],
            Value::from("unknown"),
        )
    } else {
        ("completed", 0, vec![], Value::from("within_budget"))
    };
    let accepted_output = valid && rc == Some(0) && result["status"] == "SUCCESS";
    let evidence = if code == 0 {
        Value::Null
    } else if let Some(mut ev) = runner_failure {
        if let Value::Object(ref mut map) = ev {
            map.insert("permission_denials".into(), Value::from(count));
            map.insert("soft_deny_notices".into(), Value::from(notices));
        }
        ev
    } else {
        json!({
            "signal": if count > 0 {
                "permission_denied"
            } else if is_print_timeout {
                "print_timeout"
            } else if code == 124 {
                "wall_timeout"
            } else {
                "agy_failure"
            },
            "permission_denials": count,
            "soft_deny_notices": notices,
            "rotate": false
        })
    };
    let final_output = if accepted_output {
        output
    } else if rotating_runner {
        Some(format!("[runner_unavailable] {evidence}"))
    } else {
        None
    };
    let execution_started = if events.is_empty() {
        if rotating_runner && rc == Some(127) {
            Some(false)
        } else {
            None
        }
    } else {
        Some(true)
    };
    json!({
        "schema_version": 2, "provider": "agy", "intent": req["intent"],
        "status": status, "exit_code": code, "reason_codes": reasons,
        "model_requested": req["model"], "model_used": model.into_iter().collect::<Vec<_>>(),
        "output": final_output,
        "session_id": if valid {id} else {None},
        "num_turns": null, "budget_outcome": budget,
        "duration_ms": null, "duration_api_ms": null, "raw_exit_code": rc,
        "execution_started": execution_started,
        "usage": result["usage"], "failure_evidence": evidence, "raw_events": events
    })
}

pub fn invoke(req: &Value) -> Value {
    let Some(args) = argv(req) else {
        return crate::agent_control::invalid_request_result(Some(req));
    };
    let local = req["target"]["transport"] == "local";
    let cwd = if local {
        req["target"]["work_dir"].as_str()
    } else {
        None
    };
    let timeout = req["timeout_seconds"].as_f64().map(|secs| {
        if local {
            secs
        } else {
            secs + AGY_SSH_CLIENT_BUFFER_SECONDS + KILL_GRACE_SECONDS
        }
    });
    match run_in_session(&args, cwd, timeout, KILL_GRACE_SECONDS) {
        Ok(done) => evaluate(
            req,
            Some(done.returncode),
            &stream(&done.stdout).unwrap_or_default(),
            &String::from_utf8_lossy(&done.stderr),
        ),
        Err(RunError::Timeout { stdout }) => {
            let mut out = evaluate(req, None, &stream(&stdout).unwrap_or_default(), "");
            out["status"] = json!("timeout");
            out["exit_code"] = json!(124);
            out["reason_codes"] = json!(["TIMEOUT"]);
            out["budget_outcome"] = json!("external_interruption");
            out
        }
        Err(RunError::Os(e))
            if local
                && e.kind() == OsErrorKind::NotFound
                && e.filename == "agy"
                && Some(e.filename.as_str()) != cwd =>
        {
            evaluate(req, Some(127), &[], &e.text())
        }
        Err(_) => evaluate(req, None, &[], ""),
    }
}

pub fn violations(req: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    if req["task"]
        .as_str()
        .is_some_and(|t| t.contains('\0') || t.len() > MAX_ARG_BYTES)
    {
        errors.push("invalid agy task (NUL or >100000 bytes)".into())
    }
    if req["resume_session_id"]
        .as_str()
        .is_some_and(|id| !uuid(id))
    {
        errors.push("invalid agy conversation UUID".into())
    }
    match req.get("reasoning_effort") {
        None | Some(Value::Null) => {}
        Some(Value::String(e)) if validate_effort(Some(e.as_str()), ALLOWED_EFFORTS) => {}
        _ => errors.push("unsupported agy reasoning effort".into()),
    }
    if req["target"]["transport"] == "local" {
        let settings_ok = req["target"]["work_dir"]
            .as_str()
            .is_some_and(|cwd| Path::new(&format!("{cwd}/.agents/agy-settings.local.json")).is_file());
        if !settings_ok {
            errors.push("missing local agy settings (.agents/agy-settings.local.json)".into());
        }
    }
    if req["target"]["transport"] == "ssh" && errors.is_empty() && argv(req).is_none() {
        errors.push("invalid agy SSH arguments (limit 100000 bytes per argument)".into())
    }
    errors
}

pub fn tool_command(step: &Value) -> Option<&str> {
    let tool = &step["tool_info"];
    if step["step_type"] != "tool" || !matches!(tool["name"].as_str()?, "command" | "run_command") {
        return None;
    }
    let p = &tool["parameters"];
    p["CommandLine"].as_str().or_else(|| p["command"].as_str())
}
/// Only the provider header establishes an exit, never text in the command body.
pub(crate) fn command_exit(event: &Value) -> Option<(i32, &str)> {
    let (_, output) = tool_output(event)?;
    let code = output
        .lines()
        .next()?
        .strip_prefix("Command exited with code ")?
        .strip_suffix('.')?
        .parse()
        .ok()?;
    Some((code, output))
}

pub fn tool_output(event: &Value) -> Option<(&str, &str)> {
    let step = &event["step_update"];
    if event["event"] != "step_update"
        || !matches!(step["state"].as_str()?, "SUCCESS" | "DONE" | "COMPLETED")
    {
        return None;
    }
    let t = &step["tool_info"];
    let output = t["output"].as_str().or_else(|| t["result"].as_str())?;
    Some((tool_command(step)?, output))
}

/// Extracts normalized native tool execution and denial records from an AGY result envelope.
pub fn extract_observation(result: &Value) -> NormalizedObservation {
    let events = result["raw_events"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let mut tool_events = Vec::new();
    for (idx, event) in events.iter().enumerate() {
        if event["event"] != "step_update" {
            continue;
        }
        let step = &event["step_update"];
        if step["step_type"] != "tool" {
            continue;
        }
        let tool = &step["tool_info"];
        let classified = if let Some(cmd) = tool_command(step) {
            Some((ToolKind::Command, cmd.to_owned()))
        } else if matches!(tool["name"].as_str(), Some("write_file" | "edit_file")) {
            tool["parameters"]["Path"]
                .as_str()
                .map(|p| (ToolKind::Write, p.to_owned()))
        } else {
            None
        }
        .or_else(|| denied(step).then_some((ToolKind::Other, String::new())));
        let Some((kind, target)) = classified else {
            continue;
        };
        if denied(step) {
            let key = step
                .get("step_index")
                .map(Value::to_string)
                .unwrap_or_else(|| format!("unknown-{idx}"));
            tool_events.push(NormalizedToolEvent {
                kind,
                target,
                executed: false,
                denied: true,
                exit_code: None,
                output: String::new(),
                denial_key: Some(key),
                raw_label: "unmatched agy permission denial".into(),
            });
        } else if kind == ToolKind::Command {
            if let Some((code, output)) = command_exit(event) {
                tool_events.push(NormalizedToolEvent {
                    kind,
                    target,
                    executed: true,
                    denied: false,
                    exit_code: Some(code),
                    output: output.to_owned(),
                    denial_key: None,
                    raw_label: String::new(),
                });
            }
        } else if kind == ToolKind::Write
            && matches!(step["state"].as_str(), Some("SUCCESS" | "DONE" | "COMPLETED"))
            && ["output", "result"]
                .iter()
                .any(|key| tool[*key].as_str().is_some_and(|v| !v.trim().is_empty()))
        {
            tool_events.push(NormalizedToolEvent {
                kind,
                target,
                executed: true,
                denied: false,
                exit_code: None,
                output: String::new(),
                denial_key: None,
                raw_label: String::new(),
            });
        }
    }
    let (_, unmatched) = denial_counts(events);
    NormalizedObservation {
        tool_events,
        orphan_denials: Vec::new(),
        unmatched_result_denials: unmatched,
        requires_observed_denial_step: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SID: &str = "12345678-1234-1234-1234-123456789abc";
    fn request() -> Value {
        json!({"schema_version":2,"provider":"agy","model":MODEL,"intent":"probe","budget_unit":"wall_time","timeout_seconds":60,"max_turns":null,"capabilities":["read"],"target":{"transport":"ssh","role":"sub","host":"192.0.2.1","ssh_user":"sub","work_dir":"/w"},"task":"probe"})
    }
    fn events() -> Vec<Value> {
        vec![
            json!({"event":"init","conversation_id":SID,"init":{"model":MODEL}}),
            json!({"event":"result","result":{"conversation_id":SID,"status":"SUCCESS","response":"ok"}}),
        ]
    }
    #[test]
    fn wall_time_and_resume() {
        let mut req = request();
        req["task"] = json!("é".repeat(49000));
        assert!(argv(&req)
            .unwrap()
            .last()
            .unwrap()
            .contains("--print-timeout 57s"));
        req["task"] = json!("é".repeat(50000) + "x");
        assert!(argv(&req).is_none());
        req["task"] = json!("probe");
        req["resume_session_id"] = json!(SID);
        req["resume_binding"] = json!({"provider":"agy","target":req["target"]});
        assert!(argv(&req)
            .unwrap()
            .last()
            .unwrap()
            .contains("--conversation"));
        req["resume_session_id"] = json!("bad");
        assert!(argv(&req).is_none());
    }
    #[test]
    fn ssh_argv_limit_includes_nested_quoting() {
        let mut req = request();
        let overhead = argv(&req).unwrap().last().unwrap().len() - "probe".len();
        req["task"] = json!("a".repeat(MAX_ARG_BYTES - overhead));
        assert!(violations(&req).is_empty());
        assert_eq!(argv(&req).unwrap().last().unwrap().len(), MAX_ARG_BYTES);
        for task in [
            "a".repeat(MAX_ARG_BYTES - overhead + 1),
            "'".repeat(25000),
            "é".repeat(50000),
        ] {
            req["task"] = json!(task);
            assert!(!violations(&req).is_empty());
            assert!(argv(&req).is_none());
            assert_eq!(invoke(&req)["exit_code"], 2);
        }
    }
    #[test]
    fn a_refusal_counts_whether_a_rule_or_the_hook_made_it() {
        let step = |message: &str| json!({"step_type":"tool","state":"ERROR","tool_info":{"error":{"message":message}}});
        assert!(denied(&step("permission check failed for command \"rm x\"")));
        assert!(denied(&step("tool call denied by pre-tool hook: agy_policy: command(rm)")));
        assert!(!denied(&step("command not found")));
    }

    #[test]
    fn command_summary_matches_one_denied_run_command() {
        let mut events = events();
        let step = json!({"event":"step_update","step_update":{
            "conversation_id":SID,"step_index":2,"step_type":"tool","state":"ERROR",
            "tool_info":{"name":"run_command","parameters":{"CommandLine":"pwd"},
                         "error":{"message":"permission check failed for command"}}
        }});
        events.insert(1, step.clone());
        events.insert(2, step);
        let summary = json!({"action":"command","display_name":"Bash"});
        events[3]["result"]["denied_actions"] = json!([summary]);
        assert_eq!(denial_counts(&events), (1, 0));
        let result = evaluate(&request(), Some(0), &events, "");
        assert_eq!(result["failure_evidence"]["permission_denials"], 1);
        assert_eq!(result["exit_code"], 4);
        assert_eq!(result["reason_codes"], json!(["PERMISSION_DENIED"]));
        assert_eq!(result["raw_events"], json!(events));

        events[3]["result"]["denied_actions"] = json!([summary, summary]);
        assert_eq!(denial_counts(&events), (2, 1));
        for other in [
            json!({"action":"command","step_index":3}),
            json!({"action":"command","parameters":{"CommandLine":"ls"}}),
            json!({"action":"read_file"}),
        ] {
            events[3]["result"]["denied_actions"] = json!([other]);
            assert_eq!(denial_counts(&events), (2, 1));
        }
        events[3]["result"]["denied_actions"] = json!([summary]);
        events.remove(2);
        events[1]["step_update"]["state"] = json!("DONE");
        assert_eq!(denial_counts(&events), (1, 1));
        events.remove(1);
        assert_eq!(denial_counts(&events), (1, 1));
    }

    #[test]
    fn native_outcomes() {
        let req = request();
        let mut events = events();
        let check = |ev: &[Value], rc, stderr: &str, expected| {
            let out = evaluate(&req, Some(rc), ev, stderr);
            assert_eq!(out["exit_code"], Value::from(expected));
            let schema = crate::agent_control::load_schema(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../schemas/agent-control-result.schema.json"),
            )
            .unwrap();
            let errors = crate::agent_control::schema_violations(&out, &schema, "$");
            assert!(errors.is_empty(), "{errors:?}");
            out
        };
        assert!(stream(b"{").is_none());
        check(&events, 0, "", 0);
        check(&events, 1, "", 4);
        check(&events[..1], 0, "", 5);
        events.push(events[1].clone());
        check(&events, 0, "", 5);
        events.pop();
        events[1]["result"]["response"] = json!(" ");
        events[1]["result"]["structured_output"] = json!({"answer":42});
        check(&events, 0, "", 0);
        check(&events, 0, "auto-denied", 4);
        events[1]["result"]["denied_actions"] = json!(["a"]);
        check(&events, 0, "", 4);
        events[1]["result"]["denied_actions"] = json!([]);
        events[1]["result"]["status"] = json!("ERROR");
        check(&events, 0, "", 4);
        events[1]["result"]["finished_reason"] = json!("print_timeout");
        assert_eq!(check(&events, 1, "", 124)["session_id"], SID);
        let denial = json!({"event":"step_update","step_update":{"conversation_id":SID,"state":"ERROR","step_type":"tool","step_index":3,"tool_info":{"error":{"message":"permission check failed for command"}}}});
        events.insert(1, denial.clone());
        events.insert(1, denial);
        assert_eq!(
            check(&events, 0, "auto-denied\nauto-denied", 4)["failure_evidence"]
                ["permission_denials"],
            1
        );
        events[3]["result"]["denied_actions"] = json!([{"step_index":3},{"step_index":4}]);
        assert_eq!(
            check(&events, 0, "", 4)["failure_evidence"]["permission_denials"],
            2
        );
        events[3]["result"]["denied_actions"] = json!([]);
        events.drain(1..3);
        events[0]["init"]["model"] = json!("other");
        assert!(check(&events, 0, "", 5)["session_id"].is_null());
        events[0]["init"]["model"] = json!(MODEL);
        events[1]["result"]["conversation_id"] = json!("12345678-1234-1234-1234-123456789abb");
        assert!(check(&events, 0, "", 5)["session_id"].is_null());
    }

    #[test]
    fn ssh_transport_uses_hardening_flock_and_setsid_watchdog() {
        let req = request();
        let ssh = argv(&req).unwrap();
        assert_eq!(ssh[0], "ssh");
        for flag in ["BatchMode=yes", "ConnectTimeout=8", "StrictHostKeyChecking=yes"] {
            assert!(ssh.iter().any(|t| t == flag), "missing {flag}");
        }
        let remote = crate::pyhelp::shlex_split(ssh.last().unwrap());
        assert_eq!(remote[0], "bash");
        assert_eq!(remote[1], "-lc");
        let script = &remote[2];
        assert!(script.contains("mkdir -p -- output"));
        assert!(script.contains("test -f /w/.agents/agy-settings.local.json"));
        assert!(script.contains("flock --nonblock --conflict-exit-code 75 /w/output/.a2a-worker.lock"));
        assert!(script.contains("setsid"));
        assert!(script.contains("kill -TERM"));
        assert!(script.contains("kill -KILL"));
    }

    #[test]
    fn classify_runner_failure_covers_runner_request_transport_and_task_planes() {
        // SSH transport rc=255 -> never rotate (None).
        assert!(classify_runner_failure(None, 255, "ssh", "ssh: connect failed").is_none());

        // Missing binary rc=127 -> rotate: true.
        let missing = classify_runner_failure(None, 127, "ssh", "agy: command not found").unwrap();
        assert_eq!(missing["signal"], "missing_binary");
        assert_eq!(missing["rotate"], true);
        assert_eq!(missing["returncode"], 127);

        // AGY_ERROR JSON HTTP 429 -> rotate: true.
        let agy_429 = classify_runner_failure(
            None,
            1,
            "ssh",
            r#"AGY_ERROR: {"error_code": 429, "code_kind": "http", "message": "quota"}"#,
        )
        .unwrap();
        assert_eq!(agy_429["signal"], "api_error");
        assert_eq!(agy_429["api_error_status"], 429);
        assert_eq!(agy_429["rotate"], true);

        // AGY_ERROR JSON HTTP 400 -> request rejected, rotate: false.
        let agy_400 = classify_runner_failure(
            None,
            1,
            "ssh",
            r#"AGY_ERROR: {"error_code": 400, "message": "bad prompt"}"#,
        )
        .unwrap();
        assert_eq!(agy_400["signal"], "request_rejected");
        assert_eq!(agy_400["api_error_status"], 400);
        assert_eq!(agy_400["rotate"], false);

        // RESOURCE_EXHAUSTED (code 429) -> rotate: true.
        let quota = classify_runner_failure(
            None,
            1,
            "local",
            "Error: RESOURCE_EXHAUSTED (code 429): try again later",
        )
        .unwrap();
        assert_eq!(quota["api_error_status"], 429);
        assert_eq!(quota["rotate"], true);

        // Zero events + nonzero rc + authentication required -> agy_auth_required, rotate: true.
        let auth = classify_runner_failure(
            Some(&json!([])),
            1,
            "ssh",
            "Error: Authentication required. Please run agy login.",
        )
        .unwrap();
        assert_eq!(auth["signal"], "agy_auth_required");
        assert_eq!(auth["rotate"], true);

        // HTTP 401 extracted from text -> rotate: true.
        let e401 = classify_runner_failure(None, 1, "local", "API Error: 401 Unauthorized").unwrap();
        assert_eq!(e401["api_error_status"], 401);
        assert_eq!(e401["rotate"], true);

        // Connection error -> api_error, null status, rotate: true.
        let conn = classify_runner_failure(
            None,
            1,
            "ssh",
            "Error: connect ECONNREFUSED 127.0.0.1:443",
        )
        .unwrap();
        assert_eq!(conn["signal"], "api_error");
        assert!(conn["api_error_status"].is_null());
        assert_eq!(conn["rotate"], true);

        // Ordinary task failure -> None.
        assert!(classify_runner_failure(
            Some(&Value::Array(events())),
            1,
            "ssh",
            "cargo test failed: 1 assertion failed",
        )
        .is_none());
    }

    #[test]
    fn evaluate_wires_rotating_runner_failure_into_schema_valid_runner_unavailable() {
        let req = request();
        let schema = crate::agent_control::load_schema(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../schemas/agent-control-result.schema.json"),
        )
        .unwrap();

        for (ev, rc, stderr, want_signal) in [
            (vec![], 127, "agy: command not found", "missing_binary"),
            (vec![], 1, "Authentication required", "agy_auth_required"),
            (vec![], 1, "RESOURCE_EXHAUSTED (code 429)", "api_error"),
            (vec![], 1, "socket hang up", "api_error"),
        ] {
            let out = evaluate(&req, Some(rc), &ev, stderr);
            assert_eq!(out["status"], "execution_failed", "{want_signal}");
            assert_eq!(out["exit_code"], 4, "{want_signal}");
            assert_eq!(out["reason_codes"], json!(["RUNNER_UNAVAILABLE"]), "{want_signal}");
            assert!(out["budget_outcome"].is_null(), "{want_signal}");
            assert_eq!(out["failure_evidence"]["signal"], want_signal);
            assert_eq!(out["failure_evidence"]["rotate"], true);
            assert_eq!(out["failure_evidence"]["permission_denials"], 0);
            assert_eq!(out["failure_evidence"]["soft_deny_notices"], 0);
            let errors = crate::agent_control::schema_violations(&out, &schema, "$");
            assert!(errors.is_empty(), "{want_signal}: {errors:?}");
        }

        // Non-rotating HTTP 400 with valid stream -> exit 4, NOT RUNNER_UNAVAILABLE.
        let mut failed_events = events();
        failed_events[1]["result"]["status"] = json!("ERROR");
        let out_400 = evaluate(&req, Some(1), &failed_events, "HTTP 400 Bad Request");
        assert_eq!(out_400["exit_code"], 4);
        assert_eq!(out_400["reason_codes"], json!(["NONZERO_EXIT"]));
        assert_eq!(out_400["failure_evidence"]["rotate"], false);
        assert_eq!(out_400["failure_evidence"]["api_error_status"], 400);
        assert!(crate::agent_control::schema_violations(&out_400, &schema, "$").is_empty());

        // SSH rc=255 -> not RUNNER_UNAVAILABLE.
        let ssh_255 = evaluate(&req, Some(255), &[], "ssh: connect to host timed out");
        assert_eq!(ssh_255["exit_code"], 5);
        assert_eq!(ssh_255["failure_evidence"]["rotate"], false);
        assert!(crate::agent_control::schema_violations(&ssh_255, &schema, "$").is_empty());

        // Remote watchdog rc=124 with no terminal event -> schema-valid timeout.
        let reaped = evaluate(&req, Some(124), &[], "");
        assert_eq!(reaped["status"], "timeout");
        assert_eq!(reaped["exit_code"], 124);
        assert_eq!(reaped["reason_codes"], json!(["TIMEOUT"]));
        assert_eq!(reaped["budget_outcome"], "external_interruption");
        assert!(crate::agent_control::schema_violations(&reaped, &schema, "$").is_empty());
    }

    #[test]
    fn reasoning_effort_rejects_none_minimal_and_unknown_values() {
        let mut req = request();
        assert!(violations(&req).is_empty());
        req["reasoning_effort"] = Value::Null;
        assert!(violations(&req).is_empty());
        for allowed in ["default", "low", "medium", "high", "xhigh", "max"] {
            req["reasoning_effort"] = json!(allowed);
            assert!(violations(&req).is_empty(), "expected allowed effort {allowed}");
            assert!(argv(&req).is_some(), "expected argv for effort {allowed}");
        }
        for rejected in ["none", "minimal", "ultra", ""] {
            req["reasoning_effort"] = json!(rejected);
            let errs = violations(&req);
            assert!(
                errs.iter().any(|e| e.contains("reasoning effort")),
                "expected reasoning effort violation for {rejected:?}, got {errs:?}"
            );
            assert!(argv(&req).is_none(), "expected argv None for {rejected:?}");
            let out = invoke(&req);
            assert_eq!(out["exit_code"], 2, "expected exit 2 for {rejected:?}");
            assert_eq!(out["status"], "invalid_request");
        }
    }

    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            if self.0.exists() {
                std::fs::remove_dir_all(&self.0).ok();
            }
        }
    }

    #[test]
    fn missing_local_settings_returns_violation_and_schema_valid_exit_2() {
        let dir = TempDir(
            std::env::temp_dir().join(format!("agy-local-settings-{}", std::process::id())),
        );
        if dir.0.exists() {
            std::fs::remove_dir_all(&dir.0).unwrap();
        }
        std::fs::create_dir_all(&dir.0).unwrap();

        let mut req = request();
        req["target"] = json!({
            "transport": "local",
            "role": "main",
            "work_dir": dir.0.display().to_string(),
        });

        let errs = violations(&req);
        assert!(
            errs.iter().any(|e| e.contains("agy-settings.local.json")),
            "expected missing local settings violation, got {errs:?}"
        );
        assert!(argv(&req).is_none());

        let out = invoke(&req);
        assert_eq!(out["status"], "invalid_request");
        assert_eq!(out["exit_code"], 2);
        assert_eq!(out["reason_codes"], json!(["REQUEST_SCHEMA_INVALID"]));
        let schema = crate::agent_control::load_schema(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../schemas/agent-control-result.schema.json"),
        )
        .unwrap();
        let schema_errs = crate::agent_control::schema_violations(&out, &schema, "$");
        assert!(schema_errs.is_empty(), "{schema_errs:?}");

        // Once the settings file exists, violations clear and argv builds.
        std::fs::create_dir_all(dir.0.join(".agents")).unwrap();
        std::fs::write(dir.0.join(".agents/agy-settings.local.json"), "{}").unwrap();
        assert!(violations(&req).is_empty());
        assert!(argv(&req).is_some());
    }

    #[test]
    fn denied_write_step_without_path_remains_observable_as_undeclared_denial() {
        let result = json!({
            "provider": "agy",
            "reason_codes": ["PERMISSION_DENIED"],
            "raw_events": [{
                "event": "step_update",
                "step_update": {
                    "conversation_id": SID,
                    "step_index": 7,
                    "step_type": "tool",
                    "state": "ERROR",
                    "tool_info": {
                        "name": "write_file",
                        "parameters": {},
                        "error": {"message": "permission check failed for write_file"}
                    }
                }
            }]
        });
        let obs = extract_observation(&result);
        assert_eq!(obs.tool_events.len(), 1);
        assert!(obs.tool_events[0].denied);
        let undeclared = crate::native_probes::undeclared_denials(&result, &[]);
        assert!(
            !undeclared.is_empty(),
            "denied write_file without parameters.Path must not fail open"
        );
    }
}
