//! `library_access.py` — issue/revoke the library access point (ssh forced-command gateway) of a Sub's wiki-desk.
//!
//! The library (`__llm-wiki`) is one, on the Main; access points are N. A Sub gets one librarian command, not a shell:
//! `command="<repo>/skills/wiki-desk/rust/target/release/wiki-desk-gateway --node <node_id>",restrict <sub key>`. `--apply`/`--revoke`
//! change the Main's authorized_keys and need the human approval transcript (`--approved-by`, HITL every time).
//! Exit: 0 success · 2 input error · 3 blocked (preflight failure · approval missing) · 1 uncaught exception of the original.

use crate::pyhelp::{dict, dumps_unicode, get, s, str_of, truthy, type_name};
use crate::argp::{self, flag, store, Outcome, Spec, HELP};
use crate::proc;
use crate::py;
use crate::raise::Raised;
use agent_runtime_support::yaml;
use agent_runtime_support::{
    json,
    serde_json::{json, Map, Value},
};
use std::path::{Path, PathBuf};

pub const GATEWAY_REL: &str = "skills/wiki-desk/rust/target/release/wiki-desk-gateway";
const WIKI_CLI_REL: &str = "skills/wiki-desk/rust/target/release/wiki-desk";
pub const KEY_NAME: &str = "wiki_desk_ed25519";
pub const KNOWN_HOSTS_NAME: &str = "wiki_desk_known_hosts";
pub const MARKER: &str = "wiki-desk-gateway:";
pub const HOST_KEY: &str = "/etc/ssh/ssh_host_ed25519_key.pub";
pub const SSH_HARDENING: [&str; 15] = [
    "-F",
    "/dev/null",
    "-o",
    "BatchMode=yes",
    "-o",
    "ConnectTimeout=8",
    "-o",
    "StrictHostKeyChecking=yes",
    "-o",
    "IdentitiesOnly=no",
    "-o",
    "ForwardAgent=no",
    "-o",
    "ClearAllForwardings=yes",
    "-o",
];
const SSH_LAST: &str = "RequestTTY=no";
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_BLOCKED: i32 = 3;

/// Why the program stops: a `Blocked` reason (exit 3) or an exception the original lets escape (exit 1).
pub enum Stop {
    Blocked(String),
    Raised(Raised),
}
impl From<Raised> for Stop {
    fn from(r: Raised) -> Self {
        Stop::Raised(r)
    }
}

pub fn repo() -> PathBuf {
    crate::owner::parents("library_access.sh", 3)
}

/// The ssh transport (replaceable in the self-test, like the original's module-level `_ssh`).
pub type Ssh<'a> = &'a dyn Fn(&Value, &str, Option<&str>) -> Result<proc::Completed, Raised>;

pub fn real_ssh(sub: &Value, remote: &str, stdin: Option<&str>) -> Result<proc::Completed, Raised> {
    let mut argv: Vec<String> = vec!["ssh".into()];
    argv.extend(SSH_HARDENING.iter().map(|x| x.to_string()));
    argv.push(SSH_LAST.into());
    argv.push(format!(
        "{}@{}",
        display_opt(get(sub, "ssh_user")),
        display_opt(get(sub, "host"))
    ));
    argv.push(remote.into());
    proc::run(&argv, stdin, Some(60))
}

fn not_dict(v: &Value) -> Raised {
    Raised::new(
        "AttributeError",
        &format!("'{}' object has no attribute 'get'", type_name(v)),
    )
}

