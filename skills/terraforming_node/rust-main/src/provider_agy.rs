//! Antigravity print-mode adapter. Only a stream with one verified conversation can be resumed.
use crate::agent_control::process::{subprocess_run, RunError};
use crate::pyhelp::shlex_quote;
use agent_runtime_support::serde_json::{self, json, Value};
use std::{collections::HashSet, path::Path};

const MAX_ARG_BYTES: usize = 100_000;
const MODEL: &str = "gemini-4-neon-medium";
pub const BACKEND_DEFAULT_MODEL: &[(&str, &str)] = &[("google", MODEL)];
pub const RUNNER_ALIASES: &[crate::agent_control::RunnerAlias] = &[("agy", ("google", MODEL))];
pub fn supports() -> Value {
    json!({"schema_versions":[2],"budget_units":["wall_time"],"native_turn_limit":false,"resume":"explicit_native_id","structured_output":"stream-json","capabilities_mode":"workspace_settings"})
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
        args.extend(["--effort".into(), effort.into()]);
    }
    match target["transport"].as_str()? {
        "local" => Path::new(&settings).is_file().then_some(args),
        "ssh" => {
            let mut ssh = vec!["ssh".into()];
            ssh.extend(
                crate::provider_claude_code::SSH_HARDENING
                    .iter()
                    .map(|s| s.to_string()),
            );
            let command = args
                .iter()
                .map(|s| shlex_quote(s))
                .collect::<Vec<_>>()
                .join(" ");
            let script = format!(
                "cd -- {} && test -f {} && exec timeout {timeout} {command}",
                shlex_quote(cwd),
                shlex_quote(&settings)
            );
            ssh.extend([
                "--".into(),
                format!(
                    "{}@{}",
                    target["ssh_user"].as_str()?,
                    target["host"].as_str()?
                ),
                format!("bash -lc {}", shlex_quote(&script)),
            ]);
            ssh.iter()
                .all(|arg| arg.len() <= MAX_ARG_BYTES)
                .then_some(ssh)
        }
        _ => None,
    }
}

pub fn denied(step: &Value) -> bool {
    step["step_type"] == "tool"
        && step["state"] == "ERROR"
        && step["tool_info"]["error"]["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("permission check failed"))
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
    let (status, code, reasons, budget) = if count > 0 {
        ("execution_failed", 4, vec!["PERMISSION_DENIED"], "aborted")
    } else if !valid {
        ("malformed_output", 5, vec!["MALFORMED_JSON"], "unknown")
    } else if result["status"] == "ERROR" && result["finished_reason"] == "print_timeout" {
        ("timeout", 124, vec!["TIMEOUT"], "exhausted")
    } else if rc != Some(0) || result["status"] != "SUCCESS" {
        (
            "execution_failed",
            4,
            vec![if rc == Some(0) {
                "IS_ERROR"
            } else {
                "NONZERO_EXIT"
            }],
            "aborted",
        )
    } else if output.is_none() {
        ("malformed_output", 5, vec!["MALFORMED_JSON"], "unknown")
    } else {
        ("completed", 0, vec![], "within_budget")
    };
    let accepted_output = valid && rc == Some(0) && result["status"] == "SUCCESS";
    let evidence = if code == 0 {
        Value::Null
    } else {
        json!({
            "signal": if count > 0 { "permission_denied" } else if code == 124 { "print_timeout" } else { "agy_failure" },
            "permission_denials": count,
            "soft_deny_notices": notices,
            "rotate": false
        })
    };
    json!({
        "schema_version": 2, "provider": "agy", "intent": req["intent"],
        "status": status, "exit_code": code, "reason_codes": reasons,
        "model_requested": req["model"], "model_used": model.into_iter().collect::<Vec<_>>(),
        "output": if accepted_output {output} else {None},
        "session_id": if valid {id} else {None},
        "num_turns": null, "budget_outcome": budget,
        "duration_ms": null, "duration_api_ms": null, "raw_exit_code": rc,
        "execution_started": if events.is_empty(){None}else{Some(true)},
        "usage": result["usage"], "failure_evidence": evidence, "raw_events": events
    })
}

pub fn invoke(req: &Value) -> Value {
    let Some(args) = argv(req) else {
        if req["target"]["transport"] == "ssh" {
            return crate::agent_control::invalid_request_result(Some(req));
        }
        return evaluate(req, None, &[], "");
    };
    let cwd = if req["target"]["transport"] == "local" {
        req["target"]["work_dir"].as_str()
    } else {
        None
    };
    match subprocess_run(&args, cwd, req["timeout_seconds"].as_f64()) {
        Ok(done) => evaluate(
            req,
            Some(done.returncode),
            &stream(&done.stdout).unwrap_or_default(),
            &String::from_utf8_lossy(&done.stderr),
        ),
        Err(RunError::Timeout { .. }) => {
            let mut out = evaluate(req, None, &[], "");
            out["status"] = json!("timeout");
            out["exit_code"] = json!(124);
            out["reason_codes"] = json!(["TIMEOUT"]);
            out["budget_outcome"] = json!("external_interruption");
            out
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
    if req["target"]["transport"] == "ssh" && errors.is_empty() && argv(req).is_none() {
        errors.push("invalid agy SSH arguments (limit 100000 bytes per argument)".into())
    }
    if req["reasoning_effort"] == "minimal" {
        errors.push("unsupported agy reasoning effort".into())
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
}
