//! `space_gate.sh` — the managed PreToolUse hook that judges writes outside the workspace against the registered external
//! spaces ledger at run time (plan_26121214 · addendum "deny hook · writes only" · owner `terraforming_node`).
//!
//! ```text
//! space_gate.sh --workspace W [--node-id ID]      (hook input JSON on stdin)
//! ```
//!
//! Installed once, by a human, as a hook of the sub's managed settings (matcher `Edit|Write|MultiEdit|NotebookEdit|Bash`).
//! It reads the common-layer ledger (`role_contract::space_ledger::COMMON_FILE` under `W`) every time it runs, so a
//! registration, a rung change or a release takes effect with no new install, and a branch switch changes nothing:
//! the ledger and this gate have no topology.
//!
//! * File tools (`file_path`, `notebook_path`): inside `W` — silent (the static rules decide); the ledger file itself —
//!   deny `ledger_write`; a model-store root — deny `model_store`; a space at `insert` and up — silent; a `read` space —
//!   deny `level_exceeded`; anything else outside — deny `unregistered_external_write`; an unreadable ledger — deny
//!   `ledger_unreadable` for every outside write.
//! * Bash: only `bash <absolute script> [args]` (no shell control character) is judged, on the `modify` rung. Outside
//!   `W`: under a space at `modify` and up — allow (under prefix Bash rules the hook's allow is what opens the run, H0);
//!   under a lower rung — deny `level_exceeded`; outside every space — deny `unregistered_external_exec`; a model-store
//!   root or an unreadable ledger — deny (the relay grants bare `Bash`, so silence would run it: H9 R2, 2026-12-12).
//!   Every other command — silent.
//!
//! agy (`toolCall` input): the same outside-workspace verdicts first, then the node's installed policy (`agy_policy`), so a
//! plain `agy` session follows `.agents/agy-settings.local.json` as one started with `--settings` does.
//!
//! Reads are not judged (the `read` rung is supervised after the fact by the relay).
//!
//! Silent is no output. A decision is the PreToolUse JSON on stdout. Exit: 0 silent or decided · 1 unreadable input or
//! usage, a non-blocking hook error (never 2: exit 2 is Claude Code's blocking signal, and a broken install must not
//! block the Bash that rebuilds it — the permission drift check reports a missing gate fail-closed instead). Residual
//! risk (non-adversarial model, documented): a timed-out hook does not block; Bash writes other than a script run are
//! not judged here.

use crate::agy_policy::Verdict;
use agent_runtime_support::serde_json::{self, json, Value};
use role_contract::space_ledger::{self as ledger, GateVerdict};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const EXIT_INPUT: i32 = 1;
const USAGE: &str = "usage: space_gate.sh --workspace W [--node-id ID]  (PreToolUse hook input JSON on stdin)";
/// The file tools the gate judges and the input key naming their target.
const FILE_TOOLS: [(&str, &str); 4] = [("Edit", "file_path"), ("Write", "file_path"), ("MultiEdit", "file_path"), ("NotebookEdit", "notebook_path")];

/// The decision for one hook input, with the workspace and the node's ledger already read.
pub fn decide(input: &Value, workspace: &Path, stores: &[String], spaces: &Result<Vec<ledger::Space>, String>) -> Result<GateVerdict, String> {
    let tool = input.get("tool_name").and_then(Value::as_str).ok_or("hook input has no tool_name")?;
    let tool_input = input.get("tool_input").unwrap_or(&Value::Null);
    let cwd = input.get("cwd").and_then(Value::as_str).map(PathBuf::from).unwrap_or_else(|| workspace.to_path_buf());
    if let Some((_, key)) = FILE_TOOLS.iter().find(|(t, _)| *t == tool) {
        let Some(target) = tool_input.get(*key).and_then(Value::as_str) else {
            return Err(format!("{tool} input has no {key}"));
        };
        let Some(t) = ledger::resolve_target(target, &cwd) else {
            return Err(format!("{tool} target {target:?} cannot be resolved"));
        };
        return Ok(ledger::write_verdict(&t, workspace, stores, spaces));
    }
    if tool == "Bash" {
        let command = tool_input.get("command").and_then(Value::as_str).unwrap_or("");
        return Ok(match ledger::script_run(command).and_then(|s| ledger::resolve_target(&s, &cwd)) {
            Some(script) => ledger::exec_verdict(&script, workspace, stores, spaces),
            None => GateVerdict::Silent,
        });
    }
    Ok(GateVerdict::Silent)
}