fn nodes(man: &Value, node_id: &str) -> Result<(Value, Value), Stop> {
    let list = match get(man, "nodes") {
        Some(v) if truthy(v) => match v {
            Value::Array(l) => l.clone(),
            other => {
                return Err(Stop::Raised(Raised::new(
                    "TypeError",
                    &format!("'{}' object is not iterable", type_name(other)),
                )))
            }
        },
        _ => vec![],
    };
    for n in &list {
        if !n.is_object() {
            return Err(not_dict(n).into());
        }
    }
    let role = |n: &Value, r: &str| n.get("role").and_then(Value::as_str) == Some(r);
    let main = list.iter().find(|n| role(n, "main")).cloned();
    let subs: Vec<&Value> = list.iter().filter(|n| role(n, "sub")).collect();
    let id_of = |n: &Value| match get(n, "node_id") {
        Some(v) if truthy(v) => v.clone(),
        _ => s("sub"),
    };
    let mut sub = subs
        .iter()
        .find(|n| id_of(n).as_str() == Some(node_id))
        .map(|n| (*n).clone());
    if sub.is_none() && node_id == "sub" && subs.len() == 1 {
        sub = Some(subs[0].clone());
    }
    let (Some(main), Some(sub)) = (main, sub) else {
        return Err(Stop::Blocked(format!(
            "manifest nodes 에서 main/sub({node_id}) 를 찾지 못했다"
        )));
    };
    for (n, who) in [(&main, "main"), (&sub, node_id)] {
        for k in ["host", "ssh_user", "work_dir"] {
            if !present(get(n, k)) {
                return Err(Stop::Blocked(format!(
                    "manifest nodes[{who}].{k} 가 비었다"
                )));
            }
        }
    }
    Ok((main, sub))
}

fn nonspace_run(t: &str) -> bool {
    !t.is_empty() && !t.chars().any(char::is_whitespace)
}
fn executable_elf(path: &Path) -> bool {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;

    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return false;
    }
    let mut magic = [0; 4];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok()
        && &magic == b"\x7fELF"
}
fn home_of(l: &str) -> Option<&str> {
    let r = l.strip_prefix("HOME=")?;
    if r.starts_with('/') && nonspace_run(r) {
        Some(r)
    } else {
        None
    }
}

fn tail_chars(t: &str, n: usize) -> String {
    let c: Vec<char> = t.chars().collect();
    c[c.len().saturating_sub(n)..].iter().collect()
}

/// Both sides' preflight; every missing piece is reported at once (facts dict in the original's key order).
pub fn preflight(sub: &Value, repo: &Path, ssh: Ssh) -> Result<Map<String, Value>, Raised> {
    let mut reasons: Vec<String> = vec![];
    let mut facts = Map::new();
    for (fact, rel) in [
        ("main_gateway", GATEWAY_REL),
        ("main_wiki_desk", WIKI_CLI_REL),
    ] {
        let path = repo.join(rel);
        let ready = executable_elf(&path);
        facts.insert(fact.into(), if ready { json!(path) } else { Value::Null });
        if !ready {
            reasons.push(format!(
                "메인 wiki-desk 실행 ELF 부재/비정상: {} — build_rust_packages.sh 선행",
                path.display()
            ));
        }
    }
    for tool in ["flock", "rsync", "rrsync"] {
        if proc::which(tool).is_none() {
            reasons.push(format!("메인에 {tool} 가 없다(동시성·반입 규정 집행 불가)"));
        }
    }
    if !repo.join("__llm-wiki").join("contract.json").is_file() {
        reasons.push(
            "메인 서고가 초기화되지 않았다(__llm-wiki/contract.json 부재 · wiki-desk init 선행)"
                .into(),
        );
    }
    let sub_cli = shquote(&format!(
        "{}/{WIKI_CLI_REL}",
        display_opt(get(sub, "work_dir"))
    ));
    let probe = format!(
        r#"tool={sub_cli}; if [[ -f "$tool" && -x "$tool" ]] && IFS= read -r -N 4 magic < "$tool" && [[ "$magic" = $'\177ELF' ]]; then echo wiki-desk-ok; fi; command -v rsync >/dev/null && echo rsync-ok; printf 'HOME=%s\n' "$HOME""#
    );
    let r = ssh(sub, &format!("bash -lc {}", shquote(&probe)), None)?;
    if r.returncode != 0 {
        reasons.push(format!(
            "서브에 ssh 로 닿지 못했다(rc={}): {}",
            r.returncode,
            tail_chars(r.stderr.trim(), 200)
        ));
    } else {
        let out = &r.stdout;
        let ready = out.lines().any(|line| line == "wiki-desk-ok");
        facts.insert("sub_wiki_desk".into(), json!(ready));
        if !ready {
            reasons
                .push("서브 wiki-desk 실행 ELF 부재/비정상 — build_rust_packages.sh 선행".into());
        }
        if !out.contains("rsync-ok") {
            reasons.push("서브에 rsync 가 없다(반입 불가)".into());
        }
        let h = out.split('\n').find_map(home_of);
        facts.insert("sub_home".into(), json!(h));
        if h.is_none() {
            reasons.push("서브 HOME 을 읽지 못했다".into());
        }
    }
    facts.insert("blocked".into(), json!(reasons));
    Ok(facts)
}

