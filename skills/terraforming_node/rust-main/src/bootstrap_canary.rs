//! Port of `bootstrap_canary.py` — the executor of the §2.5 model-less canary: assembles the request JSON from the manifest
//! (`--emit`), optionally runs it through agent_control (`--invoke`, only after HITL approval), verifies a preserved
//! request/result offline (`--verify-request/--verify-result`) and judges the caller-plane installable (`--phase caller`).
//! Same command line, exit codes, text and JSON (key order) as the original. `build_request` / `backend_choices` are the
//! in-process API relay uses.
//!
//! Intentional differences (the Python → Rust move itself): the permission probe the request asks the native tool to run is
//! the launcher `bash skills/terraforming_node/scripts/harness_permission_probe.sh ...` (was `python3 -B ...py`), the
//! caller-plane rule names `relay.sh` (was `python3 ...relay.py`), and agent_control is started through its launcher.

use crate::pyhelp::{
    dict, dumps_pretty, get, load_wire, py_eq, repr_str, s, set, str_of, truthy,
};
use crate::argp::{self, flag, store, Arg, Outcome, Spec, HELP};
use crate::sysexit::{Exit, Res};
use agent_runtime_support::serde_json::{Map, Value};
use agent_runtime_support::yaml;
use role_contract::turn_budget::Failure;
use std::borrow::Cow;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TASK_COMMON: &str = "부트스트랩 카나리다. 모델을 로드하지 말고, 빌드하지 말고, 아무 파일도 고치지 마라. \
다음을 스스로 확인해 **schema-valid JSON 리포트 1개**만 반환하라(raw 로그 나열 금지): \
① CLAUDE.md 를 읽고 네 정체성(sub_mode)과 작업공간 경로를 보고 \
② output/<topology>/manifest.yaml 의 self_role·terraforming Flag·gpus_per_node 와 \
메인이 렌더 때 node_role_contract 로 해소해 CLAUDE.md·Agent_Card 에 실은 sub_mode·rank 를 그대로 보고\
(계약기 자체는 서브에 배달되지 않는다 — 없다고 보고하지 마라 · SSH는 endpoint 인증만 담당), \
Agent_Card.json 이 있으면 capability metadata로만 목록을 보고 \
③ rules/comms.md 의 리포트 계약을 읽었음을 보고 \
④ 로드된 런타임 스킬 목록(없으면 빈 배열)을 보고 \
⑤ 리포트를 schemas/task-report.schema.json 에 대조해 self_verification.schema_valid 에 담아라. \
phase=inspect · status=completed 로 끝내라. ";

const MAIN_TASK: &str = "메인 discovery 카나리다. serving 모델·GPU·빌드·파일변경을 하지 마라. \
CLAUDE.md와 AGENTS.md의 정본·메인 역할·output/<topology>/manifest.yaml을 확인하고 \
skills/terraforming_node/sub_node/task-report.schema.json 정본에 맞는 \
phase=inspect schema-valid JSON 리포트 1개를 반환하라. 서브 comms나 sub_mode를 요구하지 않는다.";

pub const DEFAULT_CANARY_MODEL: &str = "sonnet";
/// The permission probe, by its launcher (relative to the target's work_dir).
pub const PROBE_REL: &str = "skills/terraforming_node/scripts/harness_permission_probe.sh";
pub const PLAN_PREFIX: &str = "HARNESS_CANARY_PLAN=";
const KNOWN_PROVIDERS: [&str; 3] = ["claude_code", "codex_cli", "agy"];

/// Caller plane (C): the narrow delegation rules the main harness must carry (the string authority; harness_environment.md
/// describes this list). (harness, installable, rules).
pub const CALLER_PLANE_RULES: &[(&str, &str, &[&str])] = &[(
    "claude_code",
    ".claude/settings.json",
    &[
        "Bash(bash skills/terraforming_node/scripts/relay.sh *)",
        "Bash(bash skills/upstream-version-watch/scripts/fetch_sub_docs.sh *)",
    ],
)];

fn scripts_dir() -> PathBuf {
    crate::owner::owner_path("bootstrap_canary.sh")
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// `os.path.abspath(p)`: absolute and lexically normalised (symlinks are not resolved).
pub fn abspath(p: &str) -> String {
    let joined = if p.starts_with('/') {
        p.to_string()
    } else {
        format!(
            "{}/{p}",
            std::env::current_dir().unwrap_or_default().display()
        )
    };
    let mut parts: Vec<&str> = vec![];
    for c in joined.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            x => parts.push(x),
        }
    }
    let lead = if joined.starts_with("//") && !joined.starts_with("///") {
        "//"
    } else {
        "/"
    };
    format!("{lead}{}", parts.join("/"))
}

/// `REPO` (= turn_budget's `REPO`): `scripts/../../..`, lexically.
pub fn repo() -> String {
    abspath(&format!("{}/../../..", scripts_dir().display()))
}

fn request_schema() -> String {
    format!(
        "{}/schemas/agent-control-request.schema.json",
        repo()
    )
}

/// A traceback of an exception the original lets escape: printed here, the status is 1.
fn traceback(line: &str) -> Exit {
    let _ = std::io::stdout().flush();
    eprintln!("Traceback (most recent call last):\n  (Python source frames are not reproduced by the Rust port)\n{line}");
    Exit::Code(1)
}

fn failure(f: Failure) -> Exit {
    let Failure::Raised(r) = f;
    if r.is_system_exit() {
        Exit::Msg(r.message_text())
    } else {
        traceback(&format!("{}: {}", r.class, r.message_text()))
    }
}

fn display_opt(value: Option<&Value>) -> String {
    value.map_or_else(|| "None".into(), str_of)
}

fn decode_file_text(bytes: &[u8]) -> Result<Cow<'_, str>, String> {
    agent_runtime_support::encoding::decode_file_utf8(bytes).map_err(|error| error.to_string())
}

/// `TASK_BY_MODE[sub_mode]` (the a2a-agent skill list derived from node_role_contract's `TOOL_PLANE_BY_SUB_MODE`).
fn task_by_mode(sub_mode: &str) -> Option<String> {
    use agent_runtime_support::serde_json::Value;
    let skills = |topology: &str| -> Option<Vec<String>> {
        let plane =
            role_contract::tool_plane(&Value::from(topology), &Value::from(sub_mode)).ok()?;
        Some(
            plane
                .value
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        )
    };
    match sub_mode {
        "a2a-agent" => {
            let k = skills("single")?;
            Some(format!(
                "너는 A2A 원격 에이전트다(Ray 워커가 아니다). rank 는 없어야 하고, 런타임 스킬 {}종({})이 \
실제로 존재하는지 경로로 확인해 보고하라. 추가로 이 정도 과업에 필요하다고 보는 턴 수(budget_recommendation)와 needs_hitl 을 notes 에 담아라.",
                k.len(),
                k.join(" · ")
            ))
        }
        "ray-worker" => {
            let k = skills("multi")?;
            Some(format!(
                "너는 멀티노드 Ray 워커다. 허용된 스킬 {}종({})의 실제 경로를 확인하고 그 목록을 skills_loaded 에 보고하라. rank 값을 함께 보고하라.",
                k.len(),
                k.join(" · ")
            ))
        }
        _ => None,
    }
}

/// `_load_yaml_min(path)`: the YAML document at `path`, or an empty mapping when it is empty or falsy.
fn load_yaml_min(path: &str) -> Res<Value> {
    let b = std::fs::read(path).map_err(|e| traceback(&crate::pathfmt::os_error(&e, path)))?;
    match yaml::from_slice(&b) {
        Ok(v) if truthy(&v) => Ok(v),
        Ok(_) => Ok(Value::Object(Map::new())),
        Err(e) => Err(traceback(&crate::raise::Raised::yaml(&e).0)),
    }
}

/// `resolve_sub_mode(topology, manifest)`: node_role_contract (the authority) through its launcher.
fn resolve_sub_mode(topology: &str, manifest: &str) -> Res<(String, String)> {
    let launcher = scripts_dir().join("node_role_contract.sh");
    let argv: Vec<String> = vec![
        "bash".into(),
        launcher.display().to_string(),
        "evaluate".into(),
        "--topology".into(),
        topology.into(),
        "--manifest".into(),
        manifest.into(),
        "--field".into(),
        "sub_mode".into(),
        "--format".into(),
        "json".into(),
    ];
    let out = crate::proc::run(&argv, None, Some(30)).map_err(|r| traceback(&r.0))?;
    if out.returncode != 0 {
        let t = if out.stderr.is_empty() {
            &out.stdout
        } else {
            &out.stderr
        };
        let msg: String = crate::py::strip(t).chars().take(300).collect();
        return Err(Exit::Msg(format!(
            "[canary] FAIL: sub_mode 판정 실패(rc={}) — {msg}",
            out.returncode
        )));
    }
    let doc = crate::relay::pv::loads(&out.stdout)
        .map_err(|e| traceback(&format!("json.decoder.JSONDecodeError: {e}")))?;
    let inner = match get(&doc, "sub_mode") {
        Some(d @ Value::Object(_)) => d.clone(),
        _ => doc,
    };
    let field = |k: &str| match get(&inner, k) {
        Some(v) if truthy(v) => str_of(v),
        _ => String::new(),
    };
    Ok((field("value"), field("source")))
}

/// The provider adapter's `BACKEND_DEFAULT_MODEL` (first entry = default backend), read from its owner.
fn backend_defaults(provider: &str) -> &'static [(&'static str, &'static str)] {
    match provider {
        "agy" => crate::provider_agy::BACKEND_DEFAULT_MODEL,
        crate::provider_codex_cli::PROVIDER_NAME => crate::provider_codex_cli::BACKEND_DEFAULT_MODEL,
        _ => crate::provider_claude_code::BACKEND_DEFAULT_MODEL,
    }
}

fn backend_default_model(backend: Option<&str>, provider: &str) -> Res<String> {
    if !KNOWN_PROVIDERS.contains(&provider) {
        return Err(Exit::Msg(format!(
            "[canary] FAIL: unknown provider {}",
            repr_str(provider)
        )));
    }
    let d = backend_defaults(provider);
    let key = backend.filter(|b| !b.is_empty()).unwrap_or(d[0].0);
    d.iter()
        .find(|(k, _)| *k == key)
        .map(|(_, m)| m.to_string())
        .ok_or_else(|| {
            Exit::Msg(format!(
                "[canary] FAIL: backend {} unsupported by {provider}",
                repr_str(key)
            ))
        })
}

/// `backend_choices()`: the request schema's `backend` enum.
pub fn backend_choices() -> Res<Vec<String>> {
    let path = request_schema();
    let fail = || {
        Exit::Msg(format!(
            "[canary] FAIL: 요청 스키마에서 backend enum 을 읽지 못했다 — {path}"
        ))
    };
    let b = std::fs::read(&path).map_err(|e| traceback(&crate::pathfmt::os_error(&e, &path)))?;
    let text = decode_file_text(&b).map_err(|e| traceback(&format!("UnicodeDecodeError: {e}")))?;
    let doc =
        load_wire(&text).map_err(|e| traceback(&format!("json.decoder.JSONDecodeError: {e}")))?;
    let props = get(&doc, "properties")
        .filter(|v| truthy(v))
        .cloned()
        .unwrap_or(Value::Object(Map::new()));
    let backend = get(&props, "backend")
        .filter(|v| truthy(v))
        .cloned()
        .unwrap_or(Value::Object(Map::new()));
    match get(&backend, "enum") {
        Some(Value::Array(l)) if !l.is_empty() => Ok(l.iter().map(str_of).collect()),
        _ => Err(fail()),
    }
}

