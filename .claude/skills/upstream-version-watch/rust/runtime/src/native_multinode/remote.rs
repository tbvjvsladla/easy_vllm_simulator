//! The fixed sub-node runner (`native_remote`): what the `Ssh` runner of `native_multinode_serve` executes on the Sub, one
//! operation per ssh call. It replaces the `python3 -c BOOT REMOTE` program the port still sent byte for byte (plan_26111615
//! pass 3 — no Python on the Sub for harness work). Protocol unchanged: argv `-` (request on stdin) or the request itself,
//! base64 of a JSON object `{op, root, run_id, marker, created_by, …}`; one JSON line on stdout (`sort_keys`) and exit 0, or
//! one stderr line and exit 3 (`die`). Operations and refusals are the original's: `init` · `put` · `run` · `start` ·
//! `stop` · `text` · `tree` · `gpu` · `ports` · `exists` · `remove_owned_tree`; the owned-root and marker checks guard every
//! mutating operation, and every path is resolved beneath the run root.
//! The Multi readiness query has its own read-only frame and consults the fixed local owner entry.

use super::*;
use crate::shell_json::{Field, ShellJson};
use agent_runtime_support::json;
use agent_runtime_support::pyjson::LoadError;
use agent_runtime_support::serde_json::{json, Value};
use role_contract::native_install;
use std::fmt::Write as _;

fn die(m: impl std::fmt::Display) -> ! {
    let _ = writeln!(std::io::stderr(), "{m}");
    std::process::exit(3)
}

fn emit(value: Value) {
    let text = frame_text(value, json::python_default);
    let mut o = std::io::stdout();
    let _ = writeln!(o, "{text}");
    let _ = o.flush();
}

fn frame_text(mut value: Value, layout: fn(&Value) -> String) -> String {
    value.sort_all_objects();
    let text = layout(&value);
    // Both sides of the wire use ensure_ascii, including DEL and UTF-16 pairs.
    let mut ascii = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch < '\u{7f}' {
            ascii.push(ch);
        } else {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                write!(ascii, "\\u{unit:04x}").expect("writing to a String");
            }
        }
    }
    ascii
}

pub(super) fn request_payload(fields: Value) -> String {
    b64(frame_text(fields, json::tight).as_bytes())
}

pub(super) fn marker(run_id: &str, created_by: &str) -> Vec<u8> {
    let mut bytes = frame_text(
        json!({"run_id": run_id, "created_by": created_by}),
        json::tight,
    )
    .into_bytes();
    bytes.push(b'\n');
    bytes
}

pub(super) fn read_frame(text: &str) -> Result<ShellJson, LoadError> {
    ShellJson::text(text)
}

pub(super) fn member<'a>(row: Field<'a>, key: &str) -> Option<Field<'a>> {
    match row {
        Field::Native(value) => value.get(key).map(Field::Native),
        Field::Historical(value) => dget(value, key).map(Field::Historical),
    }
}

pub(super) fn string(field: Option<Field<'_>>) -> Option<String> {
    field?.string().map(std::borrow::Cow::into_owned)
}

pub(super) fn integer(field: Option<Field<'_>>) -> Option<i64> {
    match field? {
        Field::Native(Value::Number(number)) => number.as_i64(),
        Field::Native(Value::String(text)) => text.trim().parse().ok(),
        Field::Historical(value) => as_i64(Some(value)),
        _ => None,
    }
}

pub(super) fn display(field: Option<Field<'_>>) -> String {
    match field {
        Some(Field::Historical(value)) => py_str(Some(value)),
        Some(field) => field.display(),
        None => "None".into(),
    }
}

