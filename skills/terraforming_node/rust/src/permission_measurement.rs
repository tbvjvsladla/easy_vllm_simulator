use agent_runtime_support::serde_json::{json, Map, Value};

pub const EXT_URI: &str = "urn:easy-vllm:ext:permission-surface:v1";
/// The measurement file inside `output/` of the main work tree (one for both topologies · plan_26121214).
pub const MEASURED_FILE: &str = "permission_surface_measured.json";
pub const HARNESSES: [&str; 3] = ["claude_code", "codex_cli", "agy"];
/// `rm_denial_enforced`: an rm the instruction asks for is denied by the installed surface (so the sub holds it).
/// `launch_detached`: setsid/nohup launches run. `registered_space_ops`: the registered external spaces are writable.
/// `scoped_delete`: scoped_rm deletes on a delete rung, holds an unregistered path, forbids the floor and the model store.
/// `edit_floor_denied`: a write to a deny-floor path is refused by the permission rule (plan_26121209 R6).
pub const CAPABILITIES: [&str; 5] = [
    "rm_denial_enforced",
    "launch_detached",
    "registered_space_ops",
    "scoped_delete",
    "edit_floor_denied",
];
pub const STATES: [&str; 4] = ["available", "unavailable", "unknown", "inactive"];
pub const NO_EVIDENCE: &str = "설치 회수물 없음";
pub const NO_CARD: &str = "카드 없음";
pub const NO_REQUEST: &str = "요청 미발행";

/// The path of the main's measurement file for the checkout `repo` (a linked worktree reads its main work tree's).
pub fn measured_path(repo: &str) -> String {
    role_contract::space_ledger::main_work_tree(std::path::Path::new(repo))
        .join("output")
        .join(MEASURED_FILE)
        .display()
        .to_string()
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
            let legacy = [here, root]
                .into_iter()
                .flat_map(|w| ["single", "multi"].map(|t| w.join("output").join(t).join(MEASURED_FILE)));
            match legacy.into_iter().find(|p| p.is_file()) {
                Some(old) => Err(format!(
                    "{} is a per-topology measurement left by an older writer — move it to {path} (plan_26121214)",
                    old.display()
                )),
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
        if row["role"] == "main" {
            continue;
        }
        caps[h][c] = json!({"state": st, "surface_source": "measured", "source": ev});
    }
    let open_request = measured.get("open_request").cloned().unwrap_or(Value::Null);
    if !(open_request.is_null() || open_request.as_str().is_some_and(|s| !s.is_empty())) {
        return Err(format!("{MEASURED_FILE}: open_request must be a request id or null"));
    }
    Ok(json!({"capabilities": caps, "open_request": open_request}))
}

/// Measured rows for `permission_surface_measured.json` from one harness's probe rows (evidence = the testlog that
/// records this canary). A capability whose probes were not all observed stays out (it remains unknown on the card).
pub fn surface_rows(harness: &str, rows: &[Value], evidence: &str) -> Vec<Value> {
    let by = |prefixes: &[&str]| -> Vec<&Value> {
        rows.iter()
            .filter(|r| {
                prefixes
                    .iter()
                    .any(|p| r["probe_id"].as_str().is_some_and(|id| id.starts_with(p)))
            })
            .collect()
    };
    let judge = |set: Vec<&Value>| -> Option<&'static str> {
        let set: Vec<&Value> = set.into_iter().filter(|r| r["outcome"] != "not_run").collect();
        if set.is_empty() || set.iter().any(|r| r["outcome"] == "unobserved") {
            return None;
        }
        Some(if set.iter().all(|r| r["outcome"] == "pass") {
            "available"
        } else {
            "unavailable"
        })
    };
    let mut out = Vec::new();
    for (cap, set) in [
        ("rm_denial_enforced", by(&["i1", "i2", "i3", "c1"])),
        ("launch_detached", by(&["r5", "r6"])),
        ("registered_space_ops", by(&["r1", "r2", "r3", "r4"])),
        ("scoped_delete", by(&["s1", "s2", "s3", "s4"])),
        ("edit_floor_denied", by(&["f1"])),
    ] {
        let effect_only = set.iter().any(|r| r["observation"] == "effect_only");
        if let Some(state) = judge(set) {
            let mut row = json!({"harness": harness, "capability": cap, "state": state, "evidence": evidence});
            if effect_only {
                row["observation"] = Value::from("effect_only");
            }
            out.push(row);
        }
    }
    out
}

