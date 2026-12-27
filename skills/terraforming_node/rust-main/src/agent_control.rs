//! Port of `agent_control.py` — the terraforming_node-owned, provider-neutral agent-control orchestrator.
//!
//! Reads a request JSON conforming to `schemas/agent-control-request.schema.json`, dispatches it via
//! `ProviderRegistry` to the `ProviderAdapter` named by `provider` (v1 `provider_claude_code`,
//! v2 `provider_codex_cli`, v2 `provider_agy`), and prints the stable
//! sorted, indented result JSON conforming to `schemas/agent-control-result.schema.json`, exiting with
//! `result["exit_code"]`. This module stays provider-neutral: it never builds a provider CLI command line (the
//! self-test checks that boundary against this file's source).
//!
//! Provider result codes follow `rules/codes.tsv`:
//!     0   completed              reason_codes == []
//!     2   invalid_request        REQUEST_SCHEMA_INVALID
//!     4   execution_failed       NONZERO_EXIT | IS_ERROR | PERMISSION_DENIED
//!     5   malformed_output       MALFORMED_JSON
//!     124 timeout                TIMEOUT
//!
//! The `pub fn` API below is what relay and bootstrap_canary call in-process (the Python `_agent_control.<name>`).

pub mod process;

mod selftest;

use crate::argp::{self, flag, store, Outcome, Spec, HELP};
use crate::raise::Raised;
use crate::sysexit::{Exit, Res};
use agent_runtime_support::serde_json::Value;
use crate::pyhelp;
use crate::pyhelp::{dict, get, has, int, py_eq, py_in, repr, s, set, str_of};
use std::path::{Path, PathBuf};

pub const SCHEMA_VERSION_DEFAULT: i64 = 1;
pub const KNOWN_INTENTS: &[&str] = &["delegate", "probe", "bootstrap_canary"];
pub const KNOWN_PROVIDERS: &[&str] = crate::provider::ProviderRegistry::NAMES;
pub const EXIT_INVALID_REQUEST: i64 = 2;
pub const EXIT_EXECUTION_FAILED: i64 = 4;
pub const EXIT_MALFORMED_OUTPUT: i64 = 5;
pub const EXIT_TIMEOUT: i64 = 124;

fn owner() -> PathBuf {
    crate::owner::owner_path("agent_control.sh")
}

/// `REPO_ROOT` (`Path(__file__).resolve().parents[4]`).
pub fn repo_root() -> PathBuf {
    owner()
        .ancestors()
        .nth(4)
        .map(Path::to_path_buf)
        .unwrap_or_default()
}
/// `RUNTIME_DIR` (the scripts directory).
pub fn runtime_dir() -> PathBuf {
    owner().parent().map(Path::to_path_buf).unwrap_or_default()
}
pub fn request_schema_path() -> PathBuf {
    repo_root().join("schemas/agent-control-request.schema.json")
}
pub fn result_schema_path() -> PathBuf {
    repo_root().join("schemas/agent-control-result.schema.json")
}

fn provisioned_config_path(role: &str) -> Option<PathBuf> {
    match role {
        "main" => Some(repo_root().join(".codex").join("config.toml")),
        "sub" => Some(
            runtime_dir()
                .parent()?
                .join("sub_node")
                .join("codex.config.template.toml"),
        ),
        _ => None,
    }
}

/// `PROVISIONED_CODEX_CONFIG[role]` as the f-string shows it.
pub fn provisioned_codex_config(role: &str) -> String {
    provisioned_config_path(role)
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

/// The top-level string value of `key` in a TOML document (`tomllib.load(fh).get(key)`); `None` when absent, not a
/// basic/literal string, or the document is unreadable. (Only the root table is consulted, as the original.)
fn toml_root_string(text: &str, key: &str) -> Option<String> {
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            break;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (k, v) = line.split_once('=')?;
        let k = k.trim().trim_matches('"');
        if k != key {
            continue;
        }
        let v = v.trim();
        if let Some(rest) = v.strip_prefix('"') {
            let mut out = String::new();
            let mut it = rest.chars();
            while let Some(c) = it.next() {
                match c {
                    '"' => return Some(out),
                    '\\' => match it.next()? {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        _ => return None,
                    },
                    c => out.push(c),
                }
            }
            return None;
        }
        if let Some(rest) = v.strip_prefix('\'') {
            return rest.split_once('\'').map(|(a, _)| a.to_string());
        }
        return None;
    }
    None
}

/// `provisioned_permission_profile(role)`: the installed Codex `default_permissions`, `None` when unreadable.
pub fn provisioned_permission_profile(role: &str) -> Option<String> {
    let path = provisioned_config_path(role)?;
    let text = std::fs::read_to_string(path).ok()?;
    toml_root_string(&text, "default_permissions").filter(|v| !v.is_empty())
}