pub(super) fn items(field: Option<Field<'_>>) -> impl Iterator<Item = Field<'_>> {
    field.and_then(Field::array).into_iter().flatten()
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for ch in bytes.chunks(4) {
        let pad = ch.iter().rev().take_while(|&&b| b == b'=').count();
        if pad > 2 || ch[..4 - pad].contains(&b'=') {
            return None;
        }
        let mut n = 0u32;
        for (i, &b) in ch.iter().enumerate() {
            n |= if i < 4 - pad { val(b)? } else { 0 } << (18 - 6 * i as u32);
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

struct Req {
    fields: ShellJson,
    root: String,
    rid: String,
    marker: String,
    created: String,
}
impl Req {
    fn get(&self, key: &str) -> Option<Field<'_>> {
        member(self.fields.root(), key)
    }

    fn s(&self, k: &str) -> String {
        string(self.get(k)).unwrap_or_else(|| die(format!("KeyError: '{k}'")))
    }
    fn want(&self) -> Vec<u8> {
        marker(&self.rid, &self.created)
    }
    fn under_rel(&self, rel: Option<Field<'_>>) -> PathBuf {
        let rel = string(rel).unwrap_or_else(|| die("bad-relative-path"));
        if rel.is_empty() || rel.starts_with('/') {
            die("bad-relative-path");
        }
        let b = resolve_nonstrict(Path::new(&self.root), 0);
        let p = resolve_nonstrict(&Path::new(&self.root).join(&rel), 0);
        if p.strip_prefix(&b).is_err() {
            die("escape");
        }
        p
    }
    fn owned_root(&self) {
        let root = Path::new(&self.root);
        if root.file_name().and_then(|n| n.to_str()) != Some(self.rid.as_str()) || is_symlink(root) || !root.is_dir() || ismount(root) {
            die("bad-root");
        }
        if std::fs::read(root.join(&self.marker)).ok().as_deref() != Some(self.want().as_slice()) {
            die("bad-marker");
        }
    }
}

fn ints(field: Option<Field<'_>>) -> Vec<i64> {
    items(field)
        .filter_map(|item| integer(Some(item)))
        .collect()
}

fn ok() -> Value {
    json!({"ok": true})
}

fn serve_op(q: &Req) -> Value {
    let root = Path::new(&q.root);
    match q.s("op").as_str() {
        "init" => {
            if lexists(root) {
                die("root-exists");
            }
            let parent = root.parent().unwrap_or(Path::new("/"));
            if q.get("ensure_parent").is_some_and(Field::truthy) {
                let _ = mkdir_mode(parent, 0o700, true);
            }
            if !parent.is_dir() || is_symlink(parent) {
                die("bad-parent");
            }
            mkdir_mode(root, 0o700, false).unwrap_or_else(|e| die(e));
            std::fs::write(root.join(&q.marker), q.want()).unwrap_or_else(|e| die(e));
            ok()
        }
        "put" => {
            q.owned_root();
            let p = q.under_rel(q.get("rel"));
            if lexists(&p) {
                die("put-exists");
            }
            if let Some(par) = p.parent() {
                mkdir_mode(par, 0o700, true).unwrap_or_else(|e| die(e));
            }
            let data =
                b64_decode(&q.s("data")).unwrap_or_else(|| die("binascii.Error: invalid base64"));
            let mode = integer(q.get("mode")).unwrap_or_else(|| die("KeyError: 'mode'")) as u32;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .custom_flags(libc::O_NOFOLLOW)
                .mode(mode)
                .open(&p)
                .unwrap_or_else(|e| die(e));
            f.write_all(&data).unwrap_or_else(|e| die(e));
            ok()
        }
        "run" => {
            let argv: Vec<String> = items(q.get("argv"))
                .filter_map(|item| string(Some(item)))
                .collect();
            if argv.is_empty() {
                die("empty argv");
            }
            let timeout = integer(q.get("timeout")).unwrap_or(30).max(0) as u64;
            match run_cmd(&argv, timeout, None) {
                Cmd::Done(rc, out, err) => json!({"rc": rc, "out": out, "err": err}),
                Cmd::Timeout => die("bounded-timeout"),
                Cmd::NotFound => die(format!("FileNotFoundError: {}", argv[0])),
                Cmd::Other(e) => die(e),
            }
        }
        "start" => {
            q.owned_root();
            let log_rel = q.s("log_rel");
            let _ = q.under_rel(q.get("log_rel"));
            let argv: Vec<String> = items(q.get("argv"))
                .filter_map(|item| string(Some(item)))
                .collect();
            let node = q.s("node");
            let role = q.s("role");
            match Local::new(&q.root, &node).start(&argv, &log_rel, &role) {
                Ok(i) => i.frame(),
                Err(e) => die(format!("starttime(process exited at start): {}", e.msg())),
            }
        }
        "stop" => {
            let identity = q
                .get("identity")
                .unwrap_or_else(|| die("KeyError: 'identity'"));
            let get = |key| member(identity, key);
            let pid = integer(get("pid")).unwrap_or_else(|| die("bad pid"));
            let pgid = integer(get("pgid")).unwrap_or_else(|| die("bad pgid"));
            let start = display(get("starttime"));
            let wait = integer(q.get("wait")).unwrap_or(0).max(0) as u64;
            match stop_process(
                pid,
                pgid,
                &start,
                wait,
                q.get("pid_only").is_some_and(Field::truthy),
            ) {
                Ok(status) => json!({
                    "node": display(get("node")),
                    "role": display(get("role")),
                    "pid": pid,
                    "term_status": status,
                    "starttime_match": true,
                }),
                Err(e) => die(e),
            }
        }
        "text" => {
            let p = q.under_rel(q.get("rel"));
            let b = std::fs::read(&p).unwrap_or_else(|e| die(e));
            json!({"text": String::from_utf8_lossy(&b)})
        }
        "tree" => {
            let rows: Vec<_> = tree(&ints(q.get("pids")), &ints(q.get("pgids")))
                .iter()
                .map(ProcRow::frame)
                .collect();
            json!({"processes": rows})
        }
        "gpu" => match gpu_query() {
            Ok(processes) => json!({"processes": processes}),
            Err(e) => die(e),
        },
        "ports" => match ports_query() {
            Ok(ports) => json!({"ports": ports}),
            Err(e) => die(e),
        },
        "exists" => json!({"exists": lexists(root)}),
        "remove_owned_tree" => {
            q.owned_root();
            if let Err(e) = safe_remove_owned_tree(root, &q.rid) {
                die(e.msg());
            }
            if lexists(root) {
                die("remaining");
            }
            ok()
        }
        _ => die("bad-op"),
    }
}

/// `native_remote -` (request on stdin) or `native_remote <request>`.
pub fn main(args: &[String]) -> i32 {
    let raw = match args.first().map(String::as_str) {
        Some("-") => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).unwrap_or_else(|e| die(e));
            s
        }
        Some(x) => x.to_string(),
        None => die("usage: native_remote -|<base64 request>"),
    };
    let bytes =
        b64_decode(raw.trim()).unwrap_or_else(|| die("binascii.Error: invalid base64 request"));
    let text = String::from_utf8(bytes).unwrap_or_else(|_| die("request is not UTF-8"));
    let fields = read_frame(&text).unwrap_or_else(|_| die("request is not JSON"));
    if string(member(fields.root(), "op")).as_deref() == Some("multi_readiness") {
        let request = json::from_str_unique(&text).unwrap_or_else(|error| die(error));
        emit(multi_readiness(&request).unwrap_or_else(|error| die(error)));
        return 0;
    }
    let s = |k: &str| {
        string(member(fields.root(), k)).unwrap_or_else(|| die(format!("KeyError: '{k}'")))
    };
    let q = Req {
        root: s("root"),
        rid: s("run_id"),
        marker: s("marker"),
        created: s("created_by"),
        fields,
    };
    emit(serve_op(&q));
    0
}

fn multi_readiness(request: &Value) -> std::io::Result<Value> {
    use native_install::{fail, require};
    let field = |key: &str| {
        request[key]
            .as_str()
            .ok_or_else(|| fail(format!("missing Multi readiness field: {key}")))
    };
    let campaign = field("campaign")?;
    let cell = field("cell")?;
    let run = field("run_id")?;
    let endpoint = field("endpoint")?;
    let image = field("image_tag")?;
    let rank = request["rank"]
        .as_u64()
        .ok_or_else(|| fail("missing Multi readiness rank"))?;
    require(
        [campaign, cell, run].into_iter().all(is_run_id)
            && endpoint.len() <= 256
            && is_host(endpoint)
            && image.len() <= 256
            && !image.is_empty(),
        "invalid Multi readiness request",
    )?;
    let executable = std::env::current_exe()?;
    let relative = Path::new(SUB_REMOTE_REL);
    let workspace = executable
        .ancestors()
        .nth(relative.components().count())
        .filter(|base| base.join(relative) == executable)
        .ok_or_else(|| fail("use the installed fixed worker route for Multi readiness"))?;
    let (_, root) = native_install::multi_owner()?;
    native_install::private_root(&root)?;
    let entry = root.join(native_install::ENTRY);
    native_install::elf(&entry, Some(&root))?;
    let output = std::process::Command::new(entry)
        .current_dir(&root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C.UTF-8")
        .arg("multi-readiness")
        .arg(workspace)
        .args([
            "sub",
            &rank.to_string(),
            endpoint,
            campaign,
            cell,
            run,
            image,
        ])
        .stdin(std::process::Stdio::null())
        .output()?;
    require(
        output.status.success(),
        format!(
            "owner rejected Multi readiness: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    )?;
    json::from_slice_unique(&output.stdout).map_err(|error| fail(error.to_string()))
}
