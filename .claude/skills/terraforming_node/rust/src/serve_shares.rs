//! Per-model serving shares of one node (plan_26120919 B2): `blackbox_session.sh share declare|clear|status`.
//!
//! The node declaration `serve_budget.env` arms the ETA watchdog with one floor for the whole node; with N models on one
//! node a trip cannot say which model caused it. Each model therefore declares its own share next to it, one file per
//! label under `<node_dir>/serve_shares/<label>.env`:
//!
//! ```text
//! share_mib = weights_mib + kv_mib + host_side_mib
//! Σ share_mib (live shares of the node) + mem_floor_mib  ≤  mem_total_mib
//! ```
//!
//! * `weights_mib` comes with its source (`formula:` before the first measurement, `measured:` after it).
//! * `host_side_mib` is what the KV clamp does not count (the ≈6 GiB host side observed with the two OCR models resident,
//!   2026-11-01). It is never a constant here: the caller passes the value **and** its source; a value without a source
//!   prefix (`measured:` · `declared:` · `derived:` · `formula:`) is refused.
//! * `mem_floor_mib` is read from the manifest (`host_safety.mem_floor_mib` + `mem_floor_source`, the one owner
//!   `role_contract::host_safety_floor`); `mem_total_mib` is the node's measured MemTotal the caller passes (the same input
//!   `declare-budget` takes).
//!
//! A declaration that would break the inequality is refused (exit 1) and recorded as `share_declare_rejected`; nothing is
//! written. Shares expire like the node declaration (`expires_epoch`); the watchdogs ignore an expired share, which makes
//! the attribution of a trip unresolved (all targets are killed and that is recorded) — the safe direction.
//!
//! The watchdogs read the files with [`read_live`] (`hostsafety::attribution`). Times are `--now` only.

use crate::bb::{self, Fail, R};
use crate::blackbox_session::{self as bs, MAX_TTL_S};
use crate::raise::Raised;
use agent_runtime_support::serde_json::{json, Value};

/// The directory under the node directory that holds one file per label.
pub const SHARES_DIR: &str = "serve_shares";
/// The accepted provenance prefixes of a `*_source` value (§결정론 규율 — 출처 표시).
pub const SOURCE_PREFIXES: [&str; 4] = ["measured:", "declared:", "derived:", "formula:"];
/// The formula every split is checked against, recorded verbatim in the events.
pub const SPLIT_FORMULA: &str =
    "sum(weights_mib+kv_mib+host_side_mib)+mem_floor_mib<=mem_total_mib";

/// One model's declared share.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    pub label: String,
    /// The container name the model serves in (exact match against `docker ps` names).
    pub container: String,
    pub weights_mib: i64,
    pub weights_source: String,
    pub kv_mib: i64,
    pub host_side_mib: i64,
    pub host_side_source: String,
    /// The serving's port on the host (the thermal attribution reads its `/metrics`); `None` = undeclared.
    pub port: Option<u16>,
    pub mem_total_mib: i64,
    pub mem_floor_mib: i64,
    pub mem_floor_source: String,
    pub expires_epoch: i64,
}

impl Share {
    pub fn share_mib(&self) -> i64 {
        self.weights_mib + self.kv_mib + self.host_side_mib
    }

    /// The file body (`KEY=VALUE` lines, never executed).
    pub fn render(&self, now: &str) -> String {
        let mut s = format!(
            "# easy-vllm per-model serving share (plan_26120919 B2) — watchdog attribution reads it; never sourced.\n# share_mib = weights({}) + kv({}) + host_side({}) = {} · {SPLIT_FORMULA} · issued {now}\nlabel={}\ncontainer={}\nshare_mib={}\nweights_mib={}\nweights_source={}\nkv_mib={}\nhost_side_mib={}\nhost_side_source={}\nmem_total_mib={}\nmem_floor_mib={}\nmem_floor_source={}\nexpires_epoch={}\n",
            self.weights_mib,
            self.kv_mib,
            self.host_side_mib,
            self.share_mib(),
            self.label,
            self.container,
            self.share_mib(),
            self.weights_mib,
            self.weights_source,
            self.kv_mib,
            self.host_side_mib,
            self.host_side_source,
            self.mem_total_mib,
            self.mem_floor_mib,
            self.mem_floor_source,
            self.expires_epoch
        );
        if let Some(p) = self.port {
            s.push_str(&format!("port={p}\n"));
        }
        s
    }