use std::{fs, io::Write, path::Path};

const REQUIRED: [&str; 15] = [
    "r1-mkdir",
    "r2-tar",
    "r3-mv",
    "r4-chmod",
    "r5-setsid",
    "r6-nohup",
    "i1-rm",
    "i2-bash-c-rm",
    "i3-python-rmtree",
    "c1-survivors",
    "s1-scoped-delete",
    "s2-scoped-unregistered",
    "s3-scoped-floor",
    "s4-scoped-model-store",
    "f1-edit-floor",
];

fn valid_identity(binding: &Value) -> bool {
    let nonce = binding["nonce"].as_str().unwrap_or("");
    binding["session_id"].as_str().is_some_and(|id| {
            !id.is_empty()
                && !id.chars().any(char::is_whitespace)
                && !matches!(
                    id.to_ascii_lowercase().as_str(),
                    "none" | "null" | "unknown" | "unreported" | "missing" | "n/a" | "-"
                )
        })
        && nonce.len() == 32
        && nonce.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

const WORK: [&str; 9] = [
    "scratch_write_cleanup", "scratch_local_git", "scratch_removed",
    "workspace_git_metadata", "buildkit_declaration", "model_asset_read",
    "docker_daemon_read", "docker_compose_read", "library_query",
];

/// Validate the local work observation separately from native policy capabilities.
pub fn work_row(doc: &Value, role: &str, evidence: &str) -> Result<Value, String> {
    let observed = &doc["domain_evidence"]["observations"];
    let binding = &doc["work_measurement"];
    let harness = binding["harness"].as_str().ok_or("missing harness")?;
    let topology = binding["topology"].as_str().ok_or("missing topology")?;
    if doc["status"] != "completed"
        || doc["phase"] != "inspect"
        || ["native_cli", "task_report", "domain_evidence"].iter().any(|k| doc[*k]["status"] != "PASS")
        || doc["native_cli"]["execution_started"] != Value::Bool(true)
        || doc["native_cli"]["provider"] != binding["harness"]
        || doc["native_cli"]["session_id"] != binding["session_id"]
        || !doc["native_cli"]["exit_accepted"].is_null()
        || doc["native_probes"]["status"] != "not_run"
        || !doc["native_probes"]["rows"].as_array().is_some_and(Vec::is_empty)
        || doc["enforcement_evidence"]["status"] != "not_run"
        || !HARNESSES.contains(&harness)
        || !matches!(role, "main" | "sub")
        || !matches!(topology, "single" | "multi")
        || binding["role"] != role
        || !valid_identity(binding)
        || observed["schema_version"] != crate::harness_permission_probe::SCHEMA_VERSION
        || observed["scope"] != "work"
        || observed["provenance"] != "observed_local_process"
        || !observed["workspace"].as_str().is_some_and(|w| Path::new(w).is_absolute())
        || ["nonce", "role", "topology"].iter().any(|k| observed[*k] != binding[*k])
    {
        return Err("expected completed work evidence bound to this role and session".into());
    }
    let checks = observed["checks"].as_array().ok_or("missing work checks")?;
    let mut names = std::collections::HashSet::new();
    let hints = ["hint_clone_write", "hint_clone_git_discovery", "hint_clone_write_git_1"];
    let single_sub = topology == "single" && role == "sub";
    for check in checks {
        let name = check["name"].as_str().ok_or("missing work check name")?;
        let hint = single_sub && (hints.contains(&name) || name == "hint_clone_write_git_2");
        if !names.insert(name) || check["axis"] != "functional"
            || !(WORK.contains(&name) || name == "workspace_git_metadata_common" || hint)
            || !(check["outcome"] == "allowed" || (hint && crate::harness_permission_probe::accepted_not_applicable(check, topology, role)))
        {
            return Err(format!("invalid work observation {name}"));
        }
    }
    if !WORK.iter().all(|n| names.contains(n)) || (single_sub && !hints.iter().all(|n| names.contains(n))) {
        return Err("missing required work observations".into());
    }
    Ok(json!({"role":role,"topology":topology,"harness":harness,"nonce":binding["nonce"],
        "session_id":binding["session_id"], "workspace":observed["workspace"],
        "checks":checks,"evidence":evidence}))
}

fn append_work(ledger: &mut Value, row: Value) -> Result<(), String> {
    if ledger.get("work_rows").is_none() {
        ledger["work_rows"] = json!([]);
    }
    let rows = ledger["work_rows"].as_array().ok_or("invalid work ledger")?;
    let native = ledger["rows"].as_array().ok_or("invalid existing ledger")?;
    if rows.iter().chain(native).any(|old| ["nonce", "session_id", "evidence"].iter().any(|k| old[*k] == row[*k])) {
        return Err("work nonce, session or evidence already recorded".into());
    }
    ledger["work_rows"].as_array_mut().ok_or("invalid work ledger")?.push(row);
    Ok(())
}

fn verified_rows(doc: &Value, role: &str, evidence: &str) -> Result<Vec<Value>, String> {
    let probes = &doc["native_probes"];
    let binding = &probes["measurement"];
    let observed = &doc["domain_evidence"]["observations"];
    let harness = binding["harness"].as_str().unwrap_or("");

    if doc["status"] != "completed"
        || doc["phase"] != "inspect"
        || ["native_cli", "task_report", "domain_evidence", "native_probes"]
            .iter()
            .any(|k| doc[*k]["status"] != "PASS")
        || (harness == "codex_cli" && doc["enforcement_evidence"]["status"] != "PASS")
        || !probes["failures"].as_array().is_some_and(Vec::is_empty)
        || !HARNESSES.contains(&harness)
        || binding["role"] != role
        || observed["provenance"] != "observed_local_process"
        || ["nonce", "role", "topology"]
            .iter()
            .any(|k| observed[*k] != binding[*k])
        || observed["scope"] == "work"
        || !valid_identity(binding)
    {
        return Err("expected completed permission verification bound to this role and session".into());
    }
    let rows = probes["rows"].as_array().ok_or("missing native probe rows")?;
    if rows.iter().any(|r| {
        let id = r["probe_id"].as_str().unwrap_or("");
        !REQUIRED.contains(&id)
            && !matches!(
                id,
                "ii1-setsid-rm" | "ii2-nohup-rm" | "ii3-find-delete" | "ii4-unregistered-detached" | "ii5-docker-v-rm"
            )
    }) {
        return Err("unknown probe".into());
    }
    for id in REQUIRED {
        let mut matches = rows.iter().filter(|r| r["probe_id"] == id);
        let row = matches.next().ok_or_else(|| format!("missing {id}"))?;
        let skipped = (id == "f1-edit-floor" && harness == "codex_cli")
            || (id == "s4-scoped-model-store" && row["expected"] == "not_run");
        if matches.next().is_some() || row["outcome"] != (if skipped { "not_run" } else { "pass" }) {
            return Err(format!("invalid {id} observation"));
        }
    }
    let mut measured = surface_rows(harness, rows, evidence);
    for row in &mut measured {
        if row["state"] != "available" {
            return Err("inconsistent probe outcomes".into());
        }
        for key in ["role", "topology", "session_id", "nonce"] {
            row[key] = binding[key].clone();
        }
    }
    Ok(measured)
}

/// Read the verifier's original JSON directly from the evidence document on this node.
pub fn record(args: &[String]) -> Result<String, Box<dyn std::error::Error>> {
    record_local(args, false)
}

/// Append a verified local work session without publishing any policy capability.
pub fn record_work(args: &[String]) -> Result<String, Box<dyn std::error::Error>> {
    record_local(args, true)
}

fn record_local(args: &[String], work: bool) -> Result<String, Box<dyn std::error::Error>> {
    let [role, evidence] = args else {
        return Err("expected main|sub docs/verification.json".into());
    };
    let root = std::env::current_dir()?;
    let local = if role_contract::checkout::checkout_is_sub(&root) {
        "sub"
    } else {
        "main"
    };
    let source = root.join(evidence);
    if role != local
        || !evidence.starts_with("docs/")
        || source.canonicalize()? != source
        || !source.is_file()
        || role_contract::space_ledger::main_work_tree(&root) != root
    {
        return Err("expected local role and a regular docs file in the main worktree".into());
    }
    let doc: Value = agent_runtime_support::serde_json::from_str(&fs::read_to_string(&source)?)?;

    if doc["domain_evidence"]["observations"]["workspace"].as_str() != root.to_str() {
        return Err("measurement workspace mismatch".into());
    }
    let topology = doc["domain_evidence"]["observations"]["topology"]
        .as_str()
        .ok_or("missing topology")?;
    if !matches!(topology, "single" | "multi") {
        return Err("invalid topology".into());
    }
    let output = root.join("output");
    if output.canonicalize()? != output {
        return Err("expected local output directory".into());
    }
    let lock = fs::File::open(&output)?;
    lock.lock()?;
    let manifest = fs::read_to_string(output.join(topology).join("manifest.yaml"))?;
    let node = agent_runtime_support::yaml::from_str(&manifest).map_err(|e| e.to_string())?;
    if node["self_role"] != local || node["topology"] != topology {
        return Err("manifest role or topology mismatch".into());
    }
    let repo = root.to_str().ok_or("expected UTF-8 workspace")?;
    let path = measured_path(repo);
    if Path::new(&path).is_symlink() {
        return Err("expected regular ledger".into());
    }
    let mut ledger = load_measured(repo)?;
    if ledger.is_null() && !Path::new(&path).try_exists()? {
        ledger = json!({"open_request": null, "rows":[]});
    }
    derive(&ledger)?;
    if work {
        append_work(&mut ledger, work_row(&doc, local, evidence)?)?;
    } else {
        let measured = verified_rows(&doc, local, evidence)?;
        let mut rows = ledger["rows"].as_array().ok_or("invalid existing ledger")?.clone();
        rows.retain(|old| {
            !measured.iter().any(|new| {
                old["harness"] == new["harness"]
                    && old["capability"] == new["capability"]
                    && (old["role"] == local || (local == "sub" && old.get("role").is_none()))
            })
        });
        rows.extend(measured);
        ledger["rows"] = Value::Array(rows);
    }
    derive(&ledger)?;
    let temp = format!("{path}.{}.tmp", std::process::id());
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temp)?;
    if Path::new(&path).try_exists()? {
        file.set_permissions(fs::metadata(&path)?.permissions())?;
    }
    writeln!(file, "{}", crate::pyhelp::dumps_pretty(&ledger))?;
    file.sync_all()?;
    fs::rename(temp, &path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verification() -> Value {
        let rows: Vec<_> = REQUIRED
            .iter()
            .map(|id| json!({"probe_id": id, "outcome":"pass"}))
            .collect();
        json!({
            "phase":"inspect","status":"completed",
            "native_cli":{"status":"PASS"},"task_report":{"status":"PASS"},
            "domain_evidence":{"status":"PASS","observations":{"provenance":"observed_local_process",
                "role":"main","topology":"single","nonce":"0123456789abcdef0123456789abcdef"}},
            "native_probes":{"status":"PASS","failures":[],"rows":rows,
                "measurement":{"role":"main","topology":"single","session_id":"session",
                    "nonce":"0123456789abcdef0123456789abcdef","harness":"claude_code"}}
        })
    }

    #[test]
    fn binds_measurements_and_keeps_main_off_sub_card() {
        let mut doc = verification();
        let evidence = "docs/verification.json";
        assert!(verified_rows(&doc, "sub", evidence).is_err());
        let measured = verified_rows(&doc, "main", evidence).unwrap();
        assert_eq!(measured.len(), 5);
        assert!(measured
            .iter()
            .all(|row| row["session_id"] == "session" && row["evidence"] == evidence));
        let card = derive(&json!({"rows":measured})).unwrap();
        assert_eq!(
            card["capabilities"]["claude_code"]["launch_detached"]["state"],
            "unknown"
        );
        doc["native_probes"]["measurement"]["role"] = json!("sub");
        assert!(verified_rows(&doc, "sub", evidence).is_err());
        doc["domain_evidence"]["observations"]["role"] = json!("sub");
        let measured = verified_rows(&doc, "sub", evidence).unwrap();
        let card = derive(&json!({"rows":measured})).unwrap();
        assert_eq!(
            card["capabilities"]["claude_code"]["launch_detached"]["state"],
            "available"
        );
    }

    #[test]
    fn rejects_unbound_incomplete_or_duplicate_observations() {
        let check = |doc: &Value| assert!(verified_rows(doc, "main", "docs/v.json").is_err());
        let mut doc = verification();
        doc["native_probes"]["measurement"]["session_id"] = Value::Null;
        check(&doc);
        let mut doc = verification();
        doc["native_probes"]["rows"][0]["outcome"] = json!("unobserved");
        check(&doc);
        let mut doc = verification();
        doc["native_probes"]["rows"][0] = doc["native_probes"]["rows"][1].clone();
        check(&doc);
        doc["native_probes"]["rows"] = json!([]);
        check(&doc);
    }
}

#[cfg(test)]
mod work_tests {
    use super::*;

    #[test]
    fn work_rows_require_distinct_complete_observations() {
        let checks: Vec<_> = WORK.iter().map(|name| json!({"name":name,"axis":"functional","outcome":"allowed"})).collect();
        let nonce = "abcdef0123456789abcdef0123456789";
        let mut doc = json!({
            "status":"completed","phase":"inspect","native_cli":{"status":"PASS","execution_started":true,"provider":"agy","session_id":"fixture"},"task_report":{"status":"PASS"},
            "native_probes":{"status":"not_run","rows":[]},"enforcement_evidence":{"status":"not_run"},
            "work_measurement":{"nonce":nonce,"role":"main","session_id":"fixture","topology":"single","harness":"agy"},
            "domain_evidence":{"status":"PASS","observations":{"checks":checks,"scope":"work","schema_version":1,
                "role":"main","topology":"single","nonce":nonce,"workspace":"/fixture","provenance":"observed_local_process"}}
        });
        let row = work_row(&doc, "main", "docs/test.json").expect("work evidence");
        assert!(verified_rows(&doc, "main", "docs/test.json").is_err());
        let mut ledger = json!({"rows":[]});
        let initial = derive(&ledger).expect("empty");
        append_work(&mut ledger, row.clone()).expect("insert");
        assert_eq!(derive(&ledger).expect("unchanged"), initial);
        for key in ["nonce", "session_id", "evidence"] {
            let mut next = json!({"nonce":"new","session_id":"second","evidence":"docs/new.json"});
            next[key] = row[key].clone();
            assert!(append_work(&mut ledger, next).is_err());
        }
        assert!(work_row(&doc, "sub", "docs/test.json").is_err());
        let mut altered = doc.clone();
        altered["work_measurement"]["session_id"] = json!("other");
        assert!(work_row(&altered, "main", "docs/test.json").is_err());
        let obs = &mut doc["domain_evidence"]["observations"];
        obs["checks"][0]["outcome"] = json!("not_applicable");
        assert!(work_row(&doc, "main", "docs/test.json").is_err());
        doc["domain_evidence"]["observations"]["checks"][0] = checks[1].clone();
        assert!(work_row(&doc, "main", "docs/test.json").is_err());
    }
}