fn is_node_id(id: &str) -> bool {
    let c: Vec<char> = id.chars().collect();
    let first = |x: char| x.is_ascii_lowercase() || x.is_ascii_digit();
    !c.is_empty()
        && c.len() <= 63
        && first(c[0])
        && c[1..].iter().all(|&x| first(x) || x == '_' || x == '-')
}

/// One authorized_keys line — only values that cannot carry shell metacharacters.
pub fn gateway_line(repo: &Path, node_id: &str, pubkey: &str) -> Result<String, String> {
    if !is_node_id(node_id) || node_id == "main" {
        return Err(format!("node_id 형식 오류: {}", crate::bb::repr(node_id)));
    }
    let parts = pubkey.split_whitespace().collect::<Vec<_>>();
    if parts.len() < 2 || parts[0] != "ssh-ed25519" {
        return Err("서브 공개키가 ed25519 한 줄이 아니다".into());
    }
    let path = repo.join(GATEWAY_REL);
    let path = path
        .to_str()
        .ok_or("게이트웨이 명령 경로가 UTF-8 이 아니다")?;
    if path.contains(['"', '\'', '\\', '\r', '\n']) {
        return Err("게이트웨이 명령 경로에 인용 문자가 있다".into());
    }
    let cmd = format!("{} --node {node_id}", shquote(path));
    Ok(format!(
        "command=\"{cmd}\",restrict {} {} {MARKER}{node_id}",
        parts[0], parts[1]
    ))
}

/// Drop the line with the same marker (if any) and append `line`; `None` = revoke (drop only).
pub fn replace_marked(text: &str, node_id: &str, line: Option<&str>) -> String {
    let marker = format!("{MARKER}{node_id}");
    let mut kept: Vec<String> = py::splitlines(text)
        .into_iter()
        .filter(|l| !l.trim_end_matches(char::is_whitespace).ends_with(&marker))
        .collect();
    if let Some(l) = line {
        kept.push(l.to_string());
    }
    let nl = if kept.is_empty() { "" } else { "\n" };
    format!("{}{nl}", kept.join("\n"))
}

/// Replace the YAML top-level `key:` block (until the next top-level key) by appending `block`; comments and other keys stay.
pub fn replace_top_block(text: &str, key: &str, block: Option<&str>) -> String {
    let mut out: Vec<String> = vec![];
    let mut skipping = false;
    let head = format!("{key}:");
    for ln in py::splitlines(text) {
        if ln.starts_with(&head) {
            skipping = true;
            continue;
        }
        if skipping && (ln.starts_with(' ') || ln.starts_with('\t') || ln.trim().is_empty()) {
            continue;
        }
        skipping = false;
        out.push(ln);
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    let body = format!("{}\n", out.join("\n"));
    match block {
        Some(b) if !b.is_empty() => format!("{body}\n{b}"),
        _ => body,
    }
}

pub fn key_name(node_id: &str, virtual_: bool) -> String {
    if virtual_ {
        format!("wiki_desk_{node_id}_ed25519")
    } else {
        KEY_NAME.into()
    }
}

fn display_opt(value: Option<&Value>) -> String {
    value.map_or_else(|| "None".to_owned(), str_of)
}

fn present(value: Option<&Value>) -> bool {
    value.is_some_and(truthy)
}

fn key_err(k: &str) -> Raised {
    Raised::new("KeyError", &crate::bb::repr(k))
}
fn idx<'a>(d: &'a Value, k: &str) -> Result<&'a Value, Raised> {
    get(d, k).ok_or_else(|| key_err(k))
}