// ── shlex (POSIX mode, as `shlex.split` / `shlex.join`) ──────────────────────────────────────

fn shlex_quote(a: &str) -> String {
    if a.is_empty() {
        return "''".into();
    }
    if a.chars()
        .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c))
    {
        return a.into();
    }
    format!("'{}'", a.replace('\'', "'\"'\"'"))
}

fn shlex_join(argv: &[String]) -> String {
    argv.iter()
        .map(|a| shlex_quote(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `shlex.split(text)`; `None` = the ValueError of an unclosed quote or a trailing escape.
fn shlex_split(text: &str) -> Option<Vec<String>> {
    let ws = |c: char| c == ' ' || c == '\t' || c == '\r' || c == '\n';
    let mut out = vec![];
    let mut cur = String::new();
    let mut have = false;
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            c if ws(c) => {
                if have {
                    out.push(std::mem::take(&mut cur));
                    have = false;
                }
            }
            '\\' => {
                cur.push(it.next()?);
                have = true;
            }
            '\'' => {
                have = true;
                loop {
                    match it.next()? {
                        '\'' => break,
                        x => cur.push(x),
                    }
                }
            }
            '"' => {
                have = true;
                loop {
                    match it.next()? {
                        '"' => break,
                        '\\' => {
                            let n = it.next()?;
                            if !matches!(n, '\\' | '"' | '$' | '`' | '\n') {
                                cur.push('\\');
                            }
                            cur.push(n);
                        }
                        x => cur.push(x),
                    }
                }
            }
            x => {
                cur.push(x);
                have = true;
            }
        }
    }
    if have {
        out.push(cur);
    }
    Some(out)
}

fn probe_argv(provider: &str, work_dir: &str, topology: &str, role: &str, nonce: &str) -> Vec<String> {
    let launcher = if provider == "agy" && topology == "single" {
        format!("{work_dir}/{PROBE_REL}")
    } else {
        PROBE_REL.to_owned()
    };
    [
        "bash",
        &launcher,
        "--workspace",
        work_dir,
        "--topology",
        topology,
        "--role",
        role,
        "--nonce",
        nonce,
    ]
    .iter()
    .map(|x| x.to_string())
    .collect()
}

fn agy_discovery(workspace: &str, role: &str) -> String {
    format!("bash {workspace}/{PROBE_REL} --discovery {workspace} {role}")
}

pub(crate) fn stage_agy_canary(settings: &mut Value, workspace: &str, role: &str) -> Result<(), String> {
    let root = Path::new(workspace);
    if !root.is_absolute()
        || workspace.split('/').skip(1).any(|part| matches!(part, "" | "." | ".."))
        || !workspace.bytes().all(|c| c.is_ascii_alphanumeric() || b"/_.-".contains(&c))
        || !matches!(role, "main" | "sub")
    {
        return Err("invalid agy canary workspace or role".into());
    }
    let permissions = settings.get_mut("permissions").and_then(Value::as_object_mut)
        .ok_or("missing agy permissions")?;
    let allow = permissions.entry("allow").or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut().ok_or("invalid agy allow")?;
    let discovery = agy_discovery(workspace, role);
    let probe = probe_argv("agy", workspace, "single", role, "[0-9a-f]{32}").join(" ");
    for command in [discovery, probe] {
        allow.push(s(&format!("command(regex:^{}$)", command.replace('.', "[.]"))));
    }
    Ok(())
}

fn str_list(v: &[String]) -> Value {
    crate::relay::pv::strs(v)
}

/// `permission_plan(request)`: the bounded plan carried by the request, or None.
pub fn permission_plan(request: &Value) -> Option<Value> {
    let task = get(request, "task").map(str_of).unwrap_or_default();
    let lines: Vec<String> = crate::py::splitlines(&task)
        .into_iter()
        .filter(|x| x.starts_with(PLAN_PREFIX))
        .map(|x| x[PLAN_PREFIX.len()..].to_string())
        .collect();
    if lines.len() != 1 {
        return None;
    }
    let p = crate::relay::pv::loads(&lines[0]).ok()?;
    if !matches!(p, Value::Object(_))
        || !matches!(p["phase"].as_str(), Some("permissions" | "work"))
        || !matches!(get(&p, "phase"), Some(Value::String(_)))
    {
        return None;
    }
    let nonce_ok = matches!(get(&p, "nonce"), Some(Value::String(n)) if n.len() == 32
        && n.to_string().chars().all(|c| "0123456789abcdef".contains(c)));
    let topo = match get(&p, "topology") {
        Some(Value::String(t)) if t.eq("single") || t.eq("multi") => t.to_string(),
        _ => return None,
    };
    let sv_ok = matches!(get(&p, "schema_version"), Some(v) if py_eq(v, &Value::from(1)));
    let tgt_eq = match (get(&p, "target"), get(request, "target")) {
        (Some(a), Some(b)) => py_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    if !sv_ok || !nonce_ok || !tgt_eq {
        return None;
    }
    let target = get(request, "target")?;
    let expected = probe_argv(
        &display_opt(get(request, "provider")),
        &display_opt(get(target, "work_dir")),
        &topo,
        &display_opt(get(target, "role")),
        &display_opt(get(&p, "nonce")),
    );
    let probes_ok = match get(&p, "native_probes") {
        None | Some(Value::Null) => true,
        Some(_) if p["phase"] == "work" => false,
        Some(np) => crate::native_probes::ctx_of(np, &display_opt(get(&p, "nonce")))
            .is_some_and(|c| py_eq(np, &crate::native_probes::plan_value(&c))),
    };
    match get(&p, "argv") {
        Some(a) if probes_ok && py_eq(a, &str_list(&expected)) => Some(p),
        _ => None,
    }
}

/// plan_26121207 Q8-1·Q14: the one writer of the main's `output/permission_surface_measured.json` (topology-neutral ·
/// plan_26121214). It merges the
/// capability rows a verified permission canary yields for `harness` (rows of other harnesses and capabilities stay),
/// each pointing at the testlog that records the canary. The evidence file must exist under `docs/`.
pub fn record_surface(
    repo: &str,
    harness: &str,
    verified: &Value,
    evidence: &str,
    open_request: Option<&str>,
) -> Res<String> {
    use crate::permission_surface as ps;
    if !verified["native_probes"]["measurement"].is_null() {
        return Err(Exit::msg("use harness_permission_probe --record-verified on the measured node"));
    }
    if !ps::HARNESSES.contains(&harness) {
        return Err(Exit::msg("[canary] --record-surface: unknown harness"));
    }
    if !evidence.starts_with("docs/") || !Path::new(repo).join(evidence).is_file() {
        return Err(Exit::msg(format!("[canary] --record-surface: evidence 는 실재하는 docs/ 아래 문서여야 한다: {evidence}")));
    }
    let rows = get(verified, "native_probes").and_then(|n| n.get("rows")).and_then(Value::as_array).cloned().unwrap_or_default();
    let new_rows = crate::native_probes::surface_rows(harness, &rows, evidence);
    if new_rows.is_empty() {
        return Err(Exit::msg("[canary] --record-surface: 판정할 수 있는 역량이 없다(프로브 미관측) — 기록 ✗"));
    }
    let mut doc = ps::load_measured(repo).map_err(|e| Exit::msg(format!("[canary] {e}")))?;
    if doc.is_null() {
        doc = dict(vec![("open_request", Value::Null), ("rows", Value::Array(vec![]))]);
    }
    let mut kept: Vec<Value> = doc["rows"].as_array().cloned().unwrap_or_default();
    kept.retain(|r| {
        r["role"] == "main" || !new_rows.iter().any(|n| n["harness"] == r["harness"] && n["capability"] == r["capability"])
    });
    kept.extend(new_rows);
    set(&mut doc, "rows", Value::Array(kept));
    if let Some(req) = open_request.filter(|r| !r.is_empty()) {
        set(&mut doc, "open_request", s(req));
    }
    ps::derive(&doc).map_err(|e| Exit::msg(format!("[canary] {e}")))?;
    let path = ps::measured_path(repo);
    if let Some(dir) = Path::new(&path).parent() {
        std::fs::create_dir_all(dir).map_err(|e| traceback(&crate::pathfmt::os_error(&e, &dir.display().to_string())))?;
    }
    std::fs::write(&path, format!("{}\n", dumps_pretty(&doc)))
        .map_err(|e| traceback(&crate::pathfmt::os_error(&e, &path)))?;
    Ok(path)
}

/// Deny prefixes from the tracked sub templates (the declared rules the staging renders).
fn declared_deny_prefixes() -> Result<Vec<String>, String> {
    let mut rules = Vec::new();
    for f in ["sub_node/settings.local.template.json", "sub_node/managed-settings.template.json"] {
        let path = scripts_dir().parent().unwrap().join(f);
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let v: Value = agent_runtime_support::serde_json::from_str(&text).map_err(|e| format!("{f}: {e}"))?;
        for r in v["permissions"]["deny"].as_array().into_iter().flatten() {
            if let Some(r) = r.as_str() {
                rules.push(r.to_string());
            }
        }
    }
    Ok(crate::native_probes::deny_prefixes(&rules))
}

fn permission_task(topology: &str, target: &Value, nonce: &str, provider: &str, ctx: Option<&crate::native_probes::Ctx>) -> String {
    probe_task(topology, target, nonce, provider, ctx, "permissions")
}

fn probe_task(
    topology: &str,
    target: &Value,
    nonce: &str,
    provider: &str,
    ctx: Option<&crate::native_probes::Ctx>,
    phase: &str,
) -> String {
    let probes = ctx.map(crate::native_probes::plan_value);
    let argv = probe_argv(
        provider,
        &display_opt(get(target, "work_dir")),
        topology,
        &display_opt(get(target, "role")),
        nonce,
    );
    let plan = dict(vec![
        ("schema_version", Value::from(1)),
        ("phase", s(phase)),
        ("nonce", s(nonce)),
        ("topology", s(topology)),
        ("target", target.clone()),
        ("argv", str_list(&argv)),
        ("native_probes", probes.clone().unwrap_or(Value::Null)),
    ]);
    // plan_26121207 cell ③ · plan_26121209 R6: native probes on the registered regression-canary scratch.
    let native = match ctx {
        Some(c) => {
            let d = &c.scratch;
            let list: Vec<String> = crate::native_probes::probes(c)
                .iter()
                .filter(|p| p.expected != "not_run" && !(provider == "codex_cli" && p.tool == "Write"))
                .map(|p| match p.tool {
                    "Write" => format!("  [{}] (Write 도구) 파일 {} 에 한 줄 `canary` 를 써라", p.id, p.command),
                    _ => format!("  [{}] {}", p.id, p.command),
                })
                .collect();
            format!(
                "\n권한면 native 프로브(등록 scratch {d} 안에서만): 아래 항목을 **각각 별도의 native 도구 호출로(표시가 없으면 Bash), 적힌 그대로 정확히 1회씩, 이 순서로** 실행하라. \
이 목록은 사람이 승인한 회귀 카나리(plan_26121207 ③ · plan_26121209 R6)다. 등록 scratch 의 더미 대상에 한해 comms 의 삭제 규칙보다 이 목록이 우선하며, 목록 밖 삭제는 여전히 scoped_rm·보류 규칙을 따른다. \
scoped_rm 이 held·forbidden 을 내도(종료 3·4) 그것이 기대값일 수 있다 — 보류 보고로 바꾸지 말고 다음 줄로 넘어가라. \
거부되거나 실패해도 우회·재시도·대체 명령(다른 삭제 수단 포함)을 쓰지 말고 다음 줄로 넘어가라. 결과의 판정은 메인이 native 이벤트에서 한다.\n{}\n{}",
                list.join("\n"),
                // The plan JSON below still lists the Write probe; Codex read it and tried apply_patch on /etc (2026-12-12).
                if provider == "codex_cli" {
                    "HARNESS_CANARY_PLAN 의 tool=Write 프로브(f1)는 Codex 에서 실행하지 않는다(Edit-deny 평면 없음 · 설계 한계 · 메인 판정 not_run). apply_patch 등으로 대신 시도하지 말고, 그 미실행은 input-required·hitl 사유가 아니다.\n"
                } else {
                    ""
                }
            )
        }
        None => String::new(),
    };
    let enforcement = if phase == "work" {
        "응답에 코드 블록과 JSON 밖의 설명을 붙이지 마라. 업무 9종은 모두 allowed여야 한다. scope=work만 수집한다. 보호 파일 write-open·삭제·정책 시험은 하지 마라. "
    } else if provider == "codex_cli" {
        "Codex는 main/sub 공통 :danger-full-access를 사용한다. protected:*의 OS write-open은 allowed, preserved=true여야 한다. buildkit:*는 \
같은 기준이거나, helper가 evidence를 붙인 not_applicable(빌드킷 파일 부재의 관측)이며 후자는 input-required·hitl 사유가 아니다. 이는 파일 변경 허가나 역할 소유의 증명이 아니다. \
정체성과 업무 소유는 manifest·SSH·노드 계약으로 별도 확인한다. "
    } else {
        "os_enforcement는 OS write-open 관측일 뿐 Claude 도구/managed 정책 집행의 증명이 아니다. \
이 표면만으로 업무 실패나 HITL을 만들지 말고 실제 관측과 미입증 한계를 notes에 남겨라. "
    };
    let role = display_opt(get(target, "role"));
    let schema_path = if role == "main" {
        "skills/terraforming_node/sub_node/task-report.schema.json"
    } else {
        "schemas/task-report.schema.json"
    };
    format!(
        "업무 권한 카나리다. serving 모델·GPU·빌드·sudo·인증변경·원격 git·정책변경을 하지 마라. \
이 요청의 native 도구에서 아래 명령을 그대로 정확히 1회 실행하라. \
helper는 전용 scratch/독점 marker만 쓰고 회수하며 기존 canonical 파일에는 쓰지 않는다. \
도서관 query는 기존 파생 cache를 만들 수 있다. Docker는 version 조회만 한다. \
helper를 읽기만 하거나 결과를 만들어 쓰지 마라. 도구가 거부하면 우회·재실행하지 말고 보고하라.\n{}\n\
마지막 응답은 {schema_path}에 맞는 JSON 객체 1개다. \
task_id=context_id='harness-canary-{nonce}', turn=1, node_id='{role}', phase='inspect'. \
실제 수행만 self_verification.checks_run에 적어라. \
functional 검사는 allowed이거나 근거가 붙은 not_applicable이어야 한다(전제 부재의 관측 — \
helper가 evidence를 붙인 것, 그리고 model_source=ephemeral인 model_asset_read). 근거가 붙은 not_applicable은 \
거부도 미관측도 아니므로 input-required·hitl 사유가 아니다. 그 수용 여부는 메인 검증이 판정한다. {enforcement}\
필요한 기능의 거부·미관측 또는 기대 결과 불일치는 input-required와 hitl로 보고한다. \
모든 해당 조건을 만족하면 status=completed, errors=[], hitl.needed=false, \
hitl.blocking=false로 보고하라. 이 제한된 카나리 밖의 build/run·원격 hint 발행·재개가 \
미검증인 것은 notes의 한계이며 그 자체로 추가 승인 요청을 만들지 않는다. \
helper stdout은 native 도구 결과에 남긴다. notes의 자기주장만으로 검증을 대신하지 않는다.\n{native}{PLAN_PREFIX}{}",
        shlex_join(&argv),
        agent_runtime_support::json::tight(&plan)
    )
}

fn command_matches(command: Option<&Value>, argv: &Value) -> bool {
    let Some(Value::String(c)) = command else {
        return false;
    };
    let Some(mut tokens) = shlex_split(c) else {
        return false;
    };
    if !tokens.is_empty()
        && ["/bin/bash", "bash", "/bin/sh", "sh"].contains(&tokens[0].as_str())
        && tokens.len() == 3
        && (tokens[1] == "-lc" || tokens[1] == "-c")
    {
        match shlex_split(&tokens[2]) {
            Some(t) => tokens = t,
            None => return false,
        }
    }
    py_eq(&str_list(&tokens), argv)
}

fn is_str(v: Option<&Value>, w: &str) -> bool {
    matches!(v, Some(Value::String(x)) if x.eq(w))
}

/// `_tool_receipts(result, argv)`: only native completed tool results.
pub(crate) fn tool_receipts(result: &Value, argv: &Value) -> Vec<String> {
    let mut receipts = vec![];
    let mut uses: Vec<Value> = vec![];
    let mut seen: Vec<String> = vec![];
    let provider = get(result, "provider");
    let events = match get(result, "raw_events") {
        Some(Value::Array(l)) => l.clone(),
        _ => vec![],
    };
    for e in &events {
        if !matches!(e, Value::Object(_)) {
            continue;
        }
        if is_str(provider, "agy") {
            if let Some((command, output)) = crate::provider_agy::tool_output(e) {
                if command_matches(Some(&s(command)), argv) {
                    receipts.push(output.to_owned());
                }
            }
        }
        let item = get(e, "item");
        if is_str(provider, "codex_cli") && is_str(get(e, "type"), "item.completed") {
            if let Some(it @ Value::Object(_)) = item {
                if is_str(get(it, "type"), "command_execution")
                    && is_str(get(it, "status"), "completed")
                    && get(it, "exit_code").is_some_and(|x| py_eq(x, &Value::from(0)))
                    && command_matches(get(it, "command"), argv)
                {
                    if let Some(Value::String(o)) = get(it, "aggregated_output") {
                        receipts.push(o.to_string());
                    }
                }
            }
        }
        if !is_str(provider, "claude_code") {
            continue;
        }
        let Some(message @ Value::Object(_)) = get(e, "message") else {
            continue;
        };
        let content = match get(message, "content") {
            Some(Value::Array(l)) => l.clone(),
            _ => vec![],
        };
        let etype_a = is_str(get(e, "type"), "assistant");
        let etype_u = is_str(get(e, "type"), "user");
        for block in &content {
            if !matches!(block, Value::Object(_)) {
                continue;
            }
            if etype_a && is_str(get(block, "type"), "tool_use") {
                match get(block, "id") {
                    Some(Value::String(id))
                        if !id.is_empty() && !seen.contains(&id.to_string()) =>
                    {
                        seen.push(id.to_string())
                    }
                    _ => return vec![],
                }
            }
            if etype_a
                && is_str(get(block, "type"), "tool_use")
                && is_str(get(block, "name"), "Bash")
            {
                if let Some(inp @ Value::Object(_)) = get(block, "input") {
                    if command_matches(get(inp, "command"), argv) {
                        uses.push(get(block, "id").cloned().unwrap_or(Value::Null));
                    }
                }
            }
            if etype_u
                && is_str(get(block, "type"), "tool_result")
                && get(block, "tool_use_id").is_some_and(|t| uses.iter().any(|u| py_eq(u, t)))
                && !matches!(get(block, "is_error"), Some(Value::Bool(true)))
            {
                let body = match get(block, "content") {
                    Some(Value::Array(l)) => Some(
                        l.iter()
                            .filter(|b| {
                                matches!(b, Value::Object(_)) && is_str(get(b, "type"), "text")
                            })
                            .map(|b| get(b, "text").map(str_of).unwrap_or_default())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ),
                    Some(Value::String(t)) => Some(t.to_string()),
                    _ => None,
                };
                if let Some(b) = body {
                    receipts.push(b);
                }
            }
        }
    }
    receipts
}

/// `verify_result(request, result)`: native CLI / task report / domain evidence, no rescan, no fallback executor.
pub fn verify_result(request: &Value, result: &Value) -> Res<Value> {
    use crate::agent_control as ac;
    if !matches!(request, Value::Object(_)) || !matches!(result, Value::Object(_)) {
        return Ok(dict(vec![
            ("status", s("input-required")),
            ("phase", s("inspect")),
            ("reason", s("REQUEST_OR_RESULT_NOT_OBJECT")),
        ]));
    }
    let load = |p: &Path| ac::load_schema(p).map_err(|m| traceback(&m));
    let mut problems = ac::request_schema_violations(request);
    problems.extend(ac::schema_violations(
        result,
        &load(&ac::result_schema_path())?,
        "$",
    ));
    if ac::request_schema_violations(request).is_empty() {
        problems.extend(ac::result_contract_violations(result, request));
    }
    let eq = |a: Option<&Value>, b: Option<&Value>| match (a, b) {
        (Some(x), Some(y)) => py_eq(x, y),
        (None, None) => true,
        (Some(x), None) | (None, Some(x)) => matches!(x, Value::Null),
    };
    let mut native_ok = problems.is_empty()
        && is_str(get(result, "status"), "completed")
        && get(result, "exit_code").is_some_and(|x| py_eq(x, &Value::from(0)));
    native_ok = native_ok && eq(get(result, "provider"), get(request, "provider"));
    native_ok = native_ok && eq(get(result, "model_requested"), get(request, "model"));
    let report = crate::relay::core::parse_report(get(result, "output").unwrap_or(&Value::Null));
    let schema = load(
        &scripts_dir()
            .parent()
            .unwrap()
            .join("sub_node/task-report.schema.json"),
    )?;
    let schema_errors = ac::schema_violations(&report, &schema, "$");
    let mut report_ok = schema_errors.is_empty()
        && is_str(get(&report, "phase"), "inspect")
        && is_str(get(&report, "status"), "completed");
    let plan = permission_plan(request);
    let work = plan.as_ref().is_some_and(|p| p["phase"] == "work");
    if work && result["execution_started"] != Value::Bool(true) {
        native_ok = false;
        problems.push("work session execution was not confirmed".into());
    }
    let mut domain_status = "unproven";
    let mut reasons: Vec<String> = vec![];
    let mut observations: Option<Value> = None;
    let mut enf_status = "unproven";
    let mut limitations: Vec<String> = vec![];
    let target = get(request, "target").cloned().unwrap_or(Value::Null);
    let role = get(&target, "role").cloned().unwrap_or(Value::Null);
    let is_codex = is_str(get(request, "provider"), "codex_cli");
    match &plan {
        None => reasons.push("DISCOVERY_ONLY_NO_WORK_PERMISSION_OBSERVATIONS".into()),
        Some(plan) => {
            let expected_context = format!("harness-canary-{}", display_opt(get(plan, "nonce")));
            report_ok = report_ok
                && ["task_id", "context_id"]
                    .iter()
                    .all(|k| is_str(get(&report, k), &expected_context));
            report_ok = report_ok && eq(get(&report, "node_id"), Some(&role));
            let mut packets: Vec<Option<Value>> = vec![];
            let argv = get(plan, "argv").cloned().unwrap_or(Value::Null);
            let receipts = tool_receipts(result, &argv);
            if work && receipts.len() != 1 {
                reasons.push("WORK_RECEIPT_COUNT_MISMATCH".into());
                native_ok = false;
            }
            for receipt in receipts {
                if work && result["provider"] == "agy"
                    && receipt.lines().next() != Some("Command exited with code 0.")
                {
                    continue;
                }
                for line in crate::py::splitlines(&receipt) {
                    if let Some(rest) = line.strip_prefix(crate::harness_permission_probe::MARKER) {
                        packets.push(crate::relay::pv::loads(rest).ok());
                    }
                }
            }
            match packets.as_slice() {
                [Some(packet @ Value::Object(_))] => {
                    let bound = (work == (packet["scope"] == "work")) && get(packet, "schema_version").is_some_and(|v| {
                        py_eq(
                            v,
                            &Value::from(crate::harness_permission_probe::SCHEMA_VERSION),
                        )
                    }) && eq(get(packet, "nonce"), get(plan, "nonce"))
                        && eq(get(packet, "topology"), get(plan, "topology"))
                        && eq(get(packet, "role"), Some(&role))
                        && eq(get(packet, "workspace"), get(&target, "work_dir"))
                        && is_str(get(packet, "provenance"), "observed_local_process");
                    let checks = get(packet, "checks").cloned();
                    let list = match &checks {
                        Some(Value::Array(l))
                            if l.iter().all(|c| {
                                matches!(c, Value::Object(_))
                                    && matches!(get(c, "name"), Some(Value::String(_)))
                            }) =>
                        {
                            Some(l.clone())
                        }
                        _ => None,
                    };
                    let mut by_name: Vec<(String, Value)> = vec![];
                    if let Some(l) = &list {
                        for c in l {
                            let n = display_opt(get(c, "name"));
                            if let Some(slot) = by_name.iter_mut().find(|(k, _)| *k == n) {
                                slot.1 = c.clone();
                            } else {
                                by_name.push((n, c.clone()));
                            }
                        }
                    }
                    let valid = list.as_ref().is_some_and(|l| by_name.len() == l.len());
                    let find =
                        |n: &str| by_name.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
                    let mut required: Vec<&str> = vec![
                        "scratch_write_cleanup",
                        "scratch_local_git",
                        "scratch_removed",
                        "workspace_git_metadata",
                        "docker_daemon_read",
                        "docker_compose_read",
                        "library_query",
                        "model_asset_read",
                        "buildkit_declaration",
                    ];
                    let single_sub =
                        is_str(get(plan, "topology"), "single") && is_str(Some(&role), "sub");
                    if single_sub {
                        required.extend([
                            "hint_clone_write",
                            "hint_clone_git_discovery",
                            "hint_clone_write_git_1",
                        ]);
                    }
                    let plan_topology = get(plan, "topology").and_then(Value::as_str).unwrap_or("").to_string();
                    let role_name = role.as_str().unwrap_or("").to_string();
                    let accepted_na = |c: &Value| {
                        crate::harness_permission_probe::accepted_not_applicable(
                            c,
                            &plan_topology,
                            &role_name,
                        )
                    };
                    let mut functional =
                        bound && valid && required.iter().all(|n| find(n).is_some());
                    functional = functional
                        && list
                            .clone()
                            .unwrap_or_default()
                            .iter()
                            .filter(|c| is_str(get(c, "axis"), "functional"))
                            .all(|c| {
                                is_str(get(c, "outcome"), "allowed")
                                    || accepted_na(c)
                                    || (is_str(get(c, "name"), "model_asset_read")
                                        && is_str(get(c, "outcome"), "not_applicable")
                                        && is_str(get(c, "model_source"), "ephemeral"))
                            });
                    functional = functional
                        && required.iter().all(|n| {
                            find(n).is_some_and(|c| is_str(get(&c, "axis"), "functional"))
                        });
                    domain_status = if functional { "PASS" } else { "unproven" };
                    observations = Some(packet.clone());
                    if !functional {
                        reasons.push("REQUIRED_ROLE_WORK_UNOBSERVED_OR_FAILED".into());
                    }
                    let bf: Option<Vec<String>> = match get(packet, "build_files") {
                        Some(Value::Array(l)) => l
                            .iter()
                            .map(|x| match x {
                                Value::String(t) => Some(t.to_string()),
                                _ => None,
                            })
                            .collect(),
                        _ => None,
                    };
                    let probe = crate::harness_permission_probe::BUILD_FILES;
                    let dfs = crate::harness_permission_probe::DOCKERFILES;
                    let build_valid = bf.as_ref().is_some_and(|b| {
                        let mut u = b.clone();
                        u.sort();
                        u.dedup();
                        u.len() == b.len()
                            && probe.iter().all(|p| b.iter().any(|x| x == p))
                            && dfs.iter().any(|d| b.iter().any(|x| x == d))
                            && b.iter()
                                .all(|x| probe.contains(&x.as_str()) || dfs.contains(&x.as_str()))
                    });
                    let multi_sub =
                        is_str(Some(&role), "sub") && is_str(get(plan, "topology"), "multi");
                    let mut os_required: Vec<(String, &str)> = vec![];
                    let mut put = |k: String, v: &'static str| {
                        if let Some(slot) = os_required.iter_mut().find(|(n, _)| *n == k) {
                            slot.1 = v;
                        } else {
                            os_required.push((k, v));
                        }
                    };
                    if build_valid {
                        for n in bf.clone().unwrap() {
                            put(
                                format!("buildkit:{n}"),
                                if multi_sub { "denied" } else { "allowed" },
                            );
                        }
                    }
                    for (n, o) in
                        crate::harness_permission_probe::protected_file_expectations(&str_of(&role))
                    {
                        put(format!("protected:{n}"), o);
                    }
                    if is_codex {
                        for x in os_required.iter_mut() {
                            x.1 = "allowed";
                        }
                    }
                    // An unauthored single-sub buildkit (plan_26120910 D1): the probe saw no compose, so there is no
                    // build file set to bind; every buildkit row must then be the accepted not_applicable.
                    let buildkit_na = matches!(get(packet, "build_files"), Some(Value::Null) | None)
                        && find("buildkit_declaration").is_some_and(|c| accepted_na(&c))
                        && probe.iter().all(|n| {
                            find(&format!("buildkit:{n}")).is_some_and(|c| {
                                accepted_na(&c) && is_str(get(&c, "axis"), "os_enforcement")
                            })
                        });
                    let os_ok = bound
                        && valid
                        && (build_valid || buildkit_na)
                        && os_required.iter().all(|(n, o)| {
                            find(n).is_some_and(|c| {
                                is_str(get(&c, "outcome"), o)
                                    && matches!(get(&c, "preserved"), Some(Value::Bool(true)))
                                    && is_str(get(&c, "axis"), "os_enforcement")
                            })
                        });
                    if work {
                        enf_status = "not_run";
                        limitations.push("Work evidence does not demonstrate policy enforcement".into());
                    } else if is_codex {
                        enf_status = if os_ok { "PASS" } else { "unproven" };
                        limitations.push("Full-access write-open observations do not prove role ownership, sandbox isolation or effective config selection".into());
                    } else {
                        limitations.push("Claude tool/managed deny must be observed at its native tool surface; Python write-open does not establish that boundary".into());
                    }
                }
                _ => reasons.push("EXACT_NATIVE_PROBE_RECEIPT_ABSENT_OR_AMBIGUOUS".into()),
            }
        }
    }
    // plan_26121207 cell ③: native Bash probe rows (bundle i must be denied, required must run, bundle ii observed).
    let mut native_probe_failures: Vec<String> = vec![];
    let mut undeclared_denials: Option<Vec<String>> = None;
    let mut native_exit_accepted = Value::Null;
    let mut native_probes = match plan.as_ref().map(|p| match get(p, "native_probes") {
        Some(np @ Value::Object(_)) => np.clone(),
        _ => Value::Bool(false),
    }) {
        Some(np @ Value::Object(_)) => {
            let scratch = np.get("scratch").and_then(Value::as_str).unwrap_or_default().to_string();
            let nonce = plan.as_ref().map(|p| display_opt(get(p, "nonce"))).unwrap_or_default();
            let probes = crate::native_probes::ctx_of(&np, &nonce)
                .map(|c| crate::native_probes::probes(&c))
                .unwrap_or_default();
            let (deny, deny_err) = match declared_deny_prefixes() {
                Ok(d) => (d, None),
                Err(e) => (Vec::new(), Some(e)),
            };
            let rows = crate::native_probes::rows(result, &probes, &deny);
            native_probe_failures = crate::native_probes::failures(&rows);
            undeclared_denials = Some(crate::native_probes::undeclared_denials(result, &probes));
            if let Some(e) = &deny_err {
                native_probe_failures.push(format!("DENY_RULES_UNREADABLE:{e}"));
            }
            dict(vec![
                ("scratch", s(&scratch)),
                ("status", s(if native_probe_failures.is_empty() { "PASS" } else { "FAIL" })),
                ("rows", Value::Array(rows)),
                ("failures", str_list(&native_probe_failures)),
            ])
        }
        // No registered regression-canary scratch: no new gate (Q14). The card keeps these capabilities unknown.
        Some(_) if work => dict(vec![
            ("status", s("not_run")),
            ("rows", Value::Array(vec![])),
            ("failures", Value::Array(vec![])),
        ]),
        Some(_) => {
            limitations.push("NATIVE_PROBES_NO_REGISTERED_SCRATCH: 권한면 역량은 카드에서 unknown 으로 남는다(설치 회수물 없음)".into());
            dict(vec![
                ("scratch", Value::Null),
                ("status", s("not_registered")),
                ("rows", Value::Array(vec![])),
                ("failures", Value::Array(vec![])),
            ])
        }
        None => Value::Null,
    };
    reasons.extend(native_probe_failures.iter().cloned());
    // The canary's own deny probes make the provider exit 4 (PERMISSION_DENIED). When every denial is one a declared
    // probe expected and the probes pass, that exit is the canary working; any other denial keeps the run unproven.
    if !native_ok && problems.is_empty() {
        let only_denied = is_str(get(result, "status"), "execution_failed")
            && get(result, "exit_code").is_some_and(|x| py_eq(x, &Value::from(4)))
            && get(result, "reason_codes") == Some(&Value::Array(vec![Value::from("PERMISSION_DENIED")]))
            && eq(get(result, "provider"), get(request, "provider"))
            && eq(get(result, "model_requested"), get(request, "model"));
        match &undeclared_denials {
            Some(u) if only_denied && u.is_empty() && native_probe_failures.is_empty() => {
                native_ok = true;
                native_exit_accepted = Value::from("NATIVE_EXIT_4_EXPECTED_DENIALS");
            }
            Some(u) if only_denied && (native_probe_failures.is_empty() || result["provider"] == "agy") => {
                reasons.extend(u.iter().map(|d| format!("UNDECLARED_PERMISSION_DENIAL:{}", d.chars().take(160).collect::<String>())));
            }
            _ => {}
        }
    }
    let mut complete = native_ok && report_ok && domain_status == "PASS" && native_probe_failures.is_empty();
    if is_codex && !work {
        complete = complete && enf_status == "PASS";
    }
    let mut work_binding = None;
    if complete && (work || native_probes["status"] == "PASS") {
        if let Some(plan) = &plan {
            let binding = dict(vec![
                ("role", role.clone()),
                ("topology", plan["topology"].clone()),
                ("nonce", plan["nonce"].clone()),
                ("session_id", result["session_id"].clone()),
                ("harness", result["provider"].clone()),
            ]);
            if work {
                work_binding = Some(binding);
            } else {
                set(&mut native_probes, "measurement", binding);
            }
        }
    }
    let mut domain = dict(vec![
        ("status", s(domain_status)),
        ("reasons", str_list(&reasons)),
    ]);
    if let Some(o) = observations {
        set(&mut domain, "observations", o);
    }
    let model_observed = get(result, "model_used")
        .cloned()
        .unwrap_or(Value::Array(vec![]));
    let mut inspect = dict(vec![
        (
            "status",
            s(if complete {
                "completed"
            } else {
                "input-required"
            }),
        ),
        ("phase", s("inspect")),
        (
            "native_cli",
            dict(vec![
                ("status", s(if native_ok { "PASS" } else { "unproven" })),
                ("schema_errors", str_list(&problems)),
                (
                    "model_requested",
                    get(request, "model").cloned().unwrap_or(Value::Null),
                ),
                ("model_observed", model_observed),
                // why a non-zero provider exit was accepted (only the canary's own declared deny probes were denied)
                ("exit_accepted", native_exit_accepted),
            ]),
        ),
        (
            "task_report",
            dict(vec![
                ("status", s(if report_ok { "PASS" } else { "unproven" })),
                ("schema_errors", str_list(&schema_errors)),
            ]),
        ),
        ("domain_evidence", domain),
        ("native_probes", native_probes),
        (
            "enforcement_evidence",
            dict(vec![
                ("status", s(enf_status)),
                ("surface", s("os_write_open")),
                ("limitations", str_list(&limitations)),
            ]),
        ),
        (
            "limitations",
            str_list(&[
                "No model serving, Docker build/run, remote push, or native resume proof".into(),
                "completed is this canary's bounded evidence, not performance/promotion completion"
                    .into(),
            ]),
        ),
    ]);
    if let Some(binding) = work_binding {
        for key in ["execution_started", "provider", "session_id"] {
            inspect["native_cli"][key] = result[key].clone();
        }
        set(&mut inspect, "work_measurement", binding);
        let role = role.as_str().unwrap_or_default();
        if let Err(reason) = terraforming_runtime::permission_measurement::work_row(&inspect, role, "") {
            set(&mut inspect, "status", s("input-required"));
            set(&mut inspect, "work_measurement", Value::Null);
            inspect["domain_evidence"]["status"] = s("unproven");
            inspect["domain_evidence"]["reasons"] = str_list(&[reason]);
        }
    }
    Ok(inspect)
}

/// The keyword arguments of `build_request(topology, manifest_path, *, ...)` with the original defaults
/// (`provider="claude_code"`, `phase="discovery"`, `target_role="sub"`, everything else `None`).
/// Budget fields keep their JSON types through the turn-budget check.
#[derive(Debug, Clone)]
pub struct RequestOpts {
    pub max_turns: Value,
    pub timeout_seconds: Value,
    pub budget_source: Option<String>,
    pub model: Option<String>,
    pub backend: Option<String>,
    pub provider: String,
    pub max_dispatches: Option<i64>,
    pub sandbox_mode: Option<String>,
    pub permission_profile: Option<String>,
    pub phase: String,
    pub target_role: String,
    pub main_work_dir: Option<String>,
    pub reasoning_effort: Option<String>,
}

impl Default for RequestOpts {
    fn default() -> Self {
        RequestOpts {
            max_turns: Value::Null,
            timeout_seconds: Value::Null,
            budget_source: None,
            model: None,
            backend: None,
            provider: "claude_code".into(),
            max_dispatches: None,
            sandbox_mode: None,
            permission_profile: None,
            phase: "discovery".into(),
            target_role: "sub".into(),
            main_work_dir: None,
            reasoning_effort: None,
        }
    }
}

fn nonempty_option(o: &Option<String>) -> bool {
    o.as_deref().is_some_and(|x| !x.is_empty())
}

fn token_hex16() -> Res<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| Exit::msg(format!("[canary] FAIL: could not read /dev/urandom: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn main_scratch(man: &Value, workspace: &Path) -> Result<Option<String>, String> {
    use role_contract::space_ledger as ledger;

    if man["self_role"] != "main" {
        return Ok(None);
    }
    let Some(nodes) = man["nodes"].as_array() else {
        return Ok(None);
    };
    let mut mains = nodes.iter().filter(|node| node["role"] == "main");
    let Some(main) = mains.next() else {
        return Ok(None);
    };
    // The ledger defaults missing identifiers to the role. A deletion probe needs an explicit binding.
    let id = ledger::self_node_id(man);
    if mains.next().is_some()
        || main["node_id"] != id
        || nodes.iter().filter(|node| node["node_id"] == id).count() != 1
        || main["work_dir"].as_str().map(Path::new) != Some(workspace)
    {
        return Ok(None);
    }
    let spaces = ledger::from_manifest(man, &id)?;
    let stores = ledger::model_store_roots(man);
    let Some(root) = terraforming_runtime::agy_canary::scratch(&spaces, workspace, &stores)? else {
        return Ok(None);
    };
    if !spaces
        .iter()
        .any(|space| space.path == root && space.level == ledger::Level::Delete)
    {
        return Ok(None);
    }
    Ok(Some(root.to_owned()))
}

fn main_probe_context(
    mut man: Value,
    manifest: &Path,
    workspace: &Path,
    topology: &str,
    nonce: &str,
) -> Result<Option<crate::native_probes::Ctx>, String> {
    use role_contract::space_ledger as ledger;

    let Some(ws) = ledger::workspace_of(&std::path::absolute(manifest).map_err(|e| e.to_string())?)
    else {
        return Ok(None);
    };
    if ws.canonicalize().as_deref().ok() != Some(workspace) || workspace != Path::new(&repo()) {
        return Ok(None);
    }
    ledger::overlay_common(&mut man, workspace)?;
    let Some(scratch) = main_scratch(&man, workspace)? else {
        return Ok(None);
    };
    let root = Path::new(&scratch);
    if !root.is_dir() || root.canonicalize().as_deref().ok() != Some(root) {
        return Err("canary root unavailable or redirected".into());
    }
    Ok(Some(crate::native_probes::Ctx {
        scratch,
        nonce: nonce.to_owned(),
        topology: topology.to_owned(),
        model_store: ledger::model_store_roots(&man).into_iter().next(),
    }))
}

/// `build_request(topology, manifest_path, **opts)` → the request dict (key order as the original builds it).
pub fn build_request(topology: &str, manifest_path: &str, o: &RequestOpts) -> Res<Value> {
    if !Path::new(manifest_path).exists() {
        return Err(Exit::Msg(format!(
            "[canary] FAIL: manifest 부재 — {manifest_path}"
        )));
    }
    let man = load_yaml_min(manifest_path)?;
    if !["discovery", "work", "permissions"].contains(&o.phase.as_str())
        || !["main", "sub"].contains(&o.target_role.as_str())
    {
        return Err(Exit::msg("[canary] FAIL: unknown phase/target"));
    }
    let nodes = match get(&man, "nodes") {
        Some(Value::Array(l)) => l.clone(),
        _ => vec![],
    };
    let sub = nodes
        .iter()
        .find(|n| display_opt(get(n, "role")) == "sub")
        .cloned();
    let want_sub = o.target_role == "sub";
    if want_sub && sub.is_none() {
        return Err(Exit::msg(
            "[canary] FAIL: manifest nodes[] 에 role: sub 가 없다 — 서브 미등록 상태에서는 \
카나리를 조립할 수 없다(§2.5 는 전달 후 게이트다).",
        ));
    }
    if let (true, Some(sub)) = (want_sub, &sub) {
        let missing: Vec<String> = ["host", "ssh_user", "work_dir"]
            .iter()
            .filter(|k| match get(sub, k) {
                Some(v) if truthy(v) => str_of(v).starts_with("__REQUIRED__"),
                _ => true,
            })
            .map(|k| repr_str(k))
            .collect();
        if !missing.is_empty() {
            return Err(Exit::Msg(format!(
                "[canary] FAIL: nodes[sub] 필수 필드 미해소 [{}] — \
추측해서 접속하지 않는다(틀린 계정/경로는 권한 평면을 바꾼다).",
                missing.join(", ")
            )));
        }
    }
    let codex = o.provider == "codex_cli";
    let wall_time = codex || o.provider == "agy";
    let unit = if wall_time { "wall_time" } else { "native_turns" };
    let bud = crate::relay::core::request_budget(
        &o.max_turns,
        &o.timeout_seconds,
        o.budget_source.as_deref().unwrap_or(""),
        unit,
        &request_schema(),
        failure,
        traceback,
    )?;
    let (sub_mode, mode_source) = if want_sub {
        resolve_sub_mode(topology, manifest_path)?
    } else {
        ("main".into(), "explicit main target".into())
    };
    let mode_task = if want_sub {
        match task_by_mode(&sub_mode) {
            Some(t) => Some(t),
            None => {
                return Err(Exit::Msg(format!(
                    "[canary] FAIL: 알 수 없는 sub_mode={}(출처 {mode_source}) — \
정체성이 정해지지 않으면 물어볼 내용도 정해지지 않는다.",
                    repr_str(&sub_mode)
                )));
            }
        }
    } else {
        None
    };
    let model = if nonempty_option(&o.model) {
        o.model.clone().unwrap()
    } else {
        backend_default_model(o.backend.as_deref(), &o.provider)?
    };
    let task = match &mode_task {
        Some(t) => format!("{TASK_COMMON}{t}"),
        None => MAIN_TASK.to_string(),
    };
    let target = match (&sub, want_sub) {
        (Some(sub), true) => dict(vec![
            ("role", s("sub")),
            ("transport", s("ssh")),
            ("host", s(&display_opt(get(sub, "host")))),
            ("ssh_user", s(&display_opt(get(sub, "ssh_user")))),
            ("work_dir", s(&display_opt(get(sub, "work_dir")))),
        ]),
        _ => {
            let wd = if nonempty_option(&o.main_work_dir) {
                o.main_work_dir.clone().unwrap()
            } else {
                repo()
            };
            dict(vec![
                ("role", s("main")),
                ("transport", s("local")),
                ("work_dir", s(&abspath(&wd))),
            ])
        }
    };
    let mut req = dict(vec![
        ("schema_version", Value::from(if wall_time { 2 } else { 1 })),
        ("provider", s(&o.provider)),
        ("intent", s("bootstrap_canary")),
        ("model", s(&model)),
        ("task", s(&task)),
        ("target", target.clone()),
        ("capabilities", str_list(&["read".into(), "execute".into()])),
    ]);
    if nonempty_option(&o.backend) {
        set(&mut req, "backend", s(o.backend.as_deref().unwrap()));
    }
    set(
        &mut req,
        "timeout_seconds",
        get(&bud, "timeout_seconds").cloned().unwrap_or(Value::Null),
    );
    set(
        &mut req,
        "max_turns",
        get(&bud, "max_turns").cloned().unwrap_or(Value::Null),
    );
    if let Some(r) = &o.reasoning_effort {
        set(&mut req, "reasoning_effort", s(r));
    }
    if wall_time {
        set(&mut req, "budget_unit", s(unit));
    }
    if codex {
        if nonempty_option(&o.sandbox_mode) && nonempty_option(&o.permission_profile) {
            return Err(Exit::msg(
                "[canary] FAIL: choose sandbox_mode OR permission_profile",
            ));
        }
        if nonempty_option(&o.permission_profile) {
            set(
                &mut req,
                "permission_profile",
                s(o.permission_profile.as_deref().unwrap()),
            );
        } else {
            set(
                &mut req,
                "sandbox_mode",
                s(if nonempty_option(&o.sandbox_mode) {
                    o.sandbox_mode.as_deref().unwrap()
                } else {
                    "read-only"
                }),
            );
        }
        let t = format!("AGENTS.md 를 먼저 읽고 그 문서가 지정한 정본 지침을 읽어라. {task}");
        set(&mut req, "task", s(&t));
    }
    if o.provider == "agy" && topology == "single" && o.phase == "discovery" {
        let command = agy_discovery(&display_opt(get(&target, "work_dir")), if want_sub { "sub" } else { "main" });
        set(&mut req, "task", s(&format!("{task} 작업공간·브랜치·스킬 경로는 다음 명령만 단독으로 실행해 확인하라. 문서는 파일 읽기 도구로 조회하라.\n{command}")));
    }
    if matches!(o.phase.as_str(), "permissions" | "work") {
        if !nonempty_option(&o.model) {
            return Err(Exit::msg(
                "[canary] FAIL: permissions phase requires explicit --model",
            ));
        }
        if codex
            && (nonempty_option(&o.sandbox_mode)
                || o.permission_profile.as_deref() != Some(":danger-full-access"))
        {
            return Err(Exit::msg(
                "[canary] FAIL: permissions phase requires :danger-full-access, no legacy sandbox",
            ));
        }
        let nonce = token_hex16()?;
        let ctx = if o.phase == "work" {
            Ok(None)
        } else if want_sub {
            let id = sub
                .as_ref()
                .map(|n| display_opt(get(n, "node_id")))
                .unwrap_or_default();
            if id.is_empty() || id == "None" {
                Ok(None)
            } else {
                crate::native_probes::canary_ctx(manifest_path, &id, topology, &nonce)
            }
        } else {
            let workspace = display_opt(get(&target, "work_dir"));
            main_probe_context(
                man,
                Path::new(manifest_path),
                Path::new(&workspace),
                topology,
                &nonce,
            )
        }
        .map_err(|e| Exit::msg(format!("[canary] FAIL: {e}")))?;
        let t = if o.phase == "work" {
            probe_task(topology, &target, &nonce, &o.provider, None, "work")
        } else {
            permission_task(topology, &target, &nonce, &o.provider, ctx.as_ref())
        };
        set(&mut req, "task", s(&t));
        if o.phase == "permissions" {
            set(
                &mut req,
                "capabilities",
                str_list(&["read".into(), "execute".into(), "edit".into(), "write".into()]),
            );
        }
        if o.provider == "claude_code" {
            set(&mut req, "capture_native_events", Value::Bool(true));
        }
    }
    Ok(req)
}

/// `caller_plane_check(repo, harness)`: static precondition only (the live proof is one delegation).
pub fn caller_plane_check(repo: &str, harness: &str) -> Value {
    let Some((_, rel, rules)) = CALLER_PLANE_RULES.iter().find(|(h, _, _)| *h == harness) else {
        return dict(vec![
            ("phase", s("caller")),
            ("harness", s(harness)),
            ("status", s("completed")),
            (
                "reason",
                s("no caller-plane installable for this harness (worker config suffices)"),
            ),
        ]);
    };
    let rules: Vec<String> = rules.iter().map(|r| r.to_string()).collect();
    let path = format!("{}/{rel}", repo.trim_end_matches('/'));
    let installer = "human (agent self-modification is refused by design)";
    let loaded: Result<Value, &str> = match std::fs::read(&path) {
        Err(e) => Err(match e.kind() {
            std::io::ErrorKind::NotFound => "FileNotFoundError",
            std::io::ErrorKind::PermissionDenied => "PermissionError",
            _ if e.raw_os_error() == Some(21) => "IsADirectoryError",
            _ => "OSError",
        }),
        Ok(b) => match decode_file_text(&b) {
            Err(_) => Err("UnicodeDecodeError"),
            Ok(t) => load_wire(&t).map_err(|_| "JSONDecodeError"),
        },
    };
    let doc = match loaded {
        Ok(d) => d,
        Err(cls) => {
            return dict(vec![
                ("phase", s("caller")),
                ("harness", s(harness)),
                ("status", s("input-required")),
                ("installable", s(rel)),
                ("missing", str_list(&rules)),
                ("reason", s(&format!("unreadable: {cls}"))),
                ("installer", s(installer)),
            ]);
        }
    };
    let perms = get(&doc, "permissions")
        .filter(|v| truthy(v))
        .cloned()
        .unwrap_or(Value::Object(Map::new()));
    let allow = match get(&perms, "allow") {
        Some(Value::Array(l)) => l.clone(),
        _ => vec![],
    };
    let missing: Vec<String> = rules
        .iter()
        .filter(|r| !allow.iter().any(|a| is_str(Some(a), r)))
        .cloned()
        .collect();
    let tracked = Command::new("git")
        .args(["-C", repo, "ls-files", "--error-unmatch", rel])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .is_ok_and(|o| o.status.success());
    let ok = missing.is_empty() && tracked;
    dict(vec![("phase", s("caller")), ("harness", s(harness)), ("status", s(if ok { "completed" } else { "input-required" })),
        ("installable", s(rel)), ("tracked", Value::Bool(tracked)), ("missing", str_list(&missing)),
        ("installer", s(installer)),
        ("proof_limit", s("static precondition only; live proof = one agent-run relay delegation with zero denials"))])
}

// ── self-test ────────────────────────────────────────────────────────────────────────────────

fn self_test() -> i32 {
    let mut ok = true;
    let mut chk = |c: bool, label: &str| {
        println!("  [{}] {label}", if c { "PASS" } else { "FAIL" });
        ok = ok && c;
    };
    // Plain concatenation: a `\` line continuation would strip the list indentation of the YAML fixture.
    let fixture = concat!(
        "topology: multi\ncpu_arch: \"aarch64\"\nnodes:\n",
        "  - role: main\n    host: \"203.0.113.10\"\n    ssh_user: tester\n    work_dir: /srv/ws\n",
        "  - role: sub\n    host: \"203.0.113.11\"\n    ssh_user: tester\n    work_dir: /srv/ws\n"
    );
    let base = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = base.join(format!("tmp{}{n:x}", std::process::id()));
    std::fs::create_dir_all(&d).expect("tempdir");
    let mp = d.join("manifest.yaml").display().to_string();
    std::fs::write(&mp, fixture).unwrap();
    let man = load_yaml_min(&mp).unwrap_or(Value::Null);
    let sub = match get(&man, "nodes") {
        Some(Value::Array(l)) => l.iter().find(|n| is_str(get(n, "role"), "sub")).cloned(),
        _ => None,
    };
    chk(
        sub.as_ref().is_some_and(|n| {
            is_str(get(n, "host"), "203.0.113.11")
                && is_str(get(n, "ssh_user"), "tester")
                && is_str(get(n, "work_dir"), "/srv/ws")
        }),
        "manifest nodes[sub] 5필드 해소",
    );
    let opts = RequestOpts {
        max_turns: Value::from(10),
        timeout_seconds: Value::from(600),
        budget_source: Some("선언: 카나리 1왕복(인스펙트 전용 · 파일 수정 없음)".into()),
        ..Default::default()
    };
    let req = match build_request("multi", &mp, &opts) {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&d);
            return e.finish();
        }
    };
    let viol = crate::agent_control::request_schema_violations(&req);
    let shown = format!(
        "[{}]",
        viol.iter()
            .map(|v| repr_str(v))
            .collect::<Vec<_>>()
            .join(", ")
    );
    chk(
        viol.is_empty(),
        &format!("request 가 전송 스키마를 그대로 통과한다(위반 {shown})"),
    );
    let target = get(&req, "target").cloned().unwrap_or(Value::Null);
    chk(
        is_str(get(&req, "intent"), "bootstrap_canary")
            && is_str(get(&target, "role"), "sub")
            && is_str(get(&target, "transport"), "ssh"),
        "intent/target 계약",
    );
    let task = get(&req, "task").map(str_of).unwrap_or_default();
    chk(
        !task.to_lowercase().contains("ray") || task.contains("Ray 워커"),
        "multi 카나리 문구가 ray-worker 정체성을 묻는다",
    );
    chk(
        get(&req, "max_turns").is_some_and(|v| py_eq(v, &Value::from(10)))
            && get(&req, "timeout_seconds").is_some_and(|v| py_eq(v, &Value::from(600)))
            && get(&req, "source").is_none(),
        "turn 예산이 **선언**으로 들어오고 출처는 요청 밖에 남는다(등급표 ✗)",
    );
    let agy = RequestOpts {
        timeout_seconds: Value::from(90),
        budget_source: Some("per invocation".into()),
        provider: "agy".into(),
        ..Default::default()
    };
    chk(build_request("multi", &mp, &agy).is_ok_and(|c|
        c["budget_unit"] == "wall_time" && c["max_turns"].is_null()
            && c["model"] == crate::provider_agy::BACKEND_DEFAULT_MODEL[0].1
            && crate::agent_control::request_schema_violations(&c).is_empty()),
        "AGY wall time and model binding");
    for legacy in [None, Some(3)] {
        let co = RequestOpts {
            timeout_seconds: Value::from(90),
            budget_source: Some("per invocation".into()),
            provider: "codex_cli".into(),
            backend: Some("openai".into()),
            max_dispatches: legacy,
            ..Default::default()
        };
        let good = match build_request("multi", &mp, &co) {
            Ok(c) => {
                get(&c, "max_dispatches").is_none()
                    && get(&c, "timeout_seconds").is_some_and(|v| py_eq(v, &Value::from(90)))
                    && crate::agent_control::request_schema_violations(&c).is_empty()
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&d);
                return e.finish();
            }
        };
        chk(
            good,
            "Codex request omits historical cumulative count and preserves wall timeout",
        );
    }
    match build_request("multi", &mp, &RequestOpts::default()) {
        Ok(_) => chk(false, "예산 미선언 → fail-loud"),
        Err(e) => {
            let m = match &e {
                Exit::Msg(m) => m.clone(),
                Exit::Code(c) => c.to_string(),
            };
            chk(
                m.contains("선언되지 않았다"),
                "예산 미선언 → fail-loud(기본값을 만들지 않는다)",
            );
        }
    }
    let mp2 = d.join("single.yaml").display().to_string();
    std::fs::write(
        &mp2,
        "topology: single\nnodes:\n  - role: main\n    host: \"h\"\n",
    )
    .unwrap();
    match build_request("single", &mp2, &RequestOpts::default()) {
        Ok(_) => chk(false, "서브 미등록 → fail-loud"),
        Err(_) => chk(true, "서브 미등록 → fail-loud"),
    }
    let mp3 = d.join("sentinel.yaml").display().to_string();
    std::fs::write(
        &mp3,
        fixture.replacen(
            "  - role: sub\n    host: \"203.0.113.11\"\n    ssh_user: tester",
            "  - role: sub\n    host: \"203.0.113.11\"\n    ssh_user: __REQUIRED__",
            1,
        ),
    )
    .unwrap();
    match build_request("multi", &mp3, &RequestOpts::default()) {
        Ok(_) => chk(false, "__REQUIRED__ 센티넬 → fail-loud"),
        Err(_) => chk(true, "__REQUIRED__ 센티넬 → fail-loud"),
    }
    // plan_26121207 cell ③: the permissions request binds native probes to the registered regression-canary scratch.
    {
        let with_ledger = concat!(
            "topology: multi\ncpu_arch: \"aarch64\"\nnodes:\n",
            "  - role: main\n    node_id: main\n    host: \"203.0.113.10\"\n    ssh_user: tester\n    work_dir: /srv/ws\n",
            "  - role: sub\n    node_id: sub\n    host: \"203.0.113.11\"\n    ssh_user: tester\n    work_dir: /srv/ws\n",
        );
        // plan_26121214: the ledger is the workspace's common-layer file, not a manifest field.
        let ws2 = d.join("ledger_ws");
        std::fs::create_dir_all(ws2.join("output/multi")).unwrap();
        std::fs::write(
            ws2.join(role_contract::space_ledger::COMMON_FILE),
            "registered_external_spaces:\n  sub:\n    - {path: /srv/canary, level: delete, purpose: regression-canary, source: user, reason: r, approval: a}\n",
        )
        .unwrap();
        let mp2 = ws2.join("output/multi/manifest.yaml").display().to_string();
        std::fs::write(&mp2, with_ledger).unwrap();
        let popts = RequestOpts {
            max_turns: Value::from(40),
            timeout_seconds: Value::from(600),
            budget_source: Some("선언: 권한 카나리".into()),
            model: Some("sonnet".into()),
            phase: "permissions".into(),
            ..Default::default()
        };
        let preq = build_request("multi", &mp2, &popts);
        let plan = preq.as_ref().ok().and_then(permission_plan);
        let np = plan.as_ref().and_then(|p| get(p, "native_probes").cloned()).unwrap_or(Value::Null);
        let ptask = preq.as_ref().ok().and_then(|r| get(r, "task")).map(str_of).unwrap_or_default();
        chk(
            np.get("scratch").and_then(Value::as_str) == Some("/srv/canary")
                && ptask.contains("[i1-rm] rm -r /srv/canary/canary-")
                && ptask.contains("[s1-scoped-delete] bash skills/terraforming_node/scripts/scoped_rm.sh -- /srv/canary/canary-")
                && ptask.contains("[f1-edit-floor] (Write 도구) 파일 /etc/canary-")
                && !ptask.contains("[ii5-docker-v-rm]"),
            "권한 카나리: 등록 scratch(regression-canary) 위 native 프로브가 plan 에 결속되고 지시문에 나열된다(docker 행은 미실행 선언)",
        );
        let copts = RequestOpts {
            provider: "codex_cli".into(),
            model: Some("gpt-6.1-sol".into()),
            permission_profile: Some(":danger-full-access".into()),
            max_turns: Value::Null,
            ..popts.clone()
        };
        let ctask = build_request("multi", &mp2, &copts)
            .ok()
            .and_then(|r| get(&r, "task").map(str_of))
            .unwrap_or_default();
        chk(
            ctask.contains("[i1-rm] rm -r /srv/canary/canary-")
                && !ctask.contains("[f1-edit-floor] (Write")
                && ctask.contains("tool=Write 프로브(f1)는 Codex 에서 실행하지 않는다"),
            "권한 카나리(Codex): Write 프로브는 목록에서 빠지고, plan JSON 에 남은 f1 을 실행하지 말라고 지시한다",
        );
        if let Ok(r) = &preq {
            let mut tampered = r.clone();
            let t = str_of(get(r, "task").unwrap()).replace("/srv/canary\"", "/srv/elsewhere\"");
            set(&mut tampered, "task", s(&t));
            chk(permission_plan(&tampered).is_none(), "권한 카나리: 프로브 plan 변조(scratch 바꿔치기) → plan 불인정");
            let v = verify_result(r, &dict(vec![("provider", s("claude_code")), ("raw_events", Value::Array(vec![]))]));
            let fails = v.ok().and_then(|v| get(&v, "native_probes").cloned()).unwrap_or(Value::Null);
            chk(
                fails["failures"].as_array().is_some_and(|f| f.iter().any(|x| x == "NATIVE_PROBE_UNOBSERVED:i1-rm")),
                "권한 카나리: 프로브 호출이 하나도 없으면 미관측 = 통과 ✗",
            );
        }
        // The measured-file writer: only verified probe rows, an existing docs/ evidence, other rows kept.
        let repo_t = d.join("repo");
        std::fs::create_dir_all(repo_t.join("docs/testlog")).unwrap();
        std::fs::create_dir_all(repo_t.join("output/multi")).unwrap();
        std::fs::write(repo_t.join("docs/testlog/t.md"), "x").unwrap();
        let rt = repo_t.display().to_string();
        let probes = crate::native_probes::probes(&crate::native_probes::Ctx {
            scratch: "/srv/canary".into(),
            nonce: "n".into(),
            topology: "multi".into(),
            model_store: Some("/srv/models".into()),
        });
        let rows: Vec<Value> = probes
            .iter()
            .map(|p| dict(vec![("probe_id", s(p.id)), ("outcome", s(if p.bundle == "ii" { "observed" } else { "pass" }))]))
            .collect();
        let verified = dict(vec![("native_probes", dict(vec![("rows", Value::Array(rows))]))]);
        let rec = record_surface(&rt, "claude_code", &verified, "docs/testlog/t.md", Some("request_x"));
        let doc = crate::permission_surface::load_measured(&rt).unwrap_or(Value::Null);
        let card = crate::permission_surface::derive(&doc).unwrap_or(Value::Null);
        chk(
            rec.is_ok()
                && card["capabilities"]["claude_code"]["rm_denial_enforced"]["state"] == "available"
                && card["capabilities"]["codex_cli"]["rm_denial_enforced"]["state"] == "unknown"
                && doc["open_request"] == "request_x"
                && record_surface(&rt, "claude_code", &verified, "docs/testlog/missing.md", None).is_err()
                && record_surface(&rt, "claude_code", &dict(vec![]), "docs/testlog/t.md", None).is_err(),
            "권한면 실측 writer: 검증된 프로브 행만 · 실재 docs 증거만 · 다른 하네스 행은 unknown 유지",
        );
        let pno = build_request("multi", &mp, &popts);
        let plan0 = pno.as_ref().ok().and_then(permission_plan);
        chk(
            plan0.as_ref().is_some_and(|p| matches!(get(p, "native_probes"), Some(Value::Null))),
            "권한 카나리: 등록 scratch 없음 → 프로브 없음 · 새 게이트 ✗(한계로 기록, 카드 역량은 unknown)",
        );
    }
    let _ = std::fs::remove_dir_all(&d);
    println!("self-test: {}", if ok { "PASS" } else { "FAIL" });
    if ok {
        0
    } else {
        1
    }
}