    /// Parses a file body. Every field is required except `port`; `share_mib` must equal the sum it is derived from (a
    /// hand-edited file whose parts and total disagree is refused, not repaired).
    pub fn parse(text: &str) -> Result<Share, String> {
        let mut kv: Vec<(String, String)> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                return Err(format!("not KEY=VALUE: {line}"));
            };
            let (k, v) = (k.trim(), v.trim());
            if kv.iter().any(|(n, _)| n == k) {
                return Err(format!("duplicate key {k}"));
            }
            if !value_ok(v) {
                return Err(format!("value of {k} outside [A-Za-z0-9._:/+-]{{1,128}}"));
            }
            kv.push((k.to_string(), v.to_string()));
        }
        let get = |k: &str| {
            kv.iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
                .ok_or_else(|| format!("missing {k}"))
        };
        let int = |k: &str| -> Result<i64, String> {
            let v = get(k)?;
            v.parse::<i64>()
                .ok()
                .filter(|n| *n >= 0)
                .ok_or_else(|| format!("{k} is not a non-negative integer: {v}"))
        };
        let port = match kv.iter().find(|(n, _)| n == "port") {
            None => None,
            Some((_, v)) => Some(
                v.parse::<u16>()
                    .ok()
                    .filter(|p| *p > 0)
                    .ok_or_else(|| format!("port is not 1..65535: {v}"))?,
            ),
        };
        let s = Share {
            label: get("label")?,
            container: get("container")?,
            weights_mib: int("weights_mib")?,
            weights_source: get("weights_source")?,
            kv_mib: int("kv_mib")?,
            host_side_mib: int("host_side_mib")?,
            host_side_source: get("host_side_source")?,
            port,
            mem_total_mib: int("mem_total_mib")?,
            mem_floor_mib: int("mem_floor_mib")?,
            mem_floor_source: get("mem_floor_source")?,
            expires_epoch: int("expires_epoch")?,
        };
        if int("share_mib")? != s.share_mib() {
            return Err(format!(
                "share_mib {} != weights+kv+host_side {}",
                int("share_mib")?,
                s.share_mib()
            ));
        }
        for (k, v) in [
            ("weights_source", &s.weights_source),
            ("host_side_source", &s.host_side_source),
        ] {
            if !source_ok(v) {
                return Err(format!(
                    "{k} has no provenance prefix ({SOURCE_PREFIXES:?}): {v}"
                ));
            }
        }
        Ok(s)
    }
}

fn value_ok(v: &str) -> bool {
    (1..=128).contains(&v.len())
        && v.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'/' | b'+' | b'-')
        })
}

/// A `*_source` value: one of [`SOURCE_PREFIXES`] followed by a non-empty reference.
pub fn source_ok(v: &str) -> bool {
    value_ok(v)
        && SOURCE_PREFIXES
            .iter()
            .any(|p| v.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
}

/// The checked split of one node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    pub mem_total_mib: i64,
    pub mem_floor_mib: i64,
    pub sum_share_mib: i64,
    /// `mem_total − mem_floor − Σ share` (≥ 0 when the split holds).
    pub headroom_mib: i64,
}

/// The split arithmetic: `Σ share_mib + mem_floor_mib ≤ mem_total_mib`. Every share must carry the same node facts
/// (`mem_total_mib`, `mem_floor_mib`) as the first; facts of two nodes or moments are never combined.
pub fn split(shares: &[Share]) -> Result<Split, String> {
    let Some(first) = shares.first() else {
        return Err("no share".into());
    };
    for s in shares {
        if s.mem_total_mib != first.mem_total_mib || s.mem_floor_mib != first.mem_floor_mib {
            return Err(format!(
                "share {} carries mem_total {}/mem_floor {} but {} carries {}/{} — different node facts are not combined",
                s.label, s.mem_total_mib, s.mem_floor_mib, first.label, first.mem_total_mib, first.mem_floor_mib
            ));
        }
    }
    let sum: i64 = shares.iter().map(Share::share_mib).sum();
    let headroom = first.mem_total_mib - first.mem_floor_mib - sum;
    if headroom < 0 {
        return Err(format!(
            "{SPLIT_FORMULA} fails: sum {sum} + floor {} = {} > total {} (over by {} MiB)",
            first.mem_floor_mib,
            sum + first.mem_floor_mib,
            first.mem_total_mib,
            -headroom
        ));
    }
    Ok(Split {
        mem_total_mib: first.mem_total_mib,
        mem_floor_mib: first.mem_floor_mib,
        sum_share_mib: sum,
        headroom_mib: headroom,
    })
}