/// `_load_schema(path)`; `Err` = the exception line the original lets escape.
pub fn load_schema(path: &Path) -> Result<Value, String> {
    let shown = path.display().to_string();
    let bytes = std::fs::read(path).map_err(|e| crate::pathfmt::os_error(&e, &shown))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| "UnicodeDecodeError: 'utf-8' codec can't decode".to_string())?;
    crate::pyhelp::load_wire(&text).map_err(|e| format!("json.decoder.JSONDecodeError: {e}"))
}

fn schema_or_raise(path: &Path) -> Res<Value> {
    load_schema(path).map_err(|m| Exit::Code(crate::raise::exit(&Raised(m))))
}

fn type_matches(instance: &Value, t: &str) -> bool {
    match (instance, t) {
        (Value::Object(_), "object") => true,
        (Value::Array(_), "array") => true,
        (Value::String(_), "string") => true,
        (_, "integer") => pyhelp::is_plain_int(Some(instance)),
        (_, "number") => instance.is_number(),
        (Value::Bool(_), "boolean") => true,
        (Value::Null, "null") => true,
        _ => false,
    }
}

use pyhelp::number_lt as lt;

/// `_schema_violations(instance, schema, path)`: the Draft-07 subset validator of the original.
pub fn schema_violations(instance: &Value, schema: &Value, path: &str) -> Vec<String> {
    let mut out = vec![];
    if let Some(Value::Array(branches)) = get(schema, "oneOf") {
        let matches = branches
            .iter()
            .filter(|b| schema_violations(instance, b, path).is_empty())
            .count();
        if matches != 1 {
            out.push(format!(
                "{path}: expected exactly one oneOf branch, matched {matches}"
            ));
        }
    }
    if let Some(t) = get(schema, "type") {
        let allowed: Vec<Value> = match t {
            Value::Array(l) => l.clone(),
            other => vec![other.clone()],
        };
        if !allowed
            .iter()
            .any(|a| matches!(a, Value::String(x) if type_matches(instance, &x.to_string())))
        {
            out.push(format!(
                "{path}: expected type {}, got {} ({})",
                repr(&Value::Array(allowed)),
                pyhelp::type_name(instance),
                repr(instance)
            ));
            return out;
        }
    }
    if let Some(Value::Array(e)) = get(schema, "enum") {
        if !py_in(instance, e) {
            out.push(format!(
                "{path}: {} not in enum {}",
                repr(instance),
                repr(&Value::Array(e.clone()))
            ));
        }
    }
    if let Some(c) = get(schema, "const") {
        if !py_eq(instance, c) {
            out.push(format!(
                "{path}: expected const {}, got {}",
                repr(c),
                repr(instance)
            ));
        }
    }
    if let (Value::String(t), Some(m)) = (instance, get(schema, "minLength")) {
        if lt(&int(t.len() as i64), m) {
            out.push(format!(
                "{path}: length {} below minLength {}",
                t.len(),
                str_of(m)
            ));
        }
    }
    if instance.is_number() {
        if let Some(m) = get(schema, "minimum") {
            if lt(instance, m) {
                out.push(format!(
                    "{path}: {} below minimum {}",
                    repr(instance),
                    str_of(m)
                ));
            }
        }
        if let Some(m) = get(schema, "maximum") {
            if lt(m, instance) {
                out.push(format!(
                    "{path}: {} above maximum {}",
                    repr(instance),
                    str_of(m)
                ));
            }
        }
    }
    if let Value::Array(items) = instance {
        if let Some(sub) = get(schema, "items") {
            for (i, item) in items.iter().enumerate() {
                out.extend(schema_violations(item, sub, &format!("{path}[{i}]")));
            }
        }
        if let Some(m) = get(schema, "minItems") {
            if lt(&int(items.len() as i64), m) {
                out.push(format!(
                    "{path}: {} items below minItems {}",
                    items.len(),
                    str_of(m)
                ));
            }
        }
        if let Some(m) = get(schema, "maxItems") {
            if lt(m, &int(items.len() as i64)) {
                out.push(format!(
                    "{path}: {} items above maxItems {}",
                    items.len(),
                    str_of(m)
                ));
            }
        }
        if matches!(get(schema, "uniqueItems"), Some(Value::Bool(true))) {
            let mut seen = std::collections::HashSet::new();
            for it in items {
                seen.insert(pyhelp::dumps_sorted_ascii(it));
            }
            if seen.len() != items.len() {
                out.push(format!("{path}: duplicate items forbidden"));
            }
        }
    }
    if let Value::Object(inst) = instance {
        let props = get(schema, "properties")
            .cloned()
            .unwrap_or_else(|| dict(vec![]));
        if let Some(Value::Array(req)) = get(schema, "required") {
            for k in req {
                let k = str_of(k);
                if !inst.contains_key(&k) {
                    out.push(format!("{path}.{k}: missing required property"));
                }
            }
        }
        if matches!(
            get(schema, "additionalProperties"),
            Some(Value::Bool(false))
        ) {
            for (k, _) in inst.iter() {
                let k = k.to_string();
                if !has(&props, &k) {
                    out.push(format!(
                        "{path}.{k}: unknown property (additionalProperties: false)"
                    ));
                }
            }
        }
        if let Value::Object(p) = props {
            for (k, sub) in p.iter() {
                let k = k.to_string();
                if let Some(v) = inst.get(&k) {
                    out.extend(schema_violations(v, sub, &format!("{path}.{k}")));
                }
            }
        }
    }
    out
}