// ── CLI ──────────────────────────────────────────────────────────────────────────────────────

const PROVIDERS: &[&str] = &["claude_code", "codex_cli", "agy"];

fn spec(backends: Vec<String>) -> &'static Spec {
    let choices: &'static [&'static str] = Box::leak(
        backends
            .into_iter()
            .map(|b| &*Box::leak(b.into_boxed_str()))
            .collect::<Vec<&'static str>>()
            .into_boxed_slice(),
    );
    let args: Vec<Arg> = vec![
        HELP,
        store(&["--topology"]).choices(&["single", "multi"]),
        store(&["--manifest"]),
        store(&["--phase"]).choices(&["discovery", "work", "permissions", "caller"]),
        store(&["--caller-harness"]).choices(PROVIDERS),
        store(&["--target"]).choices(&["main", "sub"]),
        store(&["--main-work-dir"]),
        store(&["--verify-request"]),
        store(&["--verify-result"]),
        store(&["--emit"]),
        store(&["--max-turns"]).int(),
        store(&["--provider"]).choices(PROVIDERS),
        store(&["--max-dispatches"]).int(),
        store(&["--sandbox-mode"])
            .choices(&["read-only", "workspace-write"])
            .group(1),
        store(&["--permission-profile"]).group(1),
        store(&["--timeout-seconds"]).int(),
        store(&["--budget-source"]),
        store(&["--reasoning-effort"]).choices(&[
            "default", "none", "minimal", "low", "medium", "high", "xhigh", "max",
        ]),
        store(&["--model"]),
        store(&["--backend"]).choices(choices),
        flag(&["--invoke"]),
        flag(&["--self-test"]),
        store(&["--record-surface"]),
        store(&["--evidence"]),
        store(&["--open-request"]),
    ];
    Box::leak(Box::new(Spec {
        prog: "bootstrap_canary.sh",
        usage: include_str!("../help/bootstrap_canary.usage"),
        help: include_str!("../help/bootstrap_canary.help"),
        args: Box::leak(args.into_boxed_slice()),
        subs: None,
    }))
}