pub fn shares_dir(node_dir: &str) -> String {
    bb::join(node_dir, SHARES_DIR)
}

fn share_path(node_dir: &str, label: &str) -> String {
    bb::join(&shares_dir(node_dir), &format!("{label}.env"))
}

/// The live shares of a node as of `now`: (shares, problems). An expired, unreadable or malformed file is not a share; it
/// is reported in the problems (the watchdog writes them into the attribution reason) and never silently skipped.
pub fn read_live(node_dir: &str, now: i64) -> (Vec<Share>, Vec<String>) {
    let dir = shares_dir(node_dir);
    let mut out = Vec::new();
    let mut problems = Vec::new();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return (out, problems);
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".env"))
        .collect();
    names.sort();
    for n in names {
        let path = bb::join(&dir, &n);
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| Share::parse(&t))
        {
            Ok(s) if s.expires_epoch <= now => {
                problems.push(format!("{n}: expired(expires_epoch={})", s.expires_epoch))
            }
            Ok(s) if format!("{}.env", s.label) != n => problems.push(format!(
                "{n}: label {} does not match the file name",
                s.label
            )),
            Ok(s) => out.push(s),
            Err(e) => problems.push(format!("{n}: {e}")),
        }
    }
    (out, problems)
}

// ── the command line (`blackbox_session.sh share …`) ─────────────────────────────────────────────────────────────

const USAGE: &str = "usage: blackbox_session.sh share declare --node-dir D --label L --container C --weights-mib N --weights-source S --kv-mib N --host-side-mib N --host-side-source S --mem-total-mib N --manifest M --ttl-s N --now ISO [--port P]\n       blackbox_session.sh share clear --node-dir D --label L --now ISO\n       blackbox_session.sh share status --node-dir D --now ISO";

fn opts(args: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut it = args.iter();
    while let Some(k) = it.next() {
        let Some(name) = k.strip_prefix("--") else {
            return Err(format!("unexpected argument {k}"));
        };
        let Some(v) = it.next() else {
            return Err(format!("{k} needs a value"));
        };
        if out.iter().any(|(n, _)| n == name) {
            return Err(format!("{k} given twice"));
        }
        out.push((name.to_string(), v.clone()));
    }
    Ok(out)
}

struct Opts(Vec<(String, String)>);
impl Opts {
    fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }
    fn req(&self, k: &str) -> R<String> {
        self.get(k)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
            .ok_or_else(|| Fail::Exit(format!("--{k} 가 필요하다\n{USAGE}")))
    }
    fn int(&self, k: &str) -> R<i64> {
        let v = self.req(k)?;
        v.parse::<i64>()
            .ok()
            .filter(|n| *n >= 0)
            .ok_or_else(|| Fail::Exit(format!("--{k} 는 0 이상의 정수여야 한다: {v}")))
    }
    fn only(&self, allowed: &[&str]) -> R<()> {
        match self.0.iter().find(|(n, _)| !allowed.contains(&n.as_str())) {
            Some((n, _)) => Err(Fail::Exit(format!("알 수 없는 옵션 --{n}\n{USAGE}"))),
            None => Ok(()),
        }
    }
}

fn record(node_dir: &str, rec: &Value) {
    if let Err(e) = bs::append_event(node_dir, rec) {
        eprintln!("⚠ 이벤트 기록 실패({}): {}", e.0, rec["kind"]);
    }
}

fn label_ok(l: &str) -> bool {
    (1..=64).contains(&l.len()) && bs::safe_id(l)
}