/// The PreToolUse output for a verdict (`None` = silent).
pub fn output(v: &GateVerdict) -> Option<Value> {
    let (decision, reason) = match v {
        GateVerdict::Silent => return None,
        GateVerdict::Allow { space } => ("allow", format!("space_gate: script run under the registered space {space} (modify or above)")),
        GateVerdict::Deny { reason, detail } => (
            "deny",
            format!("space_gate {reason}: {detail}. A space and its rung are registered by the main's ledger writer (space_ledger.sh); do not work around it: record the denial (denial_class deny_rule_match) and ask the main through input-required. held_steps is only for a scoped_rm hold."),
        ),
    };
    Some(json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
            "permissionDecisionReason": reason,
        }
    }))
}

fn parse(args: &[String]) -> Result<(PathBuf, Option<String>), String> {
    let (mut ws, mut node) = (None, None);
    let mut i = 0;
    while i < args.len() {
        match (args[i].as_str(), args.get(i + 1)) {
            ("--workspace", Some(v)) => ws = Some(PathBuf::from(v)),
            ("--node-id", Some(v)) => node = Some(v.clone()),
            (w, _) => return Err(format!("unknown or incomplete argument: {w}")),
        }
        i += 2;
    }
    let ws = ws.ok_or("--workspace is required")?;
    if !ws.is_absolute() {
        return Err("--workspace must be absolute".into());
    }
    Ok((ws, node))
}

/// Run with the arguments after the program name and the hook input text.
pub fn run(args: &[String], stdin: &str) -> (i32, Option<String>) {
    let (ws, node) = match parse(args) {
        Ok(x) => x,
        Err(m) => {
            eprintln!("[space_gate] {m}\n{USAGE}");
            return (EXIT_INPUT, None);
        }
    };
    let input: Value = match serde_json::from_str(stdin) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[space_gate] hook input is not JSON: {e}");
            return (EXIT_INPUT, None);
        }
    };
    let workspace = std::fs::canonicalize(&ws).unwrap_or(ws);
    let (stores, spaces) = match ledger::node_authority(&workspace, node.as_deref()) {
        Ok(a) => (a.stores, Ok(a.spaces)),
        Err(m) => (Vec::new(), Err(m)),
    };
    if let Some(call) = input.get("toolCall") {
        let args = &call["args"];
        if call["name"] == "run_command" {
            if let Some(command) = args["CommandLine"].as_str() {
                if let Err(reason) = crate::agy_canary::guard_scoped(command, &workspace, &spaces, &input)
                    .and_then(|()| crate::agy_canary::guard(command, &workspace, &stores, &spaces))
                {
                    return (0, Some(json!({"decision":"deny","reason":reason}).to_string()));
                }
            }
        }
        let cwd = input["cwd"].as_str().map_or_else(|| workspace.clone(), PathBuf::from);
        let policy = || match crate::agy_policy::judge(call, &cwd, &workspace) {
            Verdict::Approve => json!({"decision":"auto_approve"}),
            Verdict::Deny(reason) => json!({"decision":"deny","reason":reason}),
            Verdict::Defer(reason) => json!({"reason":reason}),
        };
        if !matches!(call["name"].as_str(), Some("write_file" | "edit_file" | "run_command")) {
            return (0, Some(policy().to_string()));
        }
        let normalized = match call["name"].as_str() {
            Some("write_file" | "edit_file") => json!({"tool_name":"Write","tool_input":{"file_path":args["Path"]},"cwd":input["cwd"]}),
            Some("run_command") if args["CommandLine"].is_string() => json!({"tool_name":"Bash","tool_input":{"command":args["CommandLine"]},"cwd":input["cwd"]}),
            _ => Value::Null,
        };
        let reply = match decide(&normalized, &workspace, &stores, &spaces) {
            Err(m) => json!({"decision":"deny","reason":m}),
            Ok(GateVerdict::Deny { reason, detail }) => json!({"decision":"deny","reason":format!("space_gate {reason}: {detail}")}),
            Ok(_) => policy(),
        };
        return (0, Some(reply.to_string()));
    }
    match decide(&input, &workspace, &stores, &spaces) {
        Ok(v) => (0, output(&v).map(|o| o.to_string())),
        Err(m) => {
            eprintln!("[space_gate] {m}");
            (EXIT_INPUT, None)
        }
    }
}