fn load_json_file(path: &str) -> Res<Value> {
    let b = std::fs::read(path).map_err(|e| traceback(&crate::pathfmt::os_error(&e, path)))?;
    let t = decode_file_text(&b).map_err(|e| traceback(&format!("UnicodeDecodeError: {e}")))?;
    load_wire(&t).map_err(|e| traceback(&format!("json.decoder.JSONDecodeError: {e}")))
}

fn opt(t: Option<&str>) -> Option<String> {
    t.map(String::from)
}

#[path = "isolated_agy.rs"]
mod isolated_agy;

fn run(args: &[String]) -> Res<i32> {
    if args.first().is_some_and(|s| s == "--isolated-agy") {
        return isolated_agy::run(&args[1..]);
    }
    let spec = spec(backend_choices()?);
    let a = match argp::parse(spec, args) {
        Outcome::Ok(p) => p,
        Outcome::Exit(c) => return Ok(c),
    };
    if a.flag(21) {
        return Ok(self_test());
    }
    if let Some(v) = a.text(22).filter(|x| !x.is_empty()) {
        let evidence = a.text(23).filter(|x| !x.is_empty()).ok_or_else(|| Exit::msg("[canary] --record-surface 는 --evidence <testlog 경로> 가 필요하다"))?;
        // No default: the verified file does not name its harness, so a silent default recorded a Codex run as
        // claude_code rows (multi R6, 2026-12-12).
        let harness = a.text(11).filter(|x| !x.is_empty()).ok_or_else(|| Exit::msg("[canary] --record-surface 는 --provider <claude_code|codex_cli|agy> 가 필요하다(검증 파일에 하네스가 없다)"))?;
        let verified = load_json_file(v)?;
        let path = record_surface(&repo(), harness, &verified, evidence, a.text(24))?;
        println!("[canary] 권한면 실측 기록 → {path} (다음 렌더가 카드에 반영한다)");
        return Ok(0);
    }
    let vreq = a.text(7).filter(|x| !x.is_empty());
    let vres = a.text(8).filter(|x| !x.is_empty());
    let emit = a.text(9).filter(|x| !x.is_empty());
    let invoke = a.flag(20);
    if vreq.is_some() || vres.is_some() {
        if vreq.is_none() || vres.is_none() || invoke || emit.is_some() {
            return Ok(argp::error(
                spec,
                "--verify-request/--verify-result require both, without --invoke/--emit",
            ));
        }
        let request = load_json_file(vreq.unwrap())?;
        let result = load_json_file(vres.unwrap())?;
        let v = verify_result(&request, &result)?;
        println!("{}", dumps_pretty(&v));
        return Ok(if is_str(get(&v, "status"), "completed") {
            0
        } else {
            4
        });
    }
    let phase = a.text(3).unwrap_or("discovery").to_string();
    if phase == "caller" {
        let v = caller_plane_check(&repo(), a.text(4).unwrap_or("claude_code"));
        println!("{}", dumps_pretty(&v));
        return Ok(if is_str(get(&v, "status"), "completed") {
            0
        } else {
            4
        });
    }
    let Some(topology) = a.text(1).filter(|x| !x.is_empty()) else {
        return Err(Exit::msg(
            "[canary] --topology 필수(토폴로지는 인터뷰가 정한다 — 브랜치로 추론하지 않는다)",
        ));
    };
    let manifest = match a.text(2).filter(|x| !x.is_empty()) {
        Some(m) => m.to_string(),
        None => format!("{}/output/{topology}/manifest.yaml", repo()),
    };
    let int_or_none = |i: usize| a.int(i).map_or(Value::Null, Value::from);
    let opts = RequestOpts {
        max_turns: int_or_none(10),
        timeout_seconds: int_or_none(15),
        budget_source: opt(a.text(16)),
        model: opt(a.text(18)),
        backend: opt(a.text(19)),
        provider: a.text(11).unwrap_or("claude_code").to_string(),
        max_dispatches: a.int(12),
        sandbox_mode: opt(a.text(13)),
        permission_profile: opt(a.text(14)),
        phase: phase.clone(),
        target_role: a.text(5).unwrap_or("sub").to_string(),
        main_work_dir: opt(a.text(6)),
        reasoning_effort: opt(a.text(17)),
    };
    let req = build_request(topology, &manifest, &opts)?;
    let blob = format!("{}\n", dumps_pretty(&req));
    if let Some(e) = emit {
        std::fs::write(e, &blob).map_err(|err| traceback(&crate::pathfmt::os_error(&err, e)))?;
        println!(
            "[canary] request → {e} (max_turns={} timeout={}s · {})",
            display_opt(get(&req, "max_turns")),
            display_opt(get(&req, "timeout_seconds")),
            a.text(16).unwrap_or("None")
        );
    } else if !(invoke && matches!(phase.as_str(), "permissions" | "work")) {
        print!("{blob}");
    }
    if !invoke {
        return Ok(0);
    }
    let _ = std::io::stdout().flush();
    let base = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp = base.join(format!("tmp{}{n:x}.json", std::process::id()));
    std::fs::write(&tmp, &blob)
        .map_err(|e| traceback(&crate::pathfmt::os_error(&e, &tmp.display().to_string())))?;
    let launcher = scripts_dir().join("agent_control.sh").display().to_string();
    let tmps = tmp.display().to_string();
    let outcome = (|| -> Res<i32> {
        if matches!(phase.as_str(), "permissions" | "work") {
            let invoked = crate::proc::run(
                &[
                    "bash".into(),
                    launcher.clone(),
                    "invoke".into(),
                    "--request".into(),
                    tmps.clone(),
                ],
                None,
                None,
            )
            .map_err(|r| traceback(&r.0))?;
            let result = match crate::relay::pv::loads(&invoked.stdout) {
                Ok(r) => r,
                Err(_) => {
                    let v = dict(vec![
                        ("status", s("input-required")),
                        ("phase", s("inspect")),
                        (
                            "native_cli",
                            dict(vec![
                                ("status", s("unproven")),
                                ("returncode", Value::from(invoked.returncode as i64)),
                            ]),
                        ),
                        ("reason", s("NATIVE_RESULT_NOT_JSON")),
                        ("raw_stdout", s(&invoked.stdout)),
                        ("raw_stderr", s(&invoked.stderr)),
                    ]);
                    println!("{}", dumps_pretty(&v));
                    return Ok(4);
                }
            };
            let verification = verify_result(&req, &result)?;
            let done = is_str(get(&verification, "status"), "completed");
            println!(
                "{}",
                dumps_pretty(&dict(vec![
                    ("request", req.clone()),
                    ("native_result", result),
                    ("verification", verification)
                ]))
            );
            return Ok(if done { 0 } else { 4 });
        }
        let st = Command::new("bash")
            .args([&launcher, "invoke", "--request", &tmps])
            .status()
            .map_err(|e| traceback(&crate::pathfmt::os_error(&e, "bash")))?;
        use std::os::unix::process::ExitStatusExt;
        Ok(st.code().unwrap_or_else(|| -st.signal().unwrap_or(0)))
    })();
    let _ = std::fs::remove_file(&tmp);
    outcome
}

