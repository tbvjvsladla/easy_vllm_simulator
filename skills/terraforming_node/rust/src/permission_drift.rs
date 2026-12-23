//! The sub's permission drift self-check (plan_26121207 cell ⑦ · G3 · Q13 · Q14).
//!
//! `harness_permission_probe.sh --permission-drift --workspace W --topology T` compares the installed (active)
//! permission files with the staging the main rendered for the active topology (`W/permission_staging/T/`).
//! Since plan_26121214 the sub's staging is the same bytes for both topologies (a branch switch is runtime, not an
//! install), so the check matches on either branch once installed. `--surface claude` is the main's own Claude-only
//! surface, staged at `W/permission_staging/main/` by `space_ledger.sh --render-main-staging` (no topology).
//! The human installs the staging; this check only reads.
//!
//! Per path:
//! * `match` — same surface.
//! * `wider` — the active file allows more than the staging (extra allow, missing deny, extra directory, another
//!   default mode). Fail-closed for that path: exit 1.
//! * `narrower` — the active file allows less (missing allow, extra deny, missing directory). A warning and an install
//!   request, not a failure.
//! * `differs` — a byte difference whose direction this check cannot order (Codex TOML/rules). Fail-closed.
//! * `not_installed` — no active file: the card keeps the capabilities unknown; an install request.
//! * `no_staging` — nothing to compare with (an older overlay): fail-closed, the check cannot vouch for the path.
//!
//! * `not_built` — the space gate hook's executable is missing (plan_26121214): its hook would answer nothing, so
//!   outside writes would fall to the static rules unjudged. Fail-closed.
//!
//! The managed settings are detected only (`detect_only: true`); they never change the exit code. The sub surface also
//! carries one `space_gate` row (plan_26121214): `match` when the executable is built and the installed managed settings
//! hold the staged hook entry, `not_installed` when the entry is missing (an install request), `not_built` (above).

use agent_runtime_support::serde_json::{json, Value};
use role_contract::repo_input::RepoInput;
use std::collections::BTreeSet;
use std::path::Path;

pub const FLAG: &str = "--permission-drift";
const MANAGED_ACTIVE: &str = "/etc/claude-code/managed-settings.json";
/// The active permission files a human installs from the staging (never placed by the render or the overlay).
const ACTIVE_SETTINGS: RepoInput = RepoInput::node_installed(".claude/settings.local.json");
const ACTIVE_CODEX_CONFIG: RepoInput = RepoInput::node_installed(".codex/config.toml");
const ACTIVE_CODEX_RULES: RepoInput = RepoInput::node_installed(".codex/rules/sub.rules");