pub fn main_library_block(main: &Value, aps: &Map<String, Value>) -> Result<String, Raised> {
    let mut lines = vec![
        "library:   # 서고 접근자(wiki-desk) — 메인은 local · 서브 접근점은 library_access.sh 가 발급한다(plan_26101912)".to_string(),
        "  transport: local".into(),
        "  wiki_dir: __llm-wiki".into(),
        format!("  repo_root: {}", dumps_unicode(idx(main, "work_dir")?)),
    ];
    if !aps.is_empty() {
        lines.push("  access_points:".into());
        let mut ids: Vec<_> = aps.iter().map(|(k, _)| k).collect();
        ids.sort_unstable();
        for nid in ids {
            let ap = aps.get(nid).expect("key present");
            lines.push(format!("    {nid}:"));
            lines.push(format!(
                "      identity_file: {}",
                dumps_unicode(idx(ap, "identity_file")?)
            ));
            lines.push(format!(
                "      known_hosts: {}",
                dumps_unicode(idx(ap, "known_hosts")?)
            ));
            if present(get(ap, "host_of")) {
                lines.push(format!(
                    "      host_of: {}",
                    display_opt(get(ap, "host_of"))
                ));
            }
        }
    }
    Ok(format!("{}\n", lines.join("\n")))
}

pub fn sub_library_block(main: &Value, node_id: &str, ap: &Value) -> Result<String, Raised> {
    Ok(format!(
        "{}\n",
        [
            "library:   # 서고 접근자 — 메인 서고에 ssh 강제명령 게이트웨이로 닿는다(경로만 다름 · 메인이 발급 · plan_26101912)".to_string(),
            "  transport: ssh".into(),
            format!("  host: {}", dumps_unicode(idx(main, "host")?)),
            format!("  user: {}", dumps_unicode(idx(main, "ssh_user")?)),
            format!("  repo_root: {}", dumps_unicode(idx(main, "work_dir")?)),
            "  wiki_dir: __llm-wiki".into(),
            format!("  identity_file: {}", dumps_unicode(idx(ap, "identity_file")?)),
            format!("  known_hosts: {}", dumps_unicode(idx(ap, "known_hosts")?)),
            format!("  node_id: {node_id}"),
        ]
        .join("\n")
    ))
}

/// `shlex.quote`.
pub fn shquote(t: &str) -> String {
    if t.is_empty() {
        return "''".into();
    }
    let safe = t
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c));
    if safe {
        t.to_string()
    } else {
        format!("'{}'", t.replace('\'', "'\"'\"'"))
    }
}

fn read_text(p: &Path) -> Result<String, Raised> {
    let b = std::fs::read(p).map_err(|e| Raised::os(&e, &p.display().to_string()))?;
    String::from_utf8(b).map_err(|e| {
        Raised::new(
            "UnicodeDecodeError",
            &format!("'utf-8' codec can't decode bytes: {e}"),
        )
    })
}
fn write_text(p: &Path, t: &str) -> Result<(), Raised> {
    std::fs::write(p, t).map_err(|e| Raised::os(&e, &p.display().to_string()))
}

fn load_yaml(p: &Path) -> Result<Value, Raised> {
    let b = std::fs::read(p).map_err(|e| Raised::os(&e, &p.display().to_string()))?;
    let v = yaml::from_slice(&b).map_err(|e| Raised::yaml(&e))?;
    Ok(if truthy(&v) {
        v
    } else {
        Value::Object(Map::new())
    })
}

pub struct Args {
    pub topology: String,
    pub node: String,
    pub plan: bool,
    pub revoke: bool,
    pub approved_by: Option<String>,
    pub host_of: Option<String>,
}

fn rel(repo: &Path, p: &Path) -> String {
    p.strip_prefix(repo)
        .map(|x| x.display().to_string())
        .unwrap_or_default()
}

/// The library root: the manifest's `library.repo_root` when that holds an initialised library and this checkout
/// does not; otherwise this checkout.
pub fn library_root(man: &Value, repo: &Path) -> PathBuf {
    let own = repo.join("__llm-wiki").join("contract.json").is_file();
    let named = get(man, "library")
        .and_then(|l| get(l, "repo_root"))
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.join("__llm-wiki").join("contract.json").is_file());
    match named {
        Some(p) if !own => p,
        _ => repo.to_path_buf(),
    }
}