fn text_at(v: &Value, key: &str) -> Option<String> {
    match get(v, key) {
        Some(Value::String(t)) if !t.is_empty() => Some(t.to_string()),
        _ => None,
    }
}

/// `_request_contract_violations(request)`: the provider-neutral cross-field target contract.
fn request_contract_violations(request: &Value) -> Vec<String> {
    let target = get(request, "target").cloned().unwrap_or(Value::Null);
    let role = get(&target, "role").map(str_of).unwrap_or_default();
    let transport = get(&target, "transport").map(str_of).unwrap_or_default();
    let mut out = vec![];
    if let Some(Value::Array(patterns)) = get(request, "allowed_commands") {
        let execute = matches!(get(request, "capabilities"), Some(Value::Array(c)) if c.iter().any(|x| str_of(x) == "execute"));
        if !execute {
            out.push("$.allowed_commands: requires execute in capabilities".into());
        }
        // each entry becomes one `Bash(<pattern>)` rule in a comma-joined tool list: a delimiter inside it would add a rule
        for (i, p) in patterns.iter().enumerate() {
            if str_of(p)
                .chars()
                .any(|c| matches!(c, '(' | ')' | ',') || c.is_control())
            {
                out.push(format!("$.allowed_commands[{i}]: parentheses, commas and control characters are not allowed"));
            }
        }
    }
    if !matches!(
        (role.as_str(), transport.as_str()),
        ("main", "local") | ("sub", "ssh")
    ) {
        out.push("$.target: role/transport mismatch".into());
    }
    let work_dir = text_at(&target, "work_dir");
    if work_dir.is_none() {
        out.push("$.target.work_dir: required".into());
    }
    if transport == "ssh" && text_at(&target, "host").is_none() {
        out.push("$.target.host: required for ssh".into());
    }
    if transport == "ssh" && text_at(&target, "ssh_user").is_none() {
        out.push(
            "$.target.ssh_user: required for ssh (계정 미지정 위임은 권한 평면을 바꾼다)".into(),
        );
    }
    if let Some(live) = get(request, "c22_live_evidence") {
        if !matches!(live, Value::Bool(true)) {
            out.push("$.c22_live_evidence: must be true when present".into());
        }
        let provider_supports_c22 = text_at(request, "provider")
            .and_then(|p| crate::provider::ProviderRegistry::capabilities(&p))
            .is_some_and(|c| c.supports_c22_profiles);
        if !matches!(get(request, "schema_version"), Some(v) if type_matches(v, "integer") && py_eq(v, &int(2)))
            || !provider_supports_c22
            || text_at(request, "intent").as_deref() != Some("probe")
            || (role.as_str(), transport.as_str()) != ("sub", "ssh")
            || text_at(request, "permission_profile").as_deref()
                != Some(crate::c22_permissions::SUB)
        {
            out.push(
                "$.c22_live_evidence: requires a v2 codex_cli probe with c22-b-sub on sub/ssh"
                    .into(),
            );
        }
        if !matches!(get(request, "resume_session_id"), None | Some(Value::Null)) {
            out.push("$.resume_session_id: c22_live_evidence requires a fresh session".into());
        }
    }
    if get(request, "schema_version").is_some_and(|v| py_eq(v, &int(2))) {
        let abs = matches!(get(&target, "work_dir"), Some(Value::String(w)) if w.to_string().starts_with('/'));
        if !abs {
            out.push("$.target.work_dir: v2 requires an absolute workspace path".into());
        }
        let resume = get(request, "resume_session_id").cloned();
        let binding = get(request, "resume_binding").cloned();
        let mut expected = dict(vec![
            (
                "provider",
                get(request, "provider").cloned().unwrap_or(Value::Null),
            ),
            ("target", target.clone()),
        ]);
        for k in [
            "sandbox_mode",
            "permission_profile",
            "permission_policy_sha256",
        ] {
            if let Some(v) = get(request, k) {
                set(&mut expected, k, v.clone());
            }
        }
        match resume {
            Some(r) if !matches!(r, Value::Null) => {
                let blank = matches!(&r, Value::String(t) if t.trim().is_empty());
                if blank || !binding.as_ref().is_some_and(|b| py_eq(b, &expected)) {
                    out.push("$.resume_binding: native resume requires the exact provider, target and permission selection".into());
                }
            }
            _ => {
                if binding.is_some_and(|b| !matches!(b, Value::Null)) {
                    out.push("$.resume_binding: forbidden without resume_session_id".into());
                }
            }
        }
        if let Some(profile) = text_at(request, "permission_profile") {
            if crate::c22_permissions::selected(&profile) {
                if let Err(reason) =
                    crate::c22_permissions::validate(request, &repo_root(), &profile)
                {
                    out.push(format!("$.permission_profile: {reason}"));
                }
            } else {
                let provisioned =
                    provisioned_permission_profile(if role == "sub" { "sub" } else { "main" });
                if provisioned.as_deref() != Some(&profile) {
                    let shown = provisioned
                        .as_deref()
                        .map_or("None".to_string(), pyhelp::repr_str);
                    out.push(format!("$.permission_profile: must equal the provisioned Codex default_permissions ({shown})"));
                }
            }
        }
        if role == "sub"
            && matches!(get(request, "sandbox_mode"), Some(Value::String(m)) if m.eq("workspace-write"))
        {
            out.push("$.sandbox_mode: sub writes require :danger-full-access via permission_profile; do not use a legacy override".into());
        }
    }
    if text_at(request, "permission_profile").as_deref() != Some(crate::c22_permissions::SUB)
        && ["permission_policy_sha256", "dispatch_id"]
            .iter()
            .any(|k| has(request, k))
    {
        out.push("$.permission_policy_sha256 and $.dispatch_id are reserved for c22 B sub".into());
    }
    out
}

