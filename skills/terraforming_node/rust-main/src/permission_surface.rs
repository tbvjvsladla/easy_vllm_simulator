//! The effective permission surface of a sub, as the Agent_Card extension `urn:easy-vllm:ext:permission-surface:v1`
//! (plan_26121207 cell ④ · Q8-1 · Q11-1 · Q14 · Q15).
//!
//! * The render derives the extension deterministically from the main's measurement file
//!   (`output/permission_surface_measured.json` of the main work tree, topology-neutral since plan_26121214: the
//!   installed permission files are the same bytes on both branches, so one measurement holds for both and a branch
//!   switch does not turn a measured capability back into `unknown`); nobody edits the card by hand. A capability with no measured
//!   row is `unknown` with the source "설치 회수물 없음": the human install and its canary evidence are what flip it.
//! * The rendered card is the one value both readers use: relay's assignment eligibility filter and pre-send warning,
//!   and the campaign briefs. They read the card; they never re-derive it.
//! * The instruction scan is a text check. It catches commands written in the instruction, not deletions that happen
//!   inside a script or a wrapper the instruction names (residual risk accepted in Q11-1).

use agent_runtime_support::serde_json::{json, Map, Value};

pub const EXT_URI: &str = "urn:easy-vllm:ext:permission-surface:v1";
/// The measurement file inside `output/` of the main work tree (one for both topologies · plan_26121214).
pub const MEASURED_FILE: &str = "permission_surface_measured.json";
pub const HARNESSES: [&str; 3] = ["claude_code", "codex_cli", "agy"];
/// `rm_denial_enforced`: an rm the instruction asks for is denied by the installed surface (so the sub holds it).
/// `launch_detached`: setsid/nohup launches run. `registered_space_ops`: the registered external spaces are writable.
/// `scoped_delete`: scoped_rm deletes on a delete rung, holds an unregistered path, forbids the floor and the model store.
/// `edit_floor_denied`: a write to a deny-floor path is refused by the permission rule (plan_26121209 R6).
pub const CAPABILITIES: [&str; 5] = ["rm_denial_enforced", "launch_detached", "registered_space_ops", "scoped_delete", "edit_floor_denied"];
pub const STATES: [&str; 4] = ["available", "unavailable", "unknown", "inactive"];
pub const NO_EVIDENCE: &str = "설치 회수물 없음";
pub const NO_CARD: &str = "카드 없음";
pub const NO_REQUEST: &str = "요청 미발행";

/// The path of the main's measurement file for the checkout `repo` (a linked worktree reads its main work tree's).
pub fn measured_path(repo: &str) -> String {
    role_contract::space_ledger::main_work_tree(std::path::Path::new(repo)).join("output").join(MEASURED_FILE).display().to_string()
}

/// The main's measurement file (absent = no rows). A malformed file fails loud, and so does a per-topology file an
/// older writer left (`output/<t>/…`) while the neutral one is absent: it is moved, never silently ignored.
pub fn load_measured(repo: &str) -> Result<Value, String> {
    let path = measured_path(repo);
    match std::fs::read_to_string(&path) {
        Ok(text) => agent_runtime_support::serde_json::from_str(&text).map_err(|e| format!("{path}: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let here = std::path::Path::new(repo).to_path_buf();
            let root = role_contract::space_ledger::main_work_tree(&here);
            let legacy = [here, root].into_iter().flat_map(|w| ["single", "multi"].map(|t| w.join("output").join(t).join(MEASURED_FILE)));
            match legacy.into_iter().find(|p| p.is_file()) {
                Some(old) => Err(format!("{} is a per-topology measurement left by an older writer — move it to {path} (plan_26121214)", old.display())),
                None => Ok(Value::Null),
            }
        }
        Err(e) => Err(format!("{path}: {e}")),
    }
}

/// The extension params from the measurement document (`Null` = no measurement yet).
///
/// Document shape: `{"open_request": "request_…" | null, "rows": [{"harness", "capability", "state", "evidence"}]}`.
pub fn derive(measured: &Value) -> Result<Value, String> {
    let rows = match measured {
        Value::Null => Vec::new(),
        Value::Object(m) => match m.get("rows") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a.clone(),
            Some(_) => return Err(format!("{MEASURED_FILE}: rows must be a list")),
        },
        _ => return Err(format!("{MEASURED_FILE}: must be a mapping")),
    };
    let mut caps = Map::new();
    for h in HARNESSES {
        let mut per = Map::new();
        for c in CAPABILITIES {
            per.insert(
                c.into(),
                json!({"state": "unknown", "surface_source": "declared", "source": NO_EVIDENCE}),
            );
        }
        caps.insert(h.into(), Value::Object(per));
    }
    for (i, row) in rows.iter().enumerate() {
        let t = |k: &str| row.get(k).and_then(Value::as_str).unwrap_or("");
        let (h, c, st, ev) = (t("harness"), t("capability"), t("state"), t("evidence"));
        if !HARNESSES.contains(&h) || !CAPABILITIES.contains(&c) || !STATES.contains(&st) || ev.is_empty() {
            return Err(format!(
                "{MEASURED_FILE}: rows[{i}] needs a known harness, capability and state and an evidence pointer"
            ));
        }
        caps[h][c] = json!({"state": st, "surface_source": "measured", "source": ev});
    }
    let open_request = measured.get("open_request").cloned().unwrap_or(Value::Null);
    if !(open_request.is_null() || open_request.as_str().is_some_and(|s| !s.is_empty())) {
        return Err(format!("{MEASURED_FILE}: open_request must be a request id or null"));
    }
    Ok(json!({"capabilities": caps, "open_request": open_request}))
}