pub fn run(a: &Args, repo: &Path, ssh: Ssh) -> Result<i32, Stop> {
    let man_path = repo.join("output").join(&a.topology).join("manifest.yaml");
    let man = load_yaml(&man_path)?;
    if !man.is_object() {
        return Err(not_dict(&man).into());
    }
    let mut aps: Map<String, Value> = match get(&man, "library") {
        Some(l) if truthy(l) => {
            if !matches!(l, Value::Object(_)) {
                return Err(not_dict(l).into());
            }
            match get(l, "access_points") {
                Some(Value::Object(d)) => d.clone(),
                Some(x) if truthy(x) => {
                    return Err(Raised::new("TypeError", "access_points is not a mapping").into())
                }
                _ => Map::new(),
            }
        }
        _ => Map::new(),
    };
    let host_of: Option<String> = match a.host_of.as_deref().filter(|x| !x.is_empty()) {
        Some(h) => Some(h.to_string()),
        None if a.revoke => aps
            .get(&a.node)
            .filter(|x| truthy(x))
            .and_then(|ap| get(ap, "host_of"))
            .filter(|x| truthy(x))
            .map(str_of),
        None => None,
    };
    let virtual_ = host_of.is_some();
    if virtual_ && host_of.as_deref() == Some(a.node.as_str()) {
        return Err(Stop::Blocked("--host-of 는 다른 실노드여야 한다".into()));
    }
    let (main, sub) = nodes(&man, host_of.as_deref().unwrap_or(&a.node))?;
    // The library is one (on the Main); a checkout without its own (the multi worktree) reaches the one its manifest
    // names, and the gateway line, preflight and repo_root follow it (2026-12-12 multi R6: the worktree issued nothing).
    let lib_root = library_root(&man, repo);
    let mut main = main;
    if lib_root != repo {
        if let Value::Object(m) = &mut main {
            m.insert("work_dir".into(), json!(lib_root.display().to_string()));
        }
    }
    let repo = lib_root.as_path();
    if a.plan {
        let facts = preflight(&sub, repo, ssh)?;
        let blocked = facts
            .get("blocked")
            .and_then(Value::as_array)
            .is_some_and(|reasons| !reasons.is_empty());
        let will = vec![
            "서브 전용 키 생성(없으면) · 공개키 회수".to_string(),
            "메인 호스트 키 → 서브 known_hosts".into(),
            format!("메인 authorized_keys 강제명령 줄({MARKER}{})", a.node),
            format!("manifest library 블록: {}", rel(repo, &man_path)),
        ];
        let out = json!({"mode":"plan", "node_id":a.node, "preflight":facts, "will":will});
        println!("{}", json::pretty(&out));
        return Ok(if blocked { EXIT_BLOCKED } else { 0 });
    }
    let approved = a.approved_by.clone().unwrap_or_default();
    if approved.trim().is_empty() {
        return Err(Stop::Blocked(
            "메인 authorized_keys 변경은 사람 승인 전사(--approved-by)가 있어야 한다(HITL · D11)"
                .into(),
        ));
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let ak = Path::new(&home).join(".ssh").join("authorized_keys");
    if a.revoke {
        if ak.is_file() {
            write_text(&ak, &replace_marked(&read_text(&ak)?, &a.node, None))?;
        }
        let gone = aps
            .shift_remove(&a.node)
            .filter(truthy)
            .unwrap_or(Value::Object(Map::new()));
        if virtual_ {
            let kf = match get(&gone, "identity_file") {
                Some(x) if truthy(x) => str_of(x),
                _ => format!("~/.ssh/{}", key_name(&a.node, true)),
            };
            let r = ssh(
                &sub,
                &format!("rm -f {} {}", shquote(&kf), shquote(&format!("{kf}.pub"))),
                None,
            )?;
            if r.returncode != 0 {
                return Err(Stop::Blocked(format!(
                    "가상 접근점 키 삭제 실패: {}",
                    tail_chars(r.stderr.trim(), 200)
                )));
            }
        }
        let block = main_library_block(&main, &aps)?;
        write_text(
            &man_path,
            &replace_top_block(&read_text(&man_path)?, "library", Some(&block)),
        )?;
        let out = json!({"mode":"revoke", "node_id":a.node, "approved_by":approved});
        println!("{}", json::python_default(&out));
        return Ok(0);
    }
    let facts = preflight(&sub, repo, ssh)?;
    if let Some(reasons) = facts
        .get("blocked")
        .and_then(Value::as_array)
        .filter(|reasons| !reasons.is_empty())
    {
        let reasons: Vec<_> = reasons.iter().filter_map(Value::as_str).collect();
        return Err(Stop::Blocked(reasons.join("; ")));
    }
    let home_sub = facts
        .get("sub_home")
        .and_then(Value::as_str)
        .unwrap_or("None");
    let key = format!("{home_sub}/.ssh/{}", key_name(&a.node, virtual_));
    let r = ssh(
        &sub,
        &format!(
            "umask 077; mkdir -p ~/.ssh; test -f {} || ssh-keygen -q -t ed25519 -N '' -C {} -f {}; cat {}",
            shquote(&key),
            shquote(&format!("{MARKER}{}", a.node)),
            shquote(&key),
            shquote(&format!("{key}.pub"))
        ),
        None,
    )?;
    if r.returncode != 0 {
        return Err(Stop::Blocked(format!(
            "서브 키 생성·회수 실패: {}",
            tail_chars(r.stderr.trim(), 200)
        )));
    }
    let pub_lines = py::splitlines(r.stdout.trim());
    let Some(pubkey) = pub_lines.last().cloned() else {
        return Err(Raised::new("IndexError", "list index out of range").into());
    };
    let hk_path = Path::new(HOST_KEY);
    if !hk_path.is_file() {
        return Err(Stop::Blocked(format!("메인 호스트 키가 없다: {HOST_KEY}")));
    }
    let hk_text = read_text(hk_path)?;
    let hk = hk_text.split_whitespace().collect::<Vec<_>>();
    if hk.len() < 2 {
        return Err(Raised::new("IndexError", "list index out of range").into());
    }
    let kh = format!("{home_sub}/.ssh/{KNOWN_HOSTS_NAME}");
    let q = shquote(&kh);
    let main_host = display_opt(get(&main, "host"));
    let r = ssh(
        &sub,
        &format!("umask 077; touch {q}; grep -v -F {} {q} > {q}.tmp || true; cat >> {q}.tmp; mv {q}.tmp {q}", shquote(&format!("{main_host} "))),
        Some(&format!("{main_host} {} {}\n", hk[0], hk[1])),
    )?;
    if r.returncode != 0 {
        return Err(Stop::Blocked(format!(
            "서브 known_hosts 기록 실패: {}",
            tail_chars(r.stderr.trim(), 200)
        )));
    }
    let line = gateway_line(repo, &a.node, &pubkey).map_err(Stop::Blocked)?;
    if let Some(parent) = ak.parent() {
        if !parent.is_dir() {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(parent)
                .map_err(|e| Raised::os(&e, &parent.display().to_string()))?;
        }
    }
    let before = if ak.is_file() {
        read_text(&ak)?
    } else {
        String::new()
    };
    write_text(&ak, &replace_marked(&before, &a.node, Some(&line)))?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&ak, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| Raised::os(&e, &ak.display().to_string()))?;
    }
    let mut ap = vec![("identity_file", s(&key)), ("known_hosts", s(&kh))];
    if let Some(h) = &host_of {
        ap.push(("host_of", s(h)));
    }
    let ap = dict(ap);
    aps.insert(a.node.clone(), ap.clone());
    let block = main_library_block(&main, &aps)?;
    write_text(
        &man_path,
        &replace_top_block(&read_text(&man_path)?, "library", Some(&block)),
    )?;
    if let Some(h) = &host_of {
        let out = json!({
            "mode": "apply",
            "node_id": a.node,
            "host_of": h,
            "approved_by": approved,
            "authorized_keys_marker": format!("{MARKER}{}", a.node),
            "virtual_library_block": sub_library_block(&main, &a.node, &ap)?,
        });
        println!("{}", json::pretty(&out));
        return Ok(0);
    }
    let out = json!({
        "mode": "apply",
        "node_id": a.node,
        "approved_by": approved,
        "preflight": facts,
        "authorized_keys_marker": format!("{MARKER}{}", a.node),
        "next": "render_sub_env.sh --topology <t>(메인 값 파일에 access_points 를 싣는다) → sync_to_sub.sh --overlay-only → 서브 scan_node --assemble-sub-manifest(library ssh 블록 파생) → render_sub_env --verify-sub-assembly → 서브 --confirm-sub-manifest (sub_agent_env.md §서브 manifest 자기조립)",
    });
    println!("{}", json::pretty(&out));
    Ok(0)
}