/// Validate provider-specific request constraints, returning `None` when the provider adds none.
pub fn provider_reasoning_violations(provider: &str, request: &Value) -> Res<Option<Vec<String>>> {
    match crate::provider::ProviderRegistry::get(provider) {
        Some(adapter) => Ok(adapter.request_violations(request)),
        None => Err(Exit::Msg(
            Raised::new(
                "UnknownProvider",
                &format!("unregistered provider adapter: {provider:?}"),
            )
            .to_string(),
        )),
    }
}

/// `request_schema_violations(request)`: the public transport gate (structural + cross-field + provider effort).
pub fn request_schema_violations(request: &Value) -> Vec<String> {
    let schema = match load_schema(&request_schema_path()) {
        Ok(s) => s,
        Err(m) => {
            std::process::exit(crate::raise::exit(&Raised(m)));
        }
    };
    let mut v = schema_violations(request, &schema, "$");
    if v.is_empty() {
        v.extend(request_contract_violations(request));
        let provider = get(request, "provider").map(str_of).unwrap_or_default();
        match provider_reasoning_violations(&provider, request) {
            Ok(Some(x)) => v.extend(x),
            Ok(None) => {}
            Err(Exit::Code(c)) => std::process::exit(c),
            Err(e) => std::process::exit(e.finish()),
        }
    }
    v
}

fn versioned(mut result: Value) -> Value {
    if get(&result, "schema_version").is_some_and(|v| py_eq(v, &int(2))) {
        for k in [
            "raw_exit_code",
            "execution_started",
            "usage",
            "failure_evidence",
        ] {
            set(&mut result, k, Value::Null);
        }
        set(&mut result, "raw_events", Value::Array(vec![]));
    }
    result
}

/// `_invalid_request_result(request)` (request `None` when it was not even a dict).
pub fn invalid_request_result(request: Option<&Value>) -> Value {
    let pick = |key: &str, known: &[&str]| -> String {
        let v = request.and_then(|r| get(r, key));
        match v {
            Some(Value::String(t)) if known.iter().any(|k| t.eq(k)) => t.to_string(),
            _ => known[0].to_string(),
        }
    };
    let provider = pick("provider", KNOWN_PROVIDERS);
    let intent = pick("intent", KNOWN_INTENTS);
    let model = match request.and_then(|r| get(r, "model")) {
        Some(m @ Value::String(_)) => m.clone(),
        _ => s(""),
    };
    let version = crate::provider::ProviderRegistry::schema_version_for(&provider);
    versioned(dict(vec![
        ("schema_version", int(version)),
        ("provider", s(&provider)),
        ("intent", s(&intent)),
        ("status", s("invalid_request")),
        ("exit_code", int(EXIT_INVALID_REQUEST)),
        ("model_requested", model),
        ("model_used", Value::Array(vec![])),
        (
            "reason_codes",
            Value::Array(vec![s("REQUEST_SCHEMA_INVALID")]),
        ),
        ("output", Value::Null),
        ("session_id", Value::Null),
        ("num_turns", Value::Null),
        ("budget_outcome", Value::Null),
        ("duration_ms", Value::Null),
        ("duration_api_ms", Value::Null),
    ]))
}