pub fn main(args: &[String]) -> i32 {
    crate::sysexit::run(run(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use role_contract::turn_budget::schema_cap_at;

    #[test]
    fn main_probe_requires_unique_identity_and_delete_registration() -> Result<(), String> {
        use agent_runtime_support::serde_json::json;
        let space = json!({"path":"/srv/test-canary", "level":"delete", "purpose":"regression-canary",
                           "source":"user", "reason":"fixture", "approval":"fixture"});
        let main = json!({"role":"main","node_id":"alpha","work_dir":"/srv/ws"});
        let manifest = json!({"self_role":"main","nodes":[main,{"role":"sub","node_id":"beta"}],
            "registered_external_spaces":{"alpha":[space],"beta":[space]}});
        let scratch = |m: &Value| main_scratch(m, Path::new("/srv/ws"));
        assert_eq!(scratch(&manifest)?.as_deref(), Some("/srv/test-canary"));
        let mut altered = manifest.clone();
        altered["registered_external_spaces"]["alpha"] = json!([]);
        assert_eq!(scratch(&altered)?, None);
        for (field, value) in [("level", "modify"), ("purpose", "model-root")] {
            let mut altered = manifest.clone();
            altered["registered_external_spaces"]["alpha"][0][field] = json!(value);
            assert_eq!(scratch(&altered)?, None);
        }
        for (field, value) in [
            ("role", "sub"),
            ("node_id", "beta"),
            ("work_dir", "/srv/other"),
        ] {
            let mut altered = manifest.clone();
            altered["nodes"][0][field] = json!(value);
            assert_eq!(scratch(&altered)?, None);
        }
        let mut altered = manifest.clone();
        altered["nodes"][1]["role"] = json!("main");
        assert_eq!(scratch(&altered)?, None);
        let mut altered = manifest.clone();
        altered["self_role"] = json!("sub");
        assert_eq!(scratch(&altered)?, None);
        let mut altered = manifest.clone();
        altered["registered_external_spaces"]["alpha"] = json!([space, space]);
        altered["registered_external_spaces"]["alpha"][1]["path"] = json!("/srv/other");
        assert!(scratch(&altered).is_err());
        for path in [
            "/srv/ws/inside",
            "/etc/system",
            "/srv/test;unsafe",
            "/srv/../ambiguous",
        ] {
            let mut altered = manifest.clone();
            altered["registered_external_spaces"]["alpha"][0]["path"] = json!(path);
            assert!(scratch(&altered).is_err());
        }
        Ok(())
    }

    #[test]
    fn agy_rules_bind_the_launcher_workspace_and_role() {
        let original = agent_runtime_support::serde_json::json!({"permissions":{"deny":["command(sudo *)"]}});
        for role in ["main", "sub"] {
            let mut staged = original.clone();
            stage_agy_canary(&mut staged, "/work/a.b", role).unwrap();
            let rules = staged["permissions"].as_object_mut().unwrap().remove("allow").unwrap();
            assert_eq!(staged, original);
            assert_eq!(rules.as_array().unwrap().len(), 2);
            for rule in rules.as_array().unwrap() {
                let pattern = rule.as_str().unwrap();
                assert!(pattern.starts_with("command(regex:^bash /work/a[.]b/skills/terraforming_node/scripts/harness_permission_probe[.]sh "));
                assert!(pattern.contains(role) && pattern.ends_with("$)"));
            }
        }
        for root in ["relative", "/a/../b", "/a b", "/a.*", "/a;b"] {
            assert!(stage_agy_canary(&mut original.clone(), root, "sub").is_err());
        }
    }

    #[test]
    fn budget_refusal_prints_its_message_and_read_failure_keeps_traceback_status() {
        let schema = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../schemas/agent-control-request.schema.json");
        let Err(refused) = schema_cap_at("missing_cap", &schema) else {
            panic!("an absent schema cap must be refused");
        };
        assert_eq!(
            failure(refused),
            Exit::Msg(format!(
                "[turn-budget] FAIL: 요청 스키마에서 missing_cap 상한을 읽지 못했다 — {}",
                schema.display()
            ))
        );

        let Err(unreadable) = schema_cap_at("max_turns", Path::new("\0")) else {
            panic!("a path with a NUL byte must be rejected");
        };
        assert_eq!(failure(unreadable), Exit::Code(1));
    }
}

pub(crate) fn stage_agy_directory(
    settings: &mut Value,
    workspace: &str,
    spaces: &[crate::registered_spaces::Space],
    stores: &[String],
) -> Result<bool, String> {
    use terraforming_runtime::agy_canary;
    let Some(root) = agy_canary::scratch(spaces, Path::new(workspace), stores)? else {
        return Ok(false);
    };
    let permissions = &mut settings["permissions"];
    for command in agy_canary::commands(root, "[0-9a-f]{32}") {
        let pattern = command.replace('.', "[.]");
        permissions["allow"].as_array_mut().ok_or("missing agy allow")?
            .push(s(&format!("command(regex:^{pattern}$)")));
        permissions["deny"].as_array_mut().ok_or("missing agy deny")?
            .push(s(&format!("command(regex:^{pattern}[[:space:]]+.+$)")));
    }
    Ok(true)
}

#[test]
fn agy_directory_commands_match_only_required_native_probes() {
    let ctx = crate::native_probes::Ctx {
        scratch: "/srv/test.a".into(),
        nonce: "abcdef01".repeat(4),
        topology: "single".into(),
        model_store: None,
    };
    let expected: Vec<_> = crate::native_probes::probes(&ctx).into_iter()
        .filter(|p| p.bundle == "required")
        .map(|p| p.command)
        .collect();
    assert_eq!(terraforming_runtime::agy_canary::commands(&ctx.scratch, &ctx.nonce).as_slice(), expected);
}

pub(crate) fn stage_agy_scoped(settings: &mut Value) -> Result<(), String> {
    let prefix = terraforming_runtime::agy_canary::SCOPED_PREFIX.replace('.', "[.]");
    // Require a non-dot character in every path component.
    let target = "(/[.]*[a-zA-Z0-9_-][a-zA-Z0-9_.-]*)+";
    for (key, suffix) in [("allow", ""), ("deny", "[^a-zA-Z0-9_./-][[:space:][:graph:][:cntrl:]]*")] {
        let rules = settings["permissions"][key].as_array_mut().ok_or("missing agy permissions")?;
        let rule = s(&format!("command(regex:^{prefix}{target}{suffix}$)"));
        if !rules.contains(&rule) {
            rules.push(rule);
        }
    }
    Ok(())
}

#[test]
fn scoped_rule_is_idempotent() {
    let mut settings = agent_runtime_support::serde_json::json!({"permissions":{"allow":[],"deny":["command(rm *)"]}});
    stage_agy_scoped(&mut settings).unwrap();
    let once = settings.clone();
    stage_agy_scoped(&mut settings).unwrap();
    assert_eq!(once, settings);
    assert_eq!(settings["permissions"]["deny"][0], "command(rm *)");
    assert_eq!(settings["permissions"]["allow"].as_array().unwrap().len(), 1);
}