fn read_manifest_floor(path: &str) -> R<(i64, String)> {
    let bytes = std::fs::read(path).map_err(|e| Fail::Exit(format!("{path} 판독 실패: {e}")))?;
    let v = agent_runtime_support::yaml::from_slice(&bytes)
        .map_err(|e| Fail::Exit(format!("{path} YAML 판독 실패: {e}")))?;
    let (mib, src) =
        role_contract::host_safety_floor::read_mem_floor_mib(&v).map_err(Fail::Exit)?;
    let mib =
        i64::try_from(mib).map_err(|_| Fail::Exit(format!("mem_floor_mib 범위 밖: {mib}")))?;
    Ok((mib, src))
}

/// `share declare`: validates, checks the split against the other live shares under the node directory's lock, writes.
fn cmd_declare(o: &Opts) -> R<i32> {
    o.only(&[
        "node-dir",
        "label",
        "container",
        "weights-mib",
        "weights-source",
        "kv-mib",
        "host-side-mib",
        "host-side-source",
        "mem-total-mib",
        "manifest",
        "ttl-s",
        "now",
        "port",
    ])?;
    let node_dir = o.req("node-dir")?;
    let now = bs::parse_now(o.get("now"))?;
    let now_e = bs::epoch(&now)?;
    let label = o.req("label")?;
    let rejected = |why: String| -> Fail {
        record(
            &node_dir,
            &json!({"kind": "share_declare_rejected", "ts": now, "source": "blackbox_session",
                    "label": label, "reason": why, "formula": SPLIT_FORMULA}),
        );
        Fail::Exit(why)
    };
    if !label_ok(&label) {
        return Err(rejected(format!(
            "--label 은 [A-Za-z0-9._-]{{1,64}} 여야 한다: {label}"
        )));
    }
    let container = o.req("container")?;
    if !value_ok(&container) {
        return Err(rejected(format!("--container 문자셋 밖: {container}")));
    }
    let ttl = o.int("ttl-s")?;
    if ttl <= 0 || ttl > MAX_TTL_S {
        return Err(rejected(format!(
            "--ttl-s 는 1..={MAX_TTL_S} 여야 한다: {ttl}"
        )));
    }
    let port = match o.get("port") {
        None => None,
        Some(v) => Some(
            v.parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .ok_or_else(|| rejected(format!("--port 는 1..65535 여야 한다: {v}")))?,
        ),
    };
    let (mem_floor_mib, mem_floor_source) =
        read_manifest_floor(&o.req("manifest")?).map_err(|f| match f {
            Fail::Exit(m) => rejected(format!("manifest host_safety.mem_floor_mib: {m}")),
            other => other,
        })?;
    let share = Share {
        label: label.clone(),
        container,
        weights_mib: o.int("weights-mib")?,
        weights_source: o.req("weights-source")?,
        kv_mib: o.int("kv-mib")?,
        host_side_mib: o.int("host-side-mib")?,
        host_side_source: o.req("host-side-source")?,
        port,
        mem_total_mib: o.int("mem-total-mib")?,
        mem_floor_mib,
        mem_floor_source: mem_floor_source.clone(),
        expires_epoch: now_e + ttl,
    };
    for (k, v) in [
        ("--weights-source", &share.weights_source),
        ("--host-side-source", &share.host_side_source),
    ] {
        if !source_ok(v) {
            return Err(rejected(format!(
                "{k} 에 출처 접두({SOURCE_PREFIXES:?})가 없다: {v} — 출처 없는 값은 선언하지 않는다"
            )));
        }
    }
    // The manifest source is free text; the file keeps only its token form (spaces etc. become '_').
    let mut share = share;
    share.mem_floor_source = format!(
        "declared:manifest/{}",
        mem_floor_source
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || "._:/+-".contains(c) {
                c
            } else {
                '_'
            })
            .take(100)
            .collect::<String>()
    );
    let _lock = bs::lock_budget_dir(&node_dir, true)?;
    let (live, problems) = read_live(&node_dir, now_e);
    let mut all: Vec<Share> = live.into_iter().filter(|s| s.label != label).collect();
    if let Some(dup) = all.iter().find(|s| s.container == share.container) {
        return Err(rejected(format!(
            "container {} 는 이미 label={} 의 몫이다 — 한 컨테이너에 두 몫을 두면 귀속이 모호하다",
            share.container, dup.label
        )));
    }
    let co: Vec<String> = all.iter().map(|s| s.label.clone()).collect();
    all.push(share.clone());
    let sp = split(&all).map_err(|e| rejected(format!("분할 불성립: {e}")))?;
    std::fs::create_dir_all(shares_dir(&node_dir))
        .map_err(|e| Fail::Raise(Raised::os(&e, &shares_dir(&node_dir))))?;
    bb::write_atomic(&share_path(&node_dir, &label), &share.render(&now))?;
    record(
        &node_dir,
        &json!({"kind": "share_declare", "ts": now, "source": "blackbox_session", "label": label,
                "container": share.container, "share_mib": share.share_mib(), "weights_mib": share.weights_mib,
                "weights_source": share.weights_source, "kv_mib": share.kv_mib, "host_side_mib": share.host_side_mib,
                "host_side_source": share.host_side_source, "mem_total_mib": sp.mem_total_mib,
                "mem_floor_mib": sp.mem_floor_mib, "mem_floor_source": mem_floor_source, "sum_share_mib": sp.sum_share_mib,
                "headroom_mib": sp.headroom_mib, "co_resident": co, "ignored_share_files": problems,
                "expires_epoch": share.expires_epoch, "formula": SPLIT_FORMULA}),
    );
    println!("몫 선언: {}", share_path(&node_dir, &label));
    println!(
        "  share {} = weights {}({}) + kv {} + host_side {}({}) · Σ {} + floor {} ≤ total {} (여유 {} MiB) · 공존 {:?}",
        share.share_mib(),
        share.weights_mib,
        share.weights_source,
        share.kv_mib,
        share.host_side_mib,
        share.host_side_source,
        sp.sum_share_mib,
        sp.mem_floor_mib,
        sp.mem_total_mib,
        sp.headroom_mib,
        co
    );
    for p in problems {
        println!("  ⚠ 무시한 몫 파일: {p}");
    }
    Ok(0)
}