/// `_invalid_provider_result(request)`.
pub fn invalid_provider_result(request: &Value) -> Value {
    let g = |k: &str| get(request, k).cloned().unwrap_or(Value::Null);
    let mut r = versioned(dict(vec![
        ("schema_version", g("schema_version")),
        ("provider", g("provider")),
        ("intent", g("intent")),
        ("status", s("malformed_output")),
        ("exit_code", int(5)),
        ("model_requested", g("model")),
        ("model_used", Value::Array(vec![])),
        (
            "reason_codes",
            Value::Array(vec![s("PROVIDER_RESULT_INVALID")]),
        ),
        ("output", Value::Null),
        ("session_id", Value::Null),
        ("num_turns", Value::Null),
        ("budget_outcome", Value::Null),
        ("duration_ms", Value::Null),
        ("duration_api_ms", Value::Null),
    ]));
    if matches!(
        get(request, "capture_native_events"),
        Some(Value::Bool(true))
    ) {
        set(&mut r, "raw_events", Value::Array(vec![]));
    }
    r
}

/// `_result_contract_violations(result, request)`.
pub fn result_contract_violations(result: &Value, request: &Value) -> Vec<String> {
    result_contract_violations_with_digest(result, request, || {
        crate::provider_codex_cli::request_digest(request)
    })
}

pub(crate) fn result_contract_violations_with_digest(
    result: &Value,
    request: &Value,
    digest: impl FnOnce() -> String,
) -> Vec<String> {
    let mut out = vec![];
    for (key, want) in [
        ("schema_version", "schema_version"),
        ("provider", "provider"),
        ("intent", "intent"),
        ("model_requested", "model"),
    ] {
        let have = get(result, key).cloned().unwrap_or(Value::Null);
        let expected = get(request, want).cloned().unwrap_or(Value::Null);
        if !py_eq(&have, &expected) {
            out.push(format!(
                "$.{key}: provider result does not match the dispatched request"
            ));
        }
    }
    let supports_capture = text_at(request, "provider")
        .and_then(|p| crate::provider::ProviderRegistry::capabilities(&p))
        .is_some_and(|c| c.supports_capture_native_events);
    if supports_capture {
        let capture = matches!(
            get(request, "capture_native_events"),
            Some(Value::Bool(true))
        );
        if has(result, "execution_started") && ((capture && !crate::provider_claude_code::captured_work_started(request, result))
            || result["execution_started"] != Value::Bool(true)
            || result["status"] != "completed"
            || !result["session_id"].as_str().is_some_and(|s| !s.trim().is_empty())
            || !result["num_turns"].as_i64().is_some_and(|n| n > 0))
        {
            out.push("$.execution_started: expected positive Claude turns and verified work evidence when capturing events".into());
        }
        if capture && !has(result, "raw_events") {
            out.push("$.raw_events: requested native event evidence is absent".into());
        } else if !capture && has(result, "raw_events") {
            out.push("$.raw_events: unsolicited native event evidence".into());
        }
    }
    if let Some(sel) = get(result, "reasoning_selection").filter(|v| !matches!(v, Value::Null)) {
        let req = get(sel, "requested").cloned().unwrap_or(Value::Null);
        let want = get(request, "reasoning_effort")
            .cloned()
            .unwrap_or(Value::Null);
        if !py_eq(&req, &want) {
            out.push("$.reasoning_selection: does not match the requested effort".into());
        }
    }
    if !crate::provider_codex_cli::valid_c22_artifact_with_digest(result, request, digest) {
        out.push("$.cli_last_message: missing or inconsistent c22 B sub dispatch evidence".into());
    }
    out
}

/// Route to the provider adapter (`_load_provider(name).invoke(request)`).
pub fn provider_invoke(provider: &str, request: &Value) -> Value {
    crate::provider::ProviderRegistry::get(provider)
        .unwrap_or_else(|| {
            crate::provider::ProviderRegistry::get("claude_code")
                .expect("claude_code adapter is always registered")
        })
        .invoke(request)
}