pub fn main(args: &[String]) -> i32 {
    let mut stdin = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut stdin) {
        eprintln!("[space_gate] stdin: {e}");
        return EXIT_INPUT;
    }
    let (code, out) = run(args, &stdin);
    if let Some(o) = out {
        println!("{o}");
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fx {
        root: PathBuf,
        ws: PathBuf,
        ext: PathBuf,
    }

    fn fixture(tag: &str) -> Fx {
        let root = std::env::temp_dir().join(format!("space_gate_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ws = root.join("ws");
        let ext = root.join("ext");
        for d in ["output/single", "output/multi"] {
            std::fs::create_dir_all(ws.join(d)).unwrap();
        }
        for d in ["ro", "ins", "mod/bin", "free"] {
            std::fs::create_dir_all(ext.join(d)).unwrap();
        }
        let ws = std::fs::canonicalize(&ws).unwrap();
        let ext = std::fs::canonicalize(&ext).unwrap();
        std::fs::write(ws.join("output/single/manifest.yaml"), format!("self_role: sub\nnas_model_path: {}/nas\nnodes:\n  - {{role: sub, node_id: sub}}\n", ext.display())).unwrap();
        std::fs::write(
            ws.join(ledger::COMMON_FILE),
            format!(
                "registered_external_spaces:\n  sub:\n    - {{path: {e}/ro, level: read, purpose: p, source: user, reason: r}}\n    - {{path: {e}/ins, level: insert, purpose: p, source: user, reason: r}}\n    - {{path: {e}/mod, level: modify, purpose: p, source: user, reason: r}}\n  other:\n    - {{path: {e}/free, level: modify, purpose: p, source: user, reason: r}}\n",
                e = ext.display()
            ),
        )
        .unwrap();
        Fx { root, ws, ext }
    }

    fn hook(fx: &Fx, tool: &str, input: Value) -> (i32, Option<String>) {
        let args = vec!["--workspace".to_string(), fx.ws.display().to_string()];
        let v = json!({"tool_name": tool, "tool_input": input, "cwd": fx.ws.display().to_string()});
        run(&args, &v.to_string())
    }

    fn decision(r: &(i32, Option<String>)) -> String {
        match &r.1 {
            None => "silent".into(),
            Some(t) => {
                let v: Value = serde_json::from_str(t).unwrap();
                let d = v["hookSpecificOutput"]["permissionDecision"].as_str().unwrap().to_string();
                let why = v["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
                match why.split_whitespace().nth(1) {
                    Some(code) if d == "deny" => format!("deny:{}", code.trim_end_matches(':')),
                    _ => d,
                }
            }
        }
    }

    fn file(fx: &Fx, tool: &str, path: &Path) -> String {
        let key = if tool == "NotebookEdit" { "notebook_path" } else { "file_path" };
        decision(&hook(fx, tool, json!({ key: path.display().to_string() })))
    }

    #[test]
    fn writes_follow_the_rung() {
        let fx = fixture("w");
        let e = &fx.ext;
        for tool in ["Edit", "Write", "MultiEdit", "NotebookEdit"] {
            assert_eq!(file(&fx, tool, &fx.ws.join("configs/x.yaml")), "silent", "{tool} workspace");
            assert_eq!(file(&fx, tool, &e.join("ins/new/f")), "silent", "{tool} insert");
            assert_eq!(file(&fx, tool, &e.join("mod/f")), "silent", "{tool} modify");
            assert_eq!(file(&fx, tool, &e.join("ro/f")), "deny:level_exceeded", "{tool} read");
            assert_eq!(file(&fx, tool, &e.join("free/f")), "deny:unregistered_external_write", "{tool} other node's space");
            assert_eq!(file(&fx, tool, &e.join("nas/m/config.json")), "deny:model_store", "{tool} store");
            assert_eq!(file(&fx, tool, Path::new("/etc/canary")), "deny:unregistered_external_write", "{tool} floor");
        }
        assert_eq!(file(&fx, "Edit", &fx.ws.join(ledger::COMMON_FILE)), "deny:ledger_write");
        // `..` and a link inside the workspace are judged where they land.
        assert_eq!(file(&fx, "Write", &fx.ws.join("../ext/ro/f")), "deny:level_exceeded");
        std::os::unix::fs::symlink(e.join("ro"), fx.ws.join("link")).unwrap();
        assert_eq!(file(&fx, "Write", &fx.ws.join("link/f")), "deny:level_exceeded");
        // A relative path is taken against the input cwd.
        assert_eq!(file(&fx, "Write", Path::new("configs/y")), "silent");
        // Reads and other tools are not judged.
        assert_eq!(decision(&hook(&fx, "Read", json!({"file_path": e.join("free/f").display().to_string()}))), "silent");
        std::fs::remove_dir_all(&fx.root).ok();
    }

    #[test]
    fn script_runs_open_from_modify() {
        let fx = fixture("x");
        let e = fx.ext.display().to_string();
        let bash = |c: String| decision(&hook(&fx, "Bash", json!({ "command": c })));
        assert_eq!(bash(format!("bash {e}/mod/bin/run.sh --x 1")), "allow");
        // Below modify and outside every space a run is denied: the relay's bare `Bash` would let it through.
        assert_eq!(bash(format!("bash {e}/ins/run.sh")), "deny:level_exceeded");
        assert_eq!(bash(format!("bash {e}/ro/run.sh")), "deny:level_exceeded");
        assert_eq!(bash(format!("bash {e}/free/run.sh")), "deny:unregistered_external_exec");
        assert_eq!(bash(format!("bash {e}/mod/bin/run.sh; rm -rf /")), "silent");
        assert_eq!(bash(format!("bash {e}/mod/bin/run.sh && x")), "silent");
        assert_eq!(bash(format!("sh {e}/mod/bin/run.sh")), "silent");
        assert_eq!(bash("bash skills/terraforming_node/scripts/scoped_rm.sh -- /x".into()), "silent");
        assert_eq!(bash(format!("bash {}/scripts/x.sh", fx.ws.display())), "silent");
        std::fs::remove_dir_all(&fx.root).ok();
    }

    #[test]
    fn the_ledger_is_read_each_run_and_has_no_topology() {
        let fx = fixture("l");
        let target = fx.ext.join("ro/f");
        assert_eq!(file(&fx, "Write", &target), "deny:level_exceeded");
        // A rung change takes effect on the next call, with nothing installed.
        let text = std::fs::read_to_string(fx.ws.join(ledger::COMMON_FILE)).unwrap().replace("ro, level: read", "ro, level: insert");
        std::fs::write(fx.ws.join(ledger::COMMON_FILE), text).unwrap();
        assert_eq!(file(&fx, "Write", &target), "silent");
        // The other topology's manifest does not change the answer (one ledger, one node).
        std::fs::write(fx.ws.join("output/multi/manifest.yaml"), "self_role: sub\nnodes:\n  - {role: sub, node_id: sub}\n").unwrap();
        assert_eq!(file(&fx, "Write", &target), "silent");
        // A missing ledger denies every outside write; a malformed one too; the workspace stays silent.
        std::fs::remove_file(fx.ws.join(ledger::COMMON_FILE)).unwrap();
        assert_eq!(file(&fx, "Write", &target), "deny:unregistered_external_write");
        std::fs::write(fx.ws.join(ledger::COMMON_FILE), "registered_external_spaces: [1]\n").unwrap();
        assert_eq!(file(&fx, "Write", &target), "deny:ledger_unreadable");
        assert_eq!(file(&fx, "Write", &fx.ws.join("configs/z")), "silent");
        std::fs::remove_dir_all(&fx.root).ok();
    }

    #[test]
    fn bad_input_is_a_non_blocking_error() {
        let fx = fixture("e");
        let ws = vec!["--workspace".to_string(), fx.ws.display().to_string()];
        assert_eq!(run(&ws, "not json"), (EXIT_INPUT, None));
        assert_eq!(run(&ws, "{\"tool_input\": {}}"), (EXIT_INPUT, None));
        assert_eq!(run(&ws, "{\"tool_name\": \"Write\", \"tool_input\": {}}"), (EXIT_INPUT, None));
        assert_eq!(run(&[], "{}"), (EXIT_INPUT, None));
        assert_eq!(run(&["--workspace".into(), "rel".into()], "{}"), (EXIT_INPUT, None));
        std::fs::remove_dir_all(&fx.root).ok();
    }
}

#[test]
fn agy_rejects_unregistered_writes() {
    for call in [json!({"name":"write_file","args":{"Path":"/outside/x"}}), json!({"name":"edit_file","args":{}}), json!({"name":"run_command","args":{"CommandLine":"bash /outside/x"}})] {
        let (rc,out) = run(&["--workspace".into(),"/workspace".into()], &json!({"toolCall":call}).to_string());
        assert_eq!(rc, 0);
        assert_eq!(serde_json::from_str::<Value>(&out.unwrap()).unwrap()["decision"], "deny");
    }
}

#[test]
fn agy_follows_the_installed_policy_after_the_space_verdict() {
    let ws = std::env::temp_dir().join(format!("space_gate_agy_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ws);
    std::fs::create_dir_all(ws.join(".agents")).unwrap();
    let ws = std::fs::canonicalize(&ws).unwrap();
    let ask = |call: Value| -> Value {
        let input = json!({"cwd": ws, "toolCall": call}).to_string();
        let (rc, out) = run(&["--workspace".into(), ws.display().to_string()], &input);
        assert_eq!(rc, 0);
        serde_json::from_str(&out.unwrap()).unwrap()
    };
    let shell = |line: &str| json!({"name":"run_command","args":{"CommandLine":line}});
    assert_eq!(ask(shell("git status"))["decision"], Value::Null, "no policy file: agy's own prompt decides");
    std::fs::write(ws.join(crate::agy_policy::POLICY_FILE), r#"{"toolPermission":"always-proceed","permissions":{"deny":["command(rm)"]}}"#).unwrap();
    assert_eq!(ask(shell("date > x && git status"))["decision"], "auto_approve");
    assert_eq!(ask(shell("date > x && rm -rf y"))["decision"], "deny");
    assert_eq!(ask(json!({"name":"search_web","args":{"query":"q"}}))["decision"], "auto_approve");
    assert_eq!(ask(json!({"name":"write_file","args":{"Path":ws.join("a")}}))["decision"], "auto_approve");
    assert_eq!(ask(json!({"name":"write_file","args":{"Path":"/outside/x"}}))["decision"], "deny");
    std::fs::remove_dir_all(&ws).ok();
}