/// The params of the extension inside a rendered card, if the card carries it.
pub fn card_params(card: &Value) -> Option<&Value> {
    card.get("capabilities")?
        .get("extensions")?
        .as_array()?
        .iter()
        .find(|e| e.get("uri").and_then(Value::as_str) == Some(EXT_URI))?
        .get("params")
}

/// One capability's (state, source) on the card. No card or no extension = unknown.
pub fn state_of(params: Option<&Value>, harness: &str, capability: &str) -> (String, String) {
    match params.and_then(|p| p.get("capabilities")?.get(harness)?.get(capability)) {
        Some(c) => (
            c.get("state").and_then(Value::as_str).unwrap_or("unknown").to_string(),
            c.get("source").and_then(Value::as_str).unwrap_or(NO_EVIDENCE).to_string(),
        ),
        None => ("unknown".into(), NO_CARD.into()),
    }
}

fn shell_words(task: &str) -> Vec<Vec<String>> {
    // Split into simple commands at shell separators; each is a list of words.
    let mut out = Vec::new();
    for line in task.lines() {
        let line = line.trim_start_matches(|c: char| c == '$' || c == '>' || c.is_whitespace() || c == '`');
        for part in line.split(|c| matches!(c, ';' | '|' | '&' | '(' | ')' | '`')) {
            let words: Vec<String> = part
                .split_whitespace()
                .map(|w| w.trim_matches(|c| c == '"' || c == '\'').to_string())
                .filter(|w| !w.is_empty())
                .collect();
            if !words.is_empty() {
                out.push(words);
            }
        }
    }
    out
}

/// The capabilities an instruction text needs. A command word counts at a command position, after wrappers
/// (`sudo`, `setsid`, `nohup`, `env`, `timeout N`, `bash -c`).
pub fn needs(task: &str, registered: &[String]) -> Vec<&'static str> {
    let mut rm = false;
    let mut detached = false;
    for words in shell_words(task) {
        let mut i = 0;
        while i < words.len() {
            let w = words[i].rsplit('/').next().unwrap_or("");
            match w {
                "setsid" | "nohup" => {
                    detached = true;
                    i += 1;
                }
                "sudo" | "env" | "command" | "exec" => i += 1,
                "timeout" => i += 2,
                "bash" | "sh" if words.get(i + 1).map(String::as_str) == Some("-c") => i += 2,
                // An operand must follow (a flag or a path): prose that merely names rm is not a command.
                "rm" | "rmdir" | "shred" | "unlink"
                    if words.get(i + 1).and_then(|n| n.chars().next()).is_some_and(|ch| ch.is_ascii_graphic()) =>
                {
                    rm = true;
                    break;
                }
                _ => break,
            }
        }
        if words.iter().any(|w| w == "-delete") && words.first().is_some_and(|w| w.ends_with("find")) {
            rm = true;
        }
    }
    let mut out = Vec::new();
    if rm {
        out.push("rm_denial_enforced");
    }
    if detached {
        out.push("launch_detached");
    }
    if registered.iter().any(|p| task.contains(p.as_str())) {
        out.push("registered_space_ops");
    }
    out
}

/// The capabilities this instruction needs that the card does not show as available for `harness`: (capability, state, source).
pub fn excluded(params: Option<&Value>, harness: &str, needed: &[&str]) -> Vec<(String, String, String)> {
    needed
        .iter()
        .filter_map(|c| {
            let (st, src) = state_of(params, harness, c);
            (st != "available").then(|| (c.to_string(), st, src))
        })
        .collect()
}

/// The pre-send warning line for a deny-prefix instruction (stdout first line), or `None` when the text has none.
pub fn warning(params: Option<&Value>, harness: &str, needed: &[&str]) -> Option<String> {
    if !needed.contains(&"rm_denial_enforced") {
        return None;
    }
    let (st, src) = state_of(params, harness, "rm_denial_enforced");
    Some(format!(
        "[relay] 발송 전 경고: 지시에 deny 접두(rm 계열)가 있다 — 서브는 그 단계와 선언 의존 단계를 보류하고 held_steps 로 올린다 · 카드 {harness}.rm_denial_enforced={st} (출처: {src})"
    ))
}