fn emit(result: &Value) -> i32 {
    use std::io::Write;
    println!("{}", pyhelp::dumps_sorted_pretty(result));
    let _ = std::io::stdout().flush();
    pyhelp::as_int(get(result, "exit_code")).unwrap_or(1) as i32
}

/// `persist_outcome(path, dispatch_id=, request=, result=)`: unique, fully flushed outcome (link, never overwrite).
pub fn persist_outcome(
    path: &str,
    dispatch_id: &str,
    request: &Value,
    result: &Value,
) -> Result<(), Raised> {
    persist_outcome_with_controls(path, dispatch_id, request, result, None)
}

fn persist_outcome_with_controls(
    path: &str,
    dispatch_id: &str,
    request: &Value,
    result: &Value,
    exact_request: Option<&crate::relay::stored::StoredJson>,
) -> Result<(), Raised> {
    use std::io::Write;
    let dest = Path::new(path);
    let parent = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    std::fs::create_dir_all(&parent).map_err(|e| Raised::os(&e, &parent.display().to_string()))?;
    let mut tmp = None;
    for n in 0..1000u32 {
        let name = format!(
            ".agent-outcome-{:08x}",
            (std::process::id().wrapping_mul(2654435761))
                ^ n.wrapping_mul(40503)
                ^ std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.subsec_nanos())
                    .unwrap_or(0)
        );
        let p = parent.join(name);
        if let Ok(f) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
        {
            tmp = Some((p, f));
            break;
        }
    }
    let (tmp, mut f) =
        tmp.ok_or_else(|| Raised::new("FileExistsError", "No usable temporary file name found"))?;
    let doc = dict(vec![
        ("schema_version", int(1)),
        ("dispatch_id", s(dispatch_id)),
        ("request", request.clone()),
        ("result", result.clone()),
    ]);
    let mut doc = crate::relay::stored::StoredJson::from(doc);
    if let Some(exact_request) = exact_request {
        doc.copy_exact(
            "/request/control_variables",
            exact_request,
            "/control_variables",
        );
    }
    let body = format!("{}\n", doc.sorted_spaced());
    let r = (|| {
        f.write_all(body.as_bytes())
            .map_err(|e| Raised::os(&e, &tmp.display().to_string()))?;
        f.sync_all()
            .map_err(|e| Raised::os(&e, &tmp.display().to_string()))?;
        std::fs::hard_link(&tmp, dest).map_err(|e| {
            Raised(format!(
                "{} -> {}",
                crate::pathfmt::os_error(&e, &tmp.display().to_string()),
                pyhelp::repr_str(path)
            ))
        })?;
        if let Ok(d) = std::fs::File::open(&parent) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&tmp);
    r
}

fn c22_dispatch_reserved(
    request_path: &Path,
    outcome_path: &Path,
    id: &str,
    request_bytes: &[u8],
) -> bool {
    use crate::relay::core::{owned_artifact, relay_root};

    let repo = repo_root();
    let Some(repo_text) = repo.to_str() else {
        return false;
    };
    let Ok(root) = relay_root(repo_text) else {
        return false;
    };
    let root = Path::new(&root);
    let Some(parent) = request_path.parent() else {
        return false;
    };
    let Some(context) = parent
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".requests"))
    else {
        return false;
    };
    if context.is_empty()
        || parent.parent() != Some(root)
        || request_path.canonicalize().ok().as_deref() != Some(request_path)
    {
        return false;
    }
    let expected = root
        .join(format!("{context}.outcomes"))
        .join(format!("{id}.json"));
    if outcome_path != expected
        || outcome_path
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .as_deref()
            != outcome_path.parent()
        || std::fs::symlink_metadata(outcome_path).is_ok()
    {
        return false;
    }
    let ledger = root.join(format!("{context}.json"));
    if ledger.canonicalize().ok().as_ref() != Some(&ledger) {
        return false;
    }
    let Ok(row) = crate::relay::core::load_ledger(&ledger.to_string_lossy()) else {
        return false;
    };
    let Some(inflight) = get(&row, "inflight") else {
        return false;
    };
    text_at(&row, "context_id").as_deref() == Some(context)
        && text_at(inflight, "dispatch_id").as_deref() == Some(id)
        && text_at(inflight, "request_digest").as_deref()
            == Some(&pyhelp::sha256_hex(request_bytes))
        && text_at(inflight, "request_path")
            .and_then(|p| owned_artifact(repo_text, &p).ok())
            .as_deref()
            == Some(request_path)
        && text_at(inflight, "outcome_path").as_deref().map(Path::new)
            == outcome_path.strip_prefix(&repo).ok()
}