fn cmd_clear(o: &Opts) -> R<i32> {
    o.only(&["node-dir", "label", "now"])?;
    let node_dir = o.req("node-dir")?;
    let now = bs::parse_now(o.get("now"))?;
    let label = o.req("label")?;
    if !label_ok(&label) {
        return Err(Fail::Exit(format!(
            "--label 은 [A-Za-z0-9._-]{{1,64}} 여야 한다: {label}"
        )));
    }
    let _lock = bs::lock_budget_dir(&node_dir, false)?;
    let path = share_path(&node_dir, &label);
    let existed = match std::fs::remove_file(&path) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(Fail::Raise(Raised::os(&e, &path))),
    };
    record(
        &node_dir,
        &json!({"kind": "share_clear", "ts": now, "source": "blackbox_session", "label": label, "existed": existed}),
    );
    println!(
        "몫 회수: {path} ({})",
        if existed { "삭제" } else { "없음" }
    );
    Ok(0)
}

fn cmd_status(o: &Opts) -> R<i32> {
    o.only(&["node-dir", "now"])?;
    let node_dir = o.req("node-dir")?;
    let now = bs::parse_now(o.get("now"))?;
    let (live, problems) = read_live(&node_dir, bs::epoch(&now)?);
    let rows: Vec<Value> = live
        .iter()
        .map(|s| json!({"label": s.label, "container": s.container, "share_mib": s.share_mib(),
                        "weights_mib": s.weights_mib, "weights_source": s.weights_source, "kv_mib": s.kv_mib,
                        "host_side_mib": s.host_side_mib, "host_side_source": s.host_side_source,
                        "port": s.port, "expires_epoch": s.expires_epoch}))
        .collect();
    let sp = if live.is_empty() {
        Value::Null
    } else {
        match split(&live) {
            Ok(s) => {
                json!({"holds": true, "mem_total_mib": s.mem_total_mib, "mem_floor_mib": s.mem_floor_mib,
                            "sum_share_mib": s.sum_share_mib, "headroom_mib": s.headroom_mib})
            }
            Err(e) => json!({"holds": false, "reason": e}),
        }
    };
    println!(
        "{}",
        agent_runtime_support::json::python_default(&json!({
            "shares": rows, "split": sp, "formula": SPLIT_FORMULA, "ignored_share_files": problems,
        }))
    );
    Ok(if live.is_empty() { 3 } else { 0 })
}