fn self_test(repo: &Path) -> i32 {
    let mut ok = true;
    let mut chk = |c: bool, what: &str| {
        println!("{}{}", if c { "  [PASS] " } else { "  [FAIL] " }, what);
        ok = ok && c;
    };
    {
        let base = std::env::temp_dir().join(format!("library-root-{}", std::process::id()));
        let (lib, wt) = (base.join("lib"), base.join("wt"));
        let made = std::fs::create_dir_all(lib.join("__llm-wiki")).is_ok()
            && std::fs::write(lib.join("__llm-wiki").join("contract.json"), "{}").is_ok()
            && std::fs::create_dir_all(&wt).is_ok();
        let man = json!({"library": {"repo_root": lib.display().to_string()}});
        let named = library_root(&man, &wt);
        let own = library_root(&man, &lib);
        let absent = library_root(&json!({"library": {"repo_root": wt.display().to_string()}}), &wt);
        let _ = std::fs::remove_dir_all(&base);
        chk(
            made && named == lib && own == lib && absent == wt,
            "★서고 없는 체크아웃(multi 워크트리)은 manifest library.repo_root 의 단일 서고로 발급한다(2026-12-12)",
        );
    }
    let pubk = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIexample host";
    let line = gateway_line(repo, "sub", pubk).unwrap_or_default();
    chk(
        line.contains(&format!("{GATEWAY_REL} --node sub\",restrict"))
            && line.contains(",restrict ssh-ed25519 ")
            && line.ends_with(&format!("{MARKER}sub")),
        "강제명령 줄 = command + restrict + 마커",
    );
    chk(
        line.contains(" --node sub\""),
        "node_id 는 메인이 줄에 묶는다",
    );
    for bad in ["main", "Sub", "a;rm", ""] {
        chk(
            gateway_line(repo, bad, pubk).is_err(),
            &format!("잘못된 node_id 거부: {}", crate::bb::repr(bad)),
        );
    }
    chk(
        gateway_line(repo, "sub", "ssh-rsa AAAA x").is_err(),
        "ed25519 외 키 거부",
    );
    let ak =
        "ssh-ed25519 AAAA me@main\ncommand=\"x\",restrict ssh-ed25519 OLD wiki-desk-gateway:sub\n";
    let new = replace_marked(ak, "sub", Some(&line));
    chk(
        new.matches(&format!("{MARKER}sub")).count() == 1
            && !new.contains("OLD")
            && new.contains("me@main"),
        "같은 마커 줄만 교체(멱등) · 남의 줄 보존",
    );
    let gone = replace_marked(&new, "sub", None);
    chk(
        !gone.contains(&format!("{MARKER}sub")) && gone.contains("me@main"),
        "회수 = 그 줄만 삭제",
    );
    let y = "self_role: main\n# 주석\nlibrary:\n  transport: old\n  wiki_dir: x\nnodes:\n  - role: main\n";
    let out = replace_top_block(y, "library", Some("library:\n  transport: local\n"));
    chk(
        !out.contains("transport: old")
            && out.contains("# 주석")
            && out.contains("nodes:\n  - role: main")
            && out.trim_end().ends_with("transport: local"),
        "manifest library 블록만 교체(주석·다른 키 보존)",
    );
    let main = dict(vec![
        ("host", s("203.0.113.10")),
        ("ssh_user", s("u")),
        ("work_dir", s("/w/r")),
    ]);
    let blk = sub_library_block(
        &main,
        "sub",
        &dict(vec![
            ("identity_file", s("/h/.ssh/k")),
            ("known_hosts", s("/h/.ssh/kh")),
        ]),
    )
    .unwrap_or_default();
    let lib = yaml::from_str(&blk)
        .ok()
        .and_then(|v| v.get("library").cloned());
    let want = dict(vec![
        ("transport", s("ssh")),
        ("host", s("203.0.113.10")),
        ("user", s("u")),
        ("repo_root", s("/w/r")),
        ("wiki_dir", s("__llm-wiki")),
        ("identity_file", s("/h/.ssh/k")),
        ("known_hosts", s("/h/.ssh/kh")),
        ("node_id", s("sub")),
    ]);
    chk(lib.as_ref() == Some(&want), "서브 library 블록 = wiki-desk accessor.rs 스키마(transport·host·user·repo_root·wiki_dir·identity_file·known_hosts·node_id)");
    let fake_sub = dict(vec![
        ("ssh_user", s("u")),
        ("host", s("h")),
        ("work_dir", s("/w/sub")),
    ]);
    for (out, want) in [
        ("rsync-ok\nHOME=/h\n", "서브 wiki-desk 실행 ELF 부재/비정상"),
        ("wiki-desk-ok\nHOME=/h\n", "서브에 rsync 가 없다"),
        ("wiki-desk-ok\nrsync-ok\n", "서브 HOME 을 읽지 못했다"),
    ] {
        let fake = move |_: &Value, _: &str, _: Option<&str>| {
            Ok(proc::Completed {
                returncode: 0,
                stdout: out.to_string(),
                stderr: String::new(),
            })
        };
        let blocked = preflight(&fake_sub, repo, &fake)
            .ok()
            .and_then(|f| f.get("blocked").cloned());
        let hit = blocked
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|reason| reason.contains(want))
            });
        chk(
            hit,
            &format!("사전검사 차단 사유: {want} ({})", out.split_whitespace().collect::<Vec<_>>()[0]),
        );
    }
    let fine = |_: &Value, _: &str, _: Option<&str>| {
        Ok(proc::Completed {
            returncode: 0,
            stdout: "wiki-desk-ok\nrsync-ok\nHOME=/h\n".into(),
            stderr: String::new(),
        })
    };
    let blocked = preflight(&fake_sub, repo, &fine)
        .ok()
        .and_then(|f| f.get("blocked").cloned());
    let none_sub = blocked
        .as_ref()
        .and_then(Value::as_array)
        .is_some_and(|items| {
            !items
                .iter()
                .filter_map(Value::as_str)
                .any(|reason| reason.contains("서브"))
        });
    chk(none_sub, "서브 조건 충족 → 서브 쪽 차단 사유 없음");
    chk(
        key_name("sub", false) == KEY_NAME && key_name("sub2", true) == "wiki_desk_sub2_ed25519",
        "가상 접근점 키 이름 = node_id 별",
    );
    let mut aps = Map::new();
    aps.insert(
        "sub".into(),
        dict(vec![("identity_file", s("/k")), ("known_hosts", s("/kh"))]),
    );
    aps.insert(
        "sub2".into(),
        dict(vec![
            ("identity_file", s("/k2")),
            ("known_hosts", s("/kh")),
            ("host_of", s("sub")),
        ]),
    );
    let mb = main_library_block(&dict(vec![("work_dir", s("/w/r"))]), &aps).unwrap_or_default();
    chk(
        mb.contains("    sub2:\n")
            && mb.contains("      host_of: sub\n")
            && mb.matches("host_of").count() == 1,
        "가상 접근점은 host_of 출처를 남긴다(실노드는 없음)",
    );
    println!(
        "[library_access] self-test {}",
        if ok { "PASS" } else { "FAIL" }
    );
    if ok {
        0
    } else {
        1
    }
}