fn set_of(v: &Value, key: &str) -> BTreeSet<String> {
    v["permissions"][key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect()
}

fn diff(a: &BTreeSet<String>, b: &BTreeSet<String>) -> Vec<String> {
    a.difference(b).cloned().collect()
}

/// Compare two Claude settings documents (`active` vs `staged`).
pub fn compare_claude(active: &Value, staged: &Value) -> Value {
    let (aa, sa) = (set_of(active, "allow"), set_of(staged, "allow"));
    let (ad, sd) = (set_of(active, "deny"), set_of(staged, "deny"));
    let (adir, sdir) = (set_of(active, "additionalDirectories"), set_of(staged, "additionalDirectories"));
    let extra_allow = diff(&aa, &sa);
    let missing_deny = diff(&sd, &ad);
    let extra_dirs = diff(&adir, &sdir);
    let mode_differs = active["permissions"]["defaultMode"] != staged["permissions"]["defaultMode"];
    let missing_allow = diff(&sa, &aa);
    let extra_deny = diff(&ad, &sd);
    let missing_dirs = diff(&sdir, &adir);
    let wider = !extra_allow.is_empty() || !missing_deny.is_empty() || !extra_dirs.is_empty() || mode_differs;
    let narrower = !missing_allow.is_empty() || !extra_deny.is_empty() || !missing_dirs.is_empty();
    // Wider anywhere wins: a path that is wider and narrower at once still allows something the staging does not.
    let verdict = if wider { "wider" } else if narrower { "narrower" } else { "match" };
    json!({
        "verdict": verdict,
        "extra_allow": extra_allow,
        "missing_deny": missing_deny,
        "extra_directories": extra_dirs,
        "default_mode_differs": mode_differs,
        "missing_allow": missing_allow,
        "extra_deny": extra_deny,
        "missing_directories": missing_dirs,
    })
}

/// The direction of a Codex config/rules difference, line by line (comments and blank lines ignored). A filesystem
/// grant line (`"<path>" = "read"|"write"`) or an `allow` rule the active file lacks makes it narrower (an install
/// is pending — a registration widened the staging); a `forbidden` rule it lacks, or a grant/allow only it has, makes
/// it wider. Any other changed line is `differs`. Byte comparison alone could not tell a pending registration from a
/// dangerous difference, so a Codex sub held every step after a rung change (R8(b), 2026-12-12).
pub fn compare_codex_lines(active: &str, staged: &str) -> Value {
    let lines = |t: &str| -> BTreeSet<String> {
        t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect()
    };
    let (a, st) = (lines(active), lines(staged));
    let grant = |l: &str| l.starts_with('"') && (l.ends_with("= \"write\"") || l.ends_with("= \"read\""));
    let rule = |l: &str, d: &str| l.starts_with("prefix_rule(") && l.contains(&format!("decision = \"{d}\""));
    let missing = diff(&st, &a);
    let extra = diff(&a, &st);
    let (mut wider, mut narrower, mut other) = (false, false, Vec::new());
    for l in &missing {
        if grant(l) || rule(l, "allow") {
            narrower = true;
        } else if rule(l, "forbidden") {
            wider = true;
        } else {
            other.push(l.clone());
        }
    }
    for l in &extra {
        if grant(l) || rule(l, "allow") {
            wider = true;
        } else if rule(l, "forbidden") {
            narrower = true;
        } else {
            other.push(l.clone());
        }
    }
    let verdict = if wider { "wider" } else if !other.is_empty() { "differs" } else if narrower { "narrower" } else { "match" };
    json!({"verdict": verdict, "missing_lines": missing, "extra_lines": extra, "other_lines": other})
}

fn read(path: &Path) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

fn json_of(bytes: &[u8]) -> Option<Value> {
    agent_runtime_support::serde_json::from_slice(bytes).ok()
}

fn row(path: &str, staged: &str, verdict: &str, detail: Value, detect_only: bool) -> Value {
    json!({"path": path, "staged": staged, "verdict": verdict, "detail": detail, "detect_only": detect_only})
}

/// The space gate executable, as its launcher runs it (`scripts/space_gate.sh` → `rust/target/release/space_gate`).
pub const SPACE_GATE_BIN: &str = "skills/terraforming_node/rust/target/release/space_gate";

/// The `PreToolUse` hook commands of a settings document.
fn hook_commands(v: &Value) -> BTreeSet<String> {
    v["hooks"]["PreToolUse"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|e| e["hooks"].as_array().into_iter().flatten().map(move |h| format!("{} {}", e["matcher"].as_str().unwrap_or(""), h["command"].as_str().unwrap_or(""))))
        .filter(|c| c.contains("space_gate"))
        .collect()
}

fn space_gate_row(workspace: &Path, managed_active: &Path, managed_staged: &Path) -> Value {
    let built = std::fs::read(workspace.join(SPACE_GATE_BIN)).is_ok_and(|b| b.starts_with(b"\x7fELF"));
    let staged = read(managed_staged).and_then(|b| json_of(&b)).map(|v| hook_commands(&v)).unwrap_or_default();
    let active = read(managed_active).and_then(|b| json_of(&b)).map(|v| hook_commands(&v)).unwrap_or_default();
    let verdict = if !built {
        "not_built"
    } else if staged.is_empty() {
        "no_staging"
    } else if staged.is_subset(&active) {
        "match"
    } else {
        "not_installed"
    };
    row(
        "space_gate",
        &managed_staged.display().to_string(),
        verdict,
        json!({"executable": SPACE_GATE_BIN, "built": built, "staged_hooks": staged, "active_hooks": active}),
        false,
    )
}

/// The drift report of `workspace` for the active `topology`, with the managed settings read from `managed_active`.
pub fn check(workspace: &Path, topology: &str, managed_active: &Path) -> Value {
    check_surfaces(workspace, topology, managed_active, true)
}

/// [`check`], with the Codex rows only when `codex` (the main's staging is Claude-only: `--surface claude`,
/// plan_26121209 R3).
pub fn check_surfaces(workspace: &Path, topology: &str, managed_active: &Path, codex: bool) -> Value {
    let staging = if codex { format!("permission_staging/{topology}") } else { "permission_staging/main".to_string() };
    let mut rows = Vec::new();
    let claude_pairs = [
        (ACTIVE_SETTINGS.rel.to_string(), ACTIVE_SETTINGS.at(workspace), format!("{staging}/settings.local.json"), false),
        (managed_active.display().to_string(), managed_active.to_path_buf(), format!("{staging}/managed-settings.json"), true),
    ];
    for (shown, active, staged_rel, detect_only) in claude_pairs {
        let staged = read(&workspace.join(&staged_rel));
        let row_v = match (read(&active), staged) {
            (_, None) => row(&shown, &staged_rel, "no_staging", Value::Null, detect_only),
            (None, Some(_)) => row(&shown, &staged_rel, "not_installed", Value::Null, detect_only),
            (Some(a), Some(s)) => match (json_of(&a), json_of(&s)) {
                (Some(av), Some(sv)) => {
                    let d = compare_claude(&av, &sv);
                    let v = d["verdict"].as_str().unwrap_or("differs").to_string();
                    row(&shown, &staged_rel, &v, d, detect_only)
                }
                _ => row(&shown, &staged_rel, "differs", json!("JSON 아님"), detect_only),
            },
        };
        rows.push(row_v);
    }
    let codex_pairs = if codex && topology == "main" {
        vec![(ACTIVE_CODEX_CONFIG, "codex/config.toml"), (RepoInput::node_installed(".codex/rules/main.rules"), "codex/rules/main.rules")]
    } else if codex {
        vec![(ACTIVE_CODEX_CONFIG, "codex/config.toml"), (ACTIVE_CODEX_RULES, "codex/rules/sub.rules")]
    } else {
        Vec::new()
    };
    for (active, staged_name) in codex_pairs {
        let staged_rel = format!("{staging}/{staged_name}");
        let active_rel = active.rel;
        let (v, detail) = match (read(&active.at(workspace)), read(&workspace.join(&staged_rel))) {
            (_, None) => ("no_staging".to_string(), Value::Null),
            (None, Some(_)) => ("not_installed".to_string(), Value::Null),
            (Some(a), Some(s)) if a == s => ("match".to_string(), Value::Null),
            (Some(a), Some(s)) => {
                let d = compare_codex_lines(&String::from_utf8_lossy(&a), &String::from_utf8_lossy(&s));
                (d["verdict"].as_str().unwrap_or("differs").to_string(), d)
            }
        };
        rows.push(row(active_rel, &staged_rel, &v, detail, false));
    }
    if codex {
        for name in ["agy-settings.local.json", "hooks.json"] {
            let active = format!(".agents/{name}");
            let staged = format!("{staging}/agy/{name}");
            let expected = read(&workspace.join(&staged)).and_then(|b| json_of(&b));
            let actual = read(&workspace.join(&active));
            let verdict = match (expected, actual) {
                (None, _) => "no_staging",
                (Some(v), _) if name == "hooks.json" && hook_commands(&json!({"hooks":v["space_gate"]})).is_empty() => "no_staging",
                (Some(v), _) if name != "hooks.json" && !v["permissions"]["deny"].is_array() => "no_staging",
                (_, None) => "not_installed",
                (Some(v), Some(bytes)) if json_of(&bytes).as_ref() == Some(&v) => "match",
                _ => "differs",
            };
            rows.push(row(&active, &staged, verdict, Value::Null, false));
        }
        if topology != "main" {
            rows.push(space_gate_row(workspace, managed_active, &workspace.join(format!("{staging}/managed-settings.json"))));
        } else if !std::fs::read(workspace.join(SPACE_GATE_BIN)).is_ok_and(|b| b.starts_with(b"\x7fELF")) {
            rows.push(row("space_gate", SPACE_GATE_BIN, "not_built", Value::Null, false));
        }
    }
    let blocking: Vec<Value> = rows
        .iter()
        .filter(|r| r["detect_only"] == false && matches!(r["verdict"].as_str(), Some("wider" | "differs" | "no_staging" | "not_built")))
        .map(|r| r["path"].clone())
        .collect();
    let request: Vec<Value> = rows
        .iter()
        .filter(|r| r["detect_only"] == false && matches!(r["verdict"].as_str(), Some("narrower" | "not_installed")))
        .map(|r| r["path"].clone())
        .collect();
    json!({
        "schema_version": 1,
        "topology": topology,
        "staging": staging,
        "surfaces": if codex { json!(["claude", "codex", "agy"]) } else { json!(["claude"]) },
        "rows": rows,
        "fail_closed_paths": blocking,
        "install_request_paths": request,
    })
}

/// `harness_permission_probe.sh --permission-drift --workspace W (--topology T | --surface claude) [--managed PATH]`.
pub fn main(args: &[String]) -> i32 {
    let mut ws = None;
    let mut topology = None;
    let mut managed = MANAGED_ACTIVE.to_string();
    let mut codex = true;
    let mut i = 0;
    while i < args.len() {
        match (args[i].as_str(), args.get(i + 1)) {
            ("--workspace", Some(v)) => ws = Some(v.clone()),
            ("--topology", Some(v)) => topology = Some(v.clone()),
            ("--managed", Some(v)) => managed = v.clone(),
            ("--surface", Some(v)) if v == "claude" || v == "all" => codex = v == "all",
            _ => {
                eprintln!("usage: harness_permission_probe.sh {FLAG} --workspace ABS --topology main|single|multi [--managed PATH] [--surface claude|all]");
                return 2;
            }
        }
        i += 2;
    }
    let usage = || eprintln!("usage: harness_permission_probe.sh {FLAG} --workspace ABS (--topology main|single|multi | --surface claude) [--managed PATH] [--surface claude|all]");
    let Some(ws) = ws else {
        usage();
        return 2;
    };
    // The sub's surfaces need the active topology; the main's Claude-only surface has none (plan_26121214).
    let t = match (topology, codex) {
        (Some(t), _) if matches!(t.as_str(), "main" | "single" | "multi") => t,
        (None, false) => "main".to_string(),
        _ => {
            usage();
            return 2;
        }
    };
    if !Path::new(&ws).is_absolute() {
        eprintln!("[permission-drift] an absolute --workspace is required");
        return 2;
    }
    let report = check_surfaces(Path::new(&ws), &t, Path::new(&managed), codex);
    println!("{}", agent_runtime_support::serde_json::to_string_pretty(&report).unwrap_or_default());
    if report["fail_closed_paths"].as_array().is_some_and(|a| !a.is_empty()) {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(allow: &[&str], deny: &[&str], dirs: &[&str]) -> Value {
        json!({"permissions": {"defaultMode": "default", "allow": allow, "deny": deny, "additionalDirectories": dirs}})
    }

    #[test]
    fn claude_direction() {
        let staged = settings(&["Bash(mv:*)"], &["Bash(rm:*)"], &["/srv/c"]);
        assert_eq!(compare_claude(&staged, &staged)["verdict"], "match");
        assert_eq!(compare_claude(&settings(&["Bash(mv:*)", "Bash(python3:*)"], &["Bash(rm:*)"], &["/srv/c"]), &staged)["verdict"], "wider");
        assert_eq!(compare_claude(&settings(&["Bash(mv:*)"], &[], &["/srv/c"]), &staged)["verdict"], "wider");
        assert_eq!(compare_claude(&settings(&[], &["Bash(rm:*)"], &[]), &staged)["verdict"], "narrower");
        let mut bypass = staged.clone();
        bypass["permissions"]["defaultMode"] = json!("bypassPermissions");
        assert_eq!(compare_claude(&bypass, &staged)["verdict"], "wider");
    }

    #[test]
    fn codex_line_direction() {
        let base = "default_permissions = \":danger-full-access\"\n\"/srv/ws/configs\" = \"write\"\n";
        let rules = "prefix_rule(pattern = [\"rm\"], decision = \"forbidden\", justification = \"x\")\n";
        // a registration added a writable root to the staging: install pending, not blocking
        let staged = format!("{base}\"/srv/new-space\" = \"write\"\n");
        assert_eq!(compare_codex_lines(base, &staged)["verdict"], "narrower");
        assert_eq!(compare_codex_lines(&staged, base)["verdict"], "wider");
        // a forbidden rule the active file lacks is wider; an added allow rule is narrower
        let more_forbid = format!("{rules}prefix_rule(pattern = [\"python3\"], decision = \"forbidden\", justification = \"y\")\n");
        assert_eq!(compare_codex_lines(rules, &more_forbid)["verdict"], "wider");
        let more_allow = format!("{rules}prefix_rule(pattern = [\"bash\", \"x.sh\"], decision = \"allow\", justification = \"z\")\n");
        assert_eq!(compare_codex_lines(rules, &more_allow)["verdict"], "narrower");
        // any other changed line is differs; comments do not count
        assert_eq!(compare_codex_lines(base, "default_permissions = \":workspace\"\n\"/srv/ws/configs\" = \"write\"\n")["verdict"], "differs");
        assert_eq!(compare_codex_lines(&format!("# note\n{base}"), base)["verdict"], "match");
    }

    #[test]
    fn report_paths_and_exit_classes() {
        let d = std::env::temp_dir().join(format!("perm-drift-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let st = d.join("permission_staging/single");
        std::fs::create_dir_all(st.join("codex/rules")).unwrap();
        std::fs::create_dir_all(ACTIVE_CODEX_RULES.at(&d).parent().unwrap()).unwrap();
        let staged = settings(&["Bash(mv:*)"], &["Bash(rm:*)"], &[]);
        let mut staged_managed = staged.clone();
        staged_managed["hooks"] = json!({"PreToolUse": [{"matcher": "Edit|Write|MultiEdit|NotebookEdit|Bash", "hooks": [{"type": "command", "command": "/w/skills/terraforming_node/scripts/space_gate.sh --workspace /w"}]}]});
        std::fs::write(st.join("settings.local.json"), staged.to_string()).unwrap();
        std::fs::write(st.join("managed-settings.json"), staged_managed.to_string()).unwrap();
        std::fs::write(st.join("codex/config.toml"), "a = 1\n").unwrap();
        std::fs::write(st.join("codex/rules/sub.rules"), "r\n").unwrap();
        std::fs::create_dir_all(st.join("agy")).unwrap();
        std::fs::create_dir_all(d.join(".agents")).unwrap();
        std::fs::create_dir_all(d.join(".claude")).unwrap();
        let hooks = json!({"space_gate":staged_managed["hooks"]}).to_string();
        std::fs::write(st.join("agy/hooks.json"), &hooks).unwrap();
        std::fs::write(st.join("agy/agy-settings.local.json"), staged.to_string()).unwrap();
        let managed = d.join("managed.json");
        let gate_row = |r: &Value| r["rows"].as_array().unwrap().iter().find(|x| x["path"] == "space_gate").unwrap()["verdict"].clone();
        // The space gate is not built: fail-closed (its hook would answer nothing · plan_26121214).
        let r = check(&d, "single", &managed);
        assert_eq!(gate_row(&r), "not_built");
        assert_eq!(r["fail_closed_paths"], json!(["space_gate"]));
        let bin = d.join(SPACE_GATE_BIN);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, b"\x7fELF-fixture").unwrap();
        // Nothing installed: requests, no fail-closed path.
        let r = check(&d, "single", &managed);
        assert!(r["fail_closed_paths"].as_array().unwrap().is_empty());
        assert_eq!(r["install_request_paths"].as_array().unwrap().len(), 6);
        std::fs::write(d.join(".agents/hooks.json"), "{}").unwrap();
        assert_eq!(check(&d,"single",&managed)["fail_closed_paths"],json!([".agents/hooks.json"]));
        std::fs::write(d.join(".agents/hooks.json"), hooks).unwrap();
        std::fs::write(d.join(".agents/agy-settings.local.json"), staged.to_string()).unwrap();
        assert_eq!(check(&d,"single",&managed)["install_request_paths"].as_array().unwrap().len(), 4);
        assert_eq!(gate_row(&r), "not_installed");
        // The installed managed settings hold the staged hook entry: match.
        std::fs::write(&managed, staged_managed.to_string()).unwrap();
        assert_eq!(gate_row(&check(&d, "single", &managed)), "match");
        std::fs::remove_file(&managed).unwrap();
        // Wider Claude settings and a differing Codex config fail closed; managed drift is detect-only.
        std::fs::write(ACTIVE_SETTINGS.at(&d), settings(&["Bash(mv:*)", "Bash(bash:*)"], &["Bash(rm:*)"], &[]).to_string()).unwrap();
        std::fs::write(ACTIVE_CODEX_CONFIG.at(&d), "a = 2\n").unwrap();
        std::fs::write(ACTIVE_CODEX_RULES.at(&d), "r\n").unwrap();
        std::fs::write(&managed, settings(&["Bash(bash:*)"], &[], &[]).to_string()).unwrap();
        let r = check(&d, "single", &managed);
        let fc: Vec<&str> = r["fail_closed_paths"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(fc, vec![ACTIVE_SETTINGS.rel, ACTIVE_CODEX_CONFIG.rel]);
        let managed_row = r["rows"].as_array().unwrap().iter().find(|x| x["detect_only"] == true).unwrap();
        assert_eq!(managed_row["verdict"], "wider");
        // The other topology's staging is not this check's business: an absent staging is no_staging (fail-closed).
        let m = check(&d, "multi", &managed);
        assert!(m["fail_closed_paths"].as_array().unwrap().len() >= 2);
        // The main's Claude-only surface (plan_26121209 R3): no Codex rows, and its staging is `main/` (no topology).
        std::fs::remove_dir_all(st.join("codex")).unwrap();
        std::fs::rename(&st, d.join("permission_staging/main")).unwrap();
        std::fs::write(ACTIVE_SETTINGS.at(&d), staged.to_string()).unwrap();
        let c = check_surfaces(&d, "main", &managed, false);
        assert_eq!(c["rows"].as_array().unwrap().len(), 2);
        assert!(c["fail_closed_paths"].as_array().unwrap().is_empty());
        let ws = d.display().to_string();
        assert_eq!(main(&["--workspace".into(), ws.clone(), "--surface".into(), "claude".into(), "--managed".into(), managed.display().to_string()]), 0);
        assert_eq!(main(&["--workspace".into(), ws, "--surface".into(), "all".into()]), 2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