/// Whether a request file sits in the relay's own request directory (`<relay_root>/<ctx>.requests/`).
fn relay_request_file(request_path: &Path) -> bool {
    let repo = repo_root();
    let Some(root) = repo.to_str().and_then(|r| crate::relay::core::relay_root(r).ok()) else {
        return false;
    };
    let resolved = request_path.canonicalize().unwrap_or_else(|_| request_path.to_path_buf());
    let root = Path::new(&root).canonicalize().unwrap_or_else(|_| PathBuf::from(&root));
    resolved.parent().is_some_and(|parent| {
        parent.parent() == Some(root.as_path())
            && parent
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".requests"))
    })
}

fn cmd_invoke(p: &argp::Parsed) -> Res<i32> {
    let request_path = p.text(1).unwrap_or("");
    let result_file = p.text(2).filter(|x| !x.is_empty());
    let dispatch_id = p.text(3).filter(|x| !x.is_empty());
    if result_file.is_some() != dispatch_id.is_some() {
        return Err(Exit::msg(
            "--result-file and --dispatch-id must be supplied together",
        ));
    }
    let Some(request_text) = std::fs::read_to_string(request_path).ok() else {
        return Ok(emit(&invalid_request_result(None)));
    };
    let request =
        match crate::relay::stored::StoredJson::read_request(&pyhelp::file_text(&request_text)) {
            Ok(v) => v,
            Err(_) => return Ok(emit(&invalid_request_result(None))),
        };
    let mut violations = request_schema_violations(&request);
    if has(&request, "dispatch_id")
        && dispatch_id.is_some()
        && text_at(&request, "dispatch_id").as_deref() != dispatch_id
    {
        violations.push("$.dispatch_id: must match --dispatch-id".into());
    }
    if violations.is_empty()
        && text_at(&request, "permission_profile").as_deref() == Some(crate::c22_permissions::SUB)
        && !dispatch_id.zip(result_file).is_some_and(|(id, path)| {
            c22_dispatch_reserved(
                Path::new(request_path),
                Path::new(path),
                id,
                request_text.as_bytes(),
            )
        })
    {
        violations.push(
            "$.dispatch_id: c22 B sub requires the active relay request and outcome reservation"
                .into(),
        );
    }
    // H generalized (plan_26120919 D3): a relay request (a file in `<relay_root>/<ctx>.requests/`) runs for any provider only
    // while its in-flight reservation holds its sha256 — a replayed or edited request file is refused, never run blind.
    if violations.is_empty()
        && relay_request_file(Path::new(request_path))
        && !dispatch_id.zip(result_file).is_some_and(|(id, path)| {
            c22_dispatch_reserved(
                Path::new(request_path),
                Path::new(path),
                id,
                request_text.as_bytes(),
            )
        })
    {
        violations.push(
            "$.dispatch_id: a relay request runs only under its active in-flight reservation (request sha256 · any provider)"
                .into(),
        );
    }
    if !violations.is_empty() {
        for v in &violations {
            eprintln!("[agent-control] REQUEST_SCHEMA_INVALID: {v}");
        }
        let r = if request.is_object() {
            Some(&*request)
        } else {
            None
        };
        return Ok(emit(&invalid_request_result(r)));
    }
    let provider = get(&request, "provider").map(str_of).unwrap_or_default();
    let canonical_digest = std::cell::OnceCell::new();
    let digest = || {
        canonical_digest
            .get_or_init(|| request.request_digest())
            .as_str()
    };
    let mut result = if provider == "codex_cli" {
        crate::provider_codex_cli::invoke_with_digest(
            &request,
            &crate::provider_codex_cli::Config::default(),
            digest,
        )
    } else {
        provider_invoke(&provider, &request)
    };
    if has(&request, "reasoning_effort") {
        let effort = get(&request, "reasoning_effort")
            .cloned()
            .unwrap_or(Value::Null);
        let is_default = matches!(&effort, Value::String(e) if e.eq("default"));
        if !has(&result, "reasoning_selection") {
            set(
                &mut result,
                "reasoning_selection",
                dict(vec![
                    ("requested", effort.clone()),
                    (
                        "resolved",
                        if is_default {
                            Value::Null
                        } else {
                            effort.clone()
                        },
                    ),
                    (
                        "source",
                        s(if is_default {
                            "target-native-policy"
                        } else {
                            "request"
                        }),
                    ),
                    (
                        "mode",
                        s(if is_default {
                            "native-default"
                        } else {
                            "explicit"
                        }),
                    ),
                    ("upstream_observed", Value::Null),
                ]),
            );
        }
        let source = get(&request, "reasoning_effort_source")
            .cloned()
            .unwrap_or_else(|| s("caller"));
        if let Value::Object(d) = &mut result {
            if let Some(sel) = d.get_mut("reasoning_selection") {
                set(sel, "selection_source", source);
            }
        }
    }
    let result_schema = schema_or_raise(&result_schema_path())?;
    let mut rv = schema_violations(&result, &result_schema, "$");
    if rv.is_empty() {
        rv.extend(result_contract_violations_with_digest(
            &result,
            &request,
            || digest().to_owned(),
        ));
    }
    if !rv.is_empty() {
        result = invalid_provider_result(&request);
    }
    if let (Some(f), Some(d)) = (result_file, dispatch_id) {
        if let Err(r) = persist_outcome_with_controls(f, d, &request, &result, Some(&request)) {
            return Err(Exit::Code(crate::raise::exit(&r)));
        }
    }
    Ok(emit(&result))
}