/// `blackbox_session.sh share <declare|clear|status> …`.
pub fn main(argv: &[String]) -> i32 {
    let Some(op) = argv.first() else {
        eprintln!("{USAGE}");
        return 2;
    };
    if op == "-h" || op == "--help" {
        println!("{USAGE}");
        return 0;
    }
    let o = match opts(&argv[1..]) {
        Ok(o) => Opts(o),
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return 2;
        }
    };
    let r = match op.as_str() {
        "declare" => cmd_declare(&o),
        "clear" => cmd_clear(&o),
        "status" => cmd_status(&o),
        other => {
            eprintln!("알 수 없는 share 명령: {other}\n{USAGE}");
            return 2;
        }
    };
    bb::finish(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn share(label: &str, container: &str, w: i64, kv: i64, host: i64) -> Share {
        Share {
            label: label.into(),
            container: container.into(),
            weights_mib: w,
            weights_source: "formula:config".into(),
            kv_mib: kv,
            host_side_mib: host,
            host_side_source: "measured:testlog_26110118".into(),
            port: Some(8000),
            mem_total_mib: 124_608,
            mem_floor_mib: 10_240,
            mem_floor_source: "declared:manifest/field-verified".into(),
            expires_epoch: 2_000_000_000,
        }
    }

    #[test]
    fn split_holds_for_the_plan_cell_and_breaks_one_mib_over() {
        // plan_26120919 §4 cc-single-3 (GiB → MiB): weights 8+16+13, KV 12+14+16, host side 6 each.
        let gib = 1024;
        let a = share("qwen3-4b", "c-a", 8 * gib, 12 * gib, 6 * gib);
        let b = share("granite", "c-b", 16 * gib, 14 * gib, 6 * gib);
        let c = share("gpt-oss", "c-c", 13 * gib, 16 * gib, 6 * gib);
        let sp = split(&[a.clone(), b.clone(), c.clone()]).unwrap();
        assert_eq!(sp.sum_share_mib, 97 * gib);
        assert_eq!(sp.headroom_mib, 124_608 - 10_240 - 97 * gib);
        // exactly at the boundary holds, one MiB over is refused
        let exact = share("x", "c-x", 0, 0, sp.headroom_mib);
        assert_eq!(
            split(&[a.clone(), b.clone(), c.clone(), exact])
                .unwrap()
                .headroom_mib,
            0
        );
        let over = share("x", "c-x", 0, 0, sp.headroom_mib + 1);
        let e = split(&[a, b, c, over]).unwrap_err();
        assert!(e.contains("over by 1 MiB"), "{e}");
    }

    #[test]
    fn split_refuses_mixed_node_facts() {
        let a = share("a", "c-a", 1, 1, 1);
        let mut b = share("b", "c-b", 1, 1, 1);
        b.mem_total_mib += 1;
        assert!(split(&[a, b]).unwrap_err().contains("different node facts"));
        assert!(split(&[]).is_err());
    }

    #[test]
    fn render_parse_round_trip_and_tamper_refusal() {
        let s = share("qwen3-4b", "vllm-qwen", 8192, 12288, 6144);
        let text = s.render("2026-12-09T00:00:00Z");
        assert_eq!(Share::parse(&text).unwrap(), s);
        let tampered = text.replace("share_mib=26624", "share_mib=1");
        assert!(Share::parse(&tampered).unwrap_err().contains("share_mib"));
        let unsourced = text.replace(
            "host_side_source=measured:testlog_26110118",
            "host_side_source=6144",
        );
        assert!(Share::parse(&unsourced).unwrap_err().contains("provenance"));
        let dup = format!("{text}label=other\n");
        assert!(Share::parse(&dup).unwrap_err().contains("duplicate"));
    }

    #[test]
    fn source_prefix_is_required() {
        assert!(source_ok("measured:testlog_26110118"));
        assert!(source_ok("declared:human/h12"));
        assert!(!source_ok("measured:"));
        assert!(!source_ok("6144"));
        assert!(!source_ok("guess:6144"));
    }

    #[test]
    fn read_live_reports_expired_and_mismatched_files() {
        let dir = std::env::temp_dir().join(format!("serve_shares_{}", std::process::id()));
        let d = dir.to_string_lossy().into_owned();
        let sd = shares_dir(&d);
        std::fs::create_dir_all(&sd).unwrap();
        let live = share("a", "c-a", 1, 1, 1);
        let mut old = share("b", "c-b", 1, 1, 1);
        old.expires_epoch = 100;
        std::fs::write(share_path(&d, "a"), live.render("t")).unwrap();
        std::fs::write(share_path(&d, "b"), old.render("t")).unwrap();
        std::fs::write(bb::join(&sd, "c.env"), live.render("t")).unwrap();
        std::fs::write(bb::join(&sd, "d.env"), "garbage\n").unwrap();
        let (shares, problems) = read_live(&d, 1000);
        assert_eq!(shares, vec![live]);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems.iter().any(|p| p.starts_with("b.env: expired")));
        assert!(problems.iter().any(|p| p.starts_with("c.env: label a")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn declare_checks_the_split_and_records_refusals() {
        let dir = std::env::temp_dir().join(format!("serve_shares_cli_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_string_lossy().into_owned();
        let manifest = dir.join("manifest.yaml");
        std::fs::write(
            &manifest,
            "host_safety:\n  mem_floor_mib: 10240\n  mem_floor_source: field-verified(GB10 unified)\n",
        )
        .unwrap();
        let m = manifest.to_string_lossy().into_owned();
        let declare = |label: &str, container: &str, kv: &str, host_src: &str| -> i32 {
            let argv: Vec<String> = [
                "declare",
                "--node-dir",
                &d,
                "--label",
                label,
                "--container",
                container,
                "--weights-mib",
                "8192",
                "--weights-source",
                "formula:config.json",
                "--kv-mib",
                kv,
                "--host-side-mib",
                "6144",
                "--host-side-source",
                host_src,
                "--mem-total-mib",
                "124608",
                "--manifest",
                &m,
                "--ttl-s",
                "600",
                "--now",
                "2026-12-09T00:00:00Z",
                "--port",
                "8001",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect();
            main(&argv)
        };
        assert_eq!(
            declare("qwen", "vllm-qwen", "12288", "measured:testlog_26110118"),
            0
        );
        // the second model leaves exactly no headroom: holds
        let room = 124_608 - 10_240 - (8192 + 12288 + 6144) - (8192 + 6144);
        assert_eq!(
            declare(
                "granite",
                "vllm-granite",
                &room.to_string(),
                "measured:testlog_26110118"
            ),
            0
        );
        // a third one cannot fit, an unsourced host side is refused, a container is not shared
        assert_eq!(
            declare("gptoss", "vllm-gptoss", "1", "measured:testlog_26110118"),
            1
        );
        assert_eq!(declare("gptoss", "vllm-gptoss", "0", "6144"), 1);
        assert_eq!(declare("dup", "vllm-qwen", "0", "measured:x"), 1);
        let (live, problems) = read_live(&d, 1_796_774_400);
        assert_eq!(live.len(), 2, "{problems:?}");
        assert_eq!(split(&live).unwrap().headroom_mib, 0);
        assert!(live[0]
            .mem_floor_source
            .starts_with("declared:manifest/field-verified"));
        let events = std::fs::read_to_string(dir.join("events/2026-12.jsonl")).unwrap();
        assert_eq!(events.matches("\"share_declare\"").count(), 2, "{events}");
        assert_eq!(
            events.matches("\"share_declare_rejected\"").count(),
            3,
            "{events}"
        );
        // clear removes one; the files expire with their TTL
        assert_eq!(
            main(
                &[
                    "clear",
                    "--node-dir",
                    &d,
                    "--label",
                    "qwen",
                    "--now",
                    "2026-12-09T00:00:01Z"
                ]
                .map(String::from)
            ),
            0
        );
        assert_eq!(read_live(&d, 1_796_774_400).0.len(), 1);
        assert_eq!(read_live(&d, 1_796_774_400 + 600).0.len(), 0, "expired");
        assert_eq!(main(&["bogus".to_string()]), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