pub static SPEC: Spec = Spec {
    prog: "library_access.sh",
    usage: include_str!("../help/library_access.usage"),
    help: include_str!("../help/library_access.help"),
    args: &[
        HELP,
        store(&["--topology"]).choices(&["single", "multi"]),
        store(&["--node"]),
        flag(&["--plan"]).group(1),
        flag(&["--apply"]).group(1),
        flag(&["--revoke"]).group(1),
        flag(&["--self-test"]).group(1),
        store(&["--approved-by"]),
        store(&["--host-of"]),
    ],
    subs: None,
};

pub fn main(args: &[String]) -> i32 {
    let p = match argp::parse(&SPEC, args) {
        Outcome::Ok(p) => p,
        Outcome::Exit(c) => return c,
    };
    let repo = repo();
    if p.flag(6) {
        return self_test(&repo);
    }
    let topology = p.text(1).unwrap_or("");
    if topology.is_empty() || !(p.flag(3) || p.flag(4) || p.flag(5)) {
        argp::print_usage_stderr(&SPEC);
        return EXIT_USAGE;
    }
    let a = Args {
        topology: topology.to_string(),
        node: p.text(2).unwrap_or("sub").to_string(),
        plan: p.flag(3),
        revoke: p.flag(5),
        approved_by: p.text(7).map(String::from),
        host_of: p.text(8).map(String::from),
    };
    match run(&a, &repo, &real_ssh) {
        Ok(c) => c,
        Err(Stop::Blocked(m)) => {
            eprintln!("[library_access] BLOCKED: {m}");
            EXIT_BLOCKED
        }
        Err(Stop::Raised(r)) => crate::raise::exit(&r),
    }
}