pub type RunnerAlias = (&'static str, (&'static str, &'static str));

/// `SUPPORTS` / `RUNNER_ALIASES` of a provider adapter.
pub fn provider_tables(provider: &str) -> (Value, &'static [RunnerAlias]) {
    let adapter = crate::provider::ProviderRegistry::get(provider).unwrap_or_else(|| {
        crate::provider::ProviderRegistry::get("claude_code")
            .expect("claude_code adapter is always registered")
    });
    (adapter.supports(), adapter.runner_aliases())
}

fn cmd_runners(provider: &str) -> Res<i32> {
    let names: Vec<&str> = if provider == "all" {
        KNOWN_PROVIDERS.to_vec()
    } else {
        vec![provider]
    };
    let mut runners = vec![];
    let mut supports = dict(vec![]);
    let mut seen = std::collections::HashSet::new();
    for name in names {
        let (sup, aliases) = provider_tables(name);
        set(&mut supports, name, sup);
        for (alias, (backend, model)) in aliases {
            if !seen.insert(*alias) {
                return Err(Exit::msg(format!("duplicate runner alias: {alias}")));
            }
            runners.push(dict(vec![
                ("name", s(alias)),
                ("provider", s(name)),
                ("backend", s(backend)),
                ("model", s(model)),
            ]));
        }
    }
    let sup = if provider == "all" {
        supports
    } else {
        get(&supports, provider).cloned().unwrap_or(Value::Null)
    };
    let out = dict(vec![
        ("provider", s(provider)),
        ("supports", sup),
        ("runners", Value::Array(runners)),
    ]);
    println!("{}", pyhelp::dumps_sorted_pretty(&out));
    Ok(0)
}

static INVOKE: Spec = Spec {
    prog: "agent_control.sh invoke",
    usage: include_str!("../help/agent_control.invoke.usage"),
    help: include_str!("../help/agent_control.invoke.help"),
    args: &[
        HELP,
        store(&["--request"]).required(),
        store(&["--result-file"]),
        store(&["--dispatch-id"]),
    ],
    subs: None,
};

static RUNNERS: Spec = Spec {
    prog: "agent_control.sh runners",
    usage: include_str!("../help/agent_control.runners.usage"),
    help: include_str!("../help/agent_control.runners.help"),
    args: &[
        HELP,
        store(&["--provider"]).choices(&["claude_code", "codex_cli", "agy", "all"]),
    ],
    subs: None,
};

pub static SPEC: Spec = Spec {
    prog: "agent_control.sh",
    usage: include_str!("../help/agent_control.usage"),
    help: include_str!("../help/agent_control.help"),
    args: &[HELP, flag(&["--self-test"])],
    subs: Some(("cmd", &[("invoke", &INVOKE), ("runners", &RUNNERS)])),
};

fn run(argv: &[String]) -> Res<i32> {
    let p = match argp::parse(&SPEC, argv) {
        Outcome::Ok(p) => p,
        Outcome::Exit(c) => return Ok(c),
    };
    if p.flag(1) {
        return Ok(selftest::run());
    }
    match &p.sub {
        Some((name, sp)) if name == "invoke" => cmd_invoke(sp),
        Some((name, sp)) if name == "runners" => cmd_runners(sp.text(1).unwrap_or("claude_code")),
        _ => Ok(argp::error(
            &SPEC,
            "a subcommand (invoke | runners) or --self-test is required",
        )),
    }
}

// --self-test (plan_26093022 · the boundary scan of the self-test reads this file only up to this marker)

pub fn main(argv: &[String]) -> i32 {
    crate::sysexit::run(run(argv))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_provider_returns_native_rust_error() {
        let err = provider_reasoning_violations("unregistered_adapter", &dict(vec![]))
            .expect_err("unknown provider must fail");
        assert_eq!(
            err,
            Exit::Msg("UnknownProvider: unregistered provider adapter: \"unregistered_adapter\"".into())
        );
    }
}