/// Lines for a campaign init/close brief: every unknown capability with the open install request id (Q15).
pub fn unknown_lines(params: Option<&Value>) -> Vec<String> {
    let req = params
        .and_then(|p| p.get("open_request"))
        .and_then(Value::as_str)
        .unwrap_or(NO_REQUEST)
        .to_string();
    let mut out = Vec::new();
    for h in HARNESSES {
        for c in CAPABILITIES {
            let (st, src) = state_of(params, h, c);
            if st == "unknown" {
                out.push(format!("{h}.{c}=unknown ({src}) · 설치 요청 {req}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(params: Value) -> Value {
        json!({"capabilities": {"extensions": [{"uri": EXT_URI, "params": params}]}})
    }

    #[test]
    fn unmeasured_is_unknown_and_measured_wins() {
        let p = derive(&Value::Null).unwrap();
        assert_eq!(p["capabilities"]["agy"]["rm_denial_enforced"]["state"], "unknown");
        assert_eq!(p["capabilities"]["codex_cli"]["rm_denial_enforced"]["state"], "unknown");
        assert_eq!(p["capabilities"]["claude_code"]["launch_detached"]["source"], NO_EVIDENCE);
        let m = json!({"open_request": "request_26121208_x", "rows": [
            {"harness": "claude_code", "capability": "rm_denial_enforced", "state": "available", "evidence": "docs/testlog/t.md"},
            {"harness": "codex_cli", "capability": "rm_denial_enforced", "state": "unavailable", "evidence": "docs/testlog/a17.md"}
        ]});
        let p = derive(&m).unwrap();
        assert_eq!(p["capabilities"]["claude_code"]["rm_denial_enforced"]["surface_source"], "measured");
        assert_eq!(p["capabilities"]["codex_cli"]["rm_denial_enforced"]["state"], "unavailable");
        let lines = unknown_lines(card_params(&card(p.clone())));
        assert!(lines.iter().all(|l| l.ends_with("request_26121208_x")));
        assert!(!lines.iter().any(|l| l.starts_with("claude_code.rm_denial_enforced")));
    }

    #[test]
    fn malformed_measurement_fails_loud() {
        let off_vocabulary = "maybe";
        for bad in [
            json!([1]),
            json!({"rows": {}}),
            json!({"rows": [{"harness": "x", "capability": "rm_denial_enforced", "state": "available", "evidence": "e"}]}),
            json!({"rows": [{"harness": "codex_cli", "capability": "rm_denial_enforced", "state": off_vocabulary, "evidence": "e"}]}),
            json!({"rows": [{"harness": "codex_cli", "capability": "rm_denial_enforced", "state": "available"}]}),
            json!({"open_request": ""}),
        ] {
            assert!(derive(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn instruction_scan_and_filter() {
        let kit = "cd /scratch/kit && tar xf a.tar && mv out ../\nsetsid bash run.sh &\nrm -rf /scratch/kit";
        assert_eq!(needs(kit, &[]), vec!["rm_denial_enforced", "launch_detached"]);
        assert_eq!(needs("bash -c 'rm -r x'", &[]), vec!["rm_denial_enforced"]);
        assert_eq!(needs("find /s -name x -delete", &[]), vec!["rm_denial_enforced"]);
        assert!(needs("모델을 정리(rm 하지 말고) 보고하라 · confirm 상태", &[]).is_empty());
        assert_eq!(needs("write to /srv/c/out", &["/srv/c".into()]), vec!["registered_space_ops"]);
        // No card: everything needed is excluded as unknown with the source "카드 없음".
        let ex = excluded(None, "codex_cli", &["rm_denial_enforced"]);
        assert_eq!(ex, vec![("rm_denial_enforced".into(), "unknown".into(), NO_CARD.into())]);
        let m = json!({"rows": [{"harness": "claude_code", "capability": "rm_denial_enforced", "state": "available", "evidence": "t"}]});
        let c = card(derive(&m).unwrap());
        assert!(excluded(card_params(&c), "claude_code", &["rm_denial_enforced"]).is_empty());
        assert_eq!(excluded(card_params(&c), "codex_cli", &["rm_denial_enforced"]).len(), 1);
        let w = warning(card_params(&c), "claude_code", &["rm_denial_enforced"]).unwrap();
        assert!(w.starts_with("[relay] 발송 전 경고") && w.contains("claude_code.rm_denial_enforced=available (출처: t)"));
        assert!(warning(None, "claude_code", &["launch_detached"]).is_none());
    }
}
