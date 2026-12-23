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
//!   2026-11-01). It is declared once, with its source, in [`HOST_SIDE_MIB`]/[`HOST_SIDE_SOURCE`]; launchers ask
//!   `share defaults` for it and pass the value **and** its source; a value without a source prefix (`measured:` ·
//!   `declared:` · `derived:` · `formula:`) is refused.
//! * A concurrent cell (`campaign.yaml#concurrent_cells.<cell>`) is declared at once by `share declare-cell`
//!   ([`plan_cell`]): all its shares or none; a cell that does not fit is refused with class `vram_infeasible`.
//! * The renew loop (`renew-loop --share-label L`) pushes the share's expiry with the node declaration's ([`renew`]).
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
/// The provenance grammar and the host side are declared once in `role_contract::serve_share` (the campaign validator
/// and `campaign_init --concurrent-set` read the same items); re-exported here under their historical names.
pub use role_contract::serve_share::{source_ok, HOST_SIDE_MIB, HOST_SIDE_SOURCE, SOURCE_PREFIXES};
use role_contract::serve_share::value_ok;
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

const USAGE: &str = "usage: blackbox_session.sh share declare --node-dir D --label L --container C --weights-mib N --weights-source S --kv-mib N --host-side-mib N --host-side-source S --mem-total-mib N (--manifest M | --mem-floor-mib N --mem-floor-source S) --ttl-s N --now ISO [--port P]\n       blackbox_session.sh share declare-cell --node-dir D --campaign C.yaml --cell ID --configs-dir D --envs-dir D --mem-total-mib N (--manifest M | --mem-floor-mib N --mem-floor-source S) --ttl-s N --now ISO [--container-key K] [--port-key K]\n       blackbox_session.sh share renew --node-dir D --label L --ttl-s N --now ISO\n       blackbox_session.sh share clear --node-dir D --label L --now ISO\n       blackbox_session.sh share clear-cell --node-dir D --campaign C.yaml --cell ID --now ISO\n       blackbox_session.sh share derive-gmu --campaign C.yaml --cell ID --label L --configs-dir D --envs-dir D --mem-total-mib N --free-mib N --free-source S [--node-dir D --now ISO]\n       blackbox_session.sh share status --node-dir D --now ISO [--label L]\n       blackbox_session.sh share defaults --field host_side_mib|host_side_source\n       blackbox_session.sh share release --node-dir D --label L --now ISO\n       blackbox_session.sh share coresident --node-dir D --label L --now ISO\n       blackbox_session.sh share select-procs --script S (--container C | --token T) [--self PID]  < ps -eo pid= -o args=";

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

/// The manifest source is free text; a share file keeps only its token form (spaces etc. become '_').
fn manifest_source_token(src: &str) -> String {
    format!(
        "declared:manifest/{}",
        src.chars()
            .map(|c| if c.is_ascii_alphanumeric() || "._:/+-".contains(c) {
                c
            } else {
                '_'
            })
            .take(100)
            .collect::<String>()
    )
}

/// The node floor of a declaration: `--manifest M` (its `host_safety.mem_floor_mib`, the one owner) or — for a node that
/// has no manifest of its own, the multi Sub, whose floor the main manifest declares (lockstep topology) —
/// `--mem-floor-mib N --mem-floor-source S` with a provenance prefix. Exactly one of the two forms; the source is never
/// dropped. Returns (MiB, token-form source).
fn node_floor(o: &Opts) -> R<(i64, String)> {
    match (o.get("manifest"), o.get("mem-floor-mib"), o.get("mem-floor-source")) {
        (Some(m), None, None) => {
            let (mib, src) = read_manifest_floor(m)
                .map_err(|f| match f {
                    Fail::Exit(e) => Fail::Exit(format!("manifest host_safety.mem_floor_mib: {e}")),
                    other => other,
                })?;
            Ok((mib, manifest_source_token(&src)))
        }
        (None, Some(_), Some(src)) => {
            let mib = o.int("mem-floor-mib")?;
            if !source_ok(src) {
                return Err(Fail::Exit(format!(
                    "--mem-floor-source 에 출처 접두({SOURCE_PREFIXES:?})가 없다: {src}"
                )));
            }
            Ok((mib, src.to_string()))
        }
        _ => Err(Fail::Exit(format!(
            "노드 바닥은 --manifest 하나 또는 --mem-floor-mib + --mem-floor-source 쌍 하나로만 준다\n{USAGE}"
        ))),
    }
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
        "mem-floor-mib",
        "mem-floor-source",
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
    let (mem_floor_mib, mem_floor_source) = node_floor(o).map_err(|f| match f {
        Fail::Exit(m) => rejected(m),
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
    o.only(&["node-dir", "now", "label"])?;
    let node_dir = o.req("node-dir")?;
    let now = bs::parse_now(o.get("now"))?;
    let (mut live, problems) = read_live(&node_dir, bs::epoch(&now)?);
    // `--label L`: only that share (exit 3 when it is not live) — a launcher asks whether a cell already declared it.
    if let Some(l) = o.get("label") {
        live.retain(|s| s.label == l);
    }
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

// ── the host-side declaration, renewal and the concurrent cell ──────────────────────────────────────────────────

// HOST_SIDE_MIB / HOST_SIDE_SOURCE: declared once in `role_contract::serve_share` (re-exported at the top of this file).

/// The class a refused cell declaration carries (the explorer's stop reason of a split that cannot hold).
pub const CELL_REFUSAL_CLASS: &str = "vram_infeasible";
/// The class of a cell whose inputs could not be read (nothing is computed from a guess).
pub const CELL_INPUT_CLASS: &str = "cell_input_missing";

fn cmd_defaults(o: &Opts) -> R<i32> {
    o.only(&["field"])?;
    match o.req("field")?.as_str() {
        "host_side_mib" => println!("{HOST_SIDE_MIB}"),
        "host_side_source" => println!("{HOST_SIDE_SOURCE}"),
        other => {
            eprintln!("알 수 없는 --field {other} (host_side_mib|host_side_source)\n{USAGE}");
            return Ok(2);
        }
    }
    Ok(0)
}

/// Pushes the expiry of a live share to `now + ttl_s` (the renew loop's turn). A missing or expired share is never
/// revived — the declaration that let the model in has lapsed, and only a new `declare` re-checks the split.
pub fn renew(node_dir: &str, label: &str, now: &str, ttl_s: i64) -> Result<Share, String> {
    if !label_ok(label) {
        return Err(format!("label 문자셋 밖: {label}"));
    }
    if ttl_s <= 0 || ttl_s > MAX_TTL_S {
        return Err(format!("ttl 은 1..={MAX_TTL_S} 여야 한다: {ttl_s}"));
    }
    let now_e = bs::epoch(now).map_err(|f| match f {
        Fail::Exit(m) => m,
        _ => format!("--now 판독 불가: {now}"),
    })?;
    let _lock = bs::lock_budget_dir(node_dir, false).map_err(|r| r.0)?;
    let path = share_path(node_dir, label);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
    let mut s = Share::parse(&text).map_err(|e| format!("{path}: {e}"))?;
    if s.expires_epoch <= now_e {
        return Err(format!(
            "{path}: 이미 만료됐다(expires_epoch={}) — 만료된 몫은 되살리지 않는다(새 declare 가 분할을 다시 판정한다)",
            s.expires_epoch
        ));
    }
    s.expires_epoch = now_e + ttl_s;
    bb::write_atomic(&path, &s.render(now)).map_err(|r| r.0)?;
    Ok(s)
}

fn cmd_renew(o: &Opts) -> R<i32> {
    o.only(&["node-dir", "label", "ttl-s", "now"])?;
    let node_dir = o.req("node-dir")?;
    let now = bs::parse_now(o.get("now"))?;
    let label = o.req("label")?;
    let ttl = o.int("ttl-s")?;
    match renew(&node_dir, &label, &now, ttl) {
        Ok(s) => {
            record(
                &node_dir,
                &json!({"kind": "share_renew", "ts": now, "source": "blackbox_session", "label": label,
                        "expires_epoch": s.expires_epoch}),
            );
            println!("몫 갱신: {label} expires_epoch={}", s.expires_epoch);
            Ok(0)
        }
        Err(why) => {
            record(
                &node_dir,
                &json!({"kind": "share_renew_rejected", "ts": now, "source": "blackbox_session", "label": label,
                        "reason": why}),
            );
            Err(Fail::Exit(why))
        }
    }
}

/// One model of a concurrent cell with the facts its share is computed from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellInput {
    /// The triplet name — the share label and the attribution unit.
    pub model: String,
    pub container: String,
    pub port: Option<u16>,
    pub weights_mib: i64,
    pub weights_source: String,
    /// The rendered `--kv-cache-memory-bytes` of the triplet, in MiB (rounded up).
    pub kv_mib: i64,
    /// The campaign's planned split for the model, derived `weights_mib + kv_declared_mib + host_side_mib` from the
    /// declaration (recorded against the computed share; not a second budget and never hand-written).
    pub vram_split_mib: Option<i64>,
}

/// The node facts a cell is checked against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellNode {
    pub node_budget_mib: i64,
    pub mem_total_mib: i64,
    pub mem_floor_mib: i64,
    pub mem_floor_source: String,
    pub host_side_mib: i64,
    pub host_side_source: String,
    pub expires_epoch: i64,
}

/// A refused cell: the class and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellRefusal {
    pub class: &'static str,
    pub reason: String,
}

fn infeasible(reason: String) -> CellRefusal {
    CellRefusal {
        class: CELL_REFUSAL_CLASS,
        reason,
    }
}

fn missing(reason: String) -> CellRefusal {
    CellRefusal {
        class: CELL_INPUT_CLASS,
        reason,
    }
}

/// The deterministic split of a concurrent cell: every model's share is `weights + kv + host_side`, and the cell holds
/// only when `Σ cell shares ≤ node_budget_mib` and, with the other live shares of the node (`others`, labels of this cell
/// excluded — a re-declaration replaces), `Σ shares + mem_floor ≤ mem_total` ([`split`]). All or nothing: one model that
/// does not fit refuses the whole cell ([`CELL_REFUSAL_CLASS`]); the split is re-declared by a person.
pub fn plan_cell(
    inputs: &[CellInput],
    node: &CellNode,
    others: &[Share],
) -> Result<(Vec<Share>, Split), CellRefusal> {
    if inputs.is_empty() {
        return Err(missing("셀에 모델이 없다".into()));
    }
    if !source_ok(&node.host_side_source) {
        return Err(missing(format!(
            "host_side 출처 접두({SOURCE_PREFIXES:?})가 없다: {}",
            node.host_side_source
        )));
    }
    let mut shares: Vec<Share> = Vec::new();
    for i in inputs {
        if !label_ok(&i.model) {
            return Err(missing(format!("모델 이름이 label 문자셋 밖이다: {}", i.model)));
        }
        if !value_ok(&i.container) {
            return Err(missing(format!("{}: 컨테이너 이름 문자셋 밖: {}", i.model, i.container)));
        }
        if !source_ok(&i.weights_source) {
            return Err(missing(format!(
                "{}: weights_source 출처 접두({SOURCE_PREFIXES:?})가 없다: {}",
                i.model, i.weights_source
            )));
        }
        if shares.iter().any(|s| s.label == i.model) {
            return Err(missing(format!("모델 {} 가 셀에 두 번 있다", i.model)));
        }
        if let Some(s) = shares
            .iter()
            .chain(others.iter().filter(|o| !inputs.iter().any(|x| x.model == o.label)))
            .find(|s| s.container == i.container)
        {
            return Err(missing(format!(
                "컨테이너 {} 를 {} 와 {} 가 함께 쓴다 — 귀속이 모호하다",
                i.container, s.label, i.model
            )));
        }
        shares.push(Share {
            label: i.model.clone(),
            container: i.container.clone(),
            weights_mib: i.weights_mib,
            weights_source: i.weights_source.clone(),
            kv_mib: i.kv_mib,
            host_side_mib: node.host_side_mib,
            host_side_source: node.host_side_source.clone(),
            port: i.port,
            mem_total_mib: node.mem_total_mib,
            mem_floor_mib: node.mem_floor_mib,
            mem_floor_source: node.mem_floor_source.clone(),
            expires_epoch: node.expires_epoch,
        });
    }
    let cell_sum: i64 = shares.iter().map(Share::share_mib).sum();
    if cell_sum > node.node_budget_mib {
        return Err(infeasible(format!(
            "셀 몫 합 {cell_sum} MiB > 선언 노드 예산 {} MiB (over by {} MiB)",
            node.node_budget_mib,
            cell_sum - node.node_budget_mib
        )));
    }
    let mut all: Vec<Share> = others
        .iter()
        .filter(|o| !inputs.iter().any(|x| x.model == o.label))
        .cloned()
        .collect();
    all.extend(shares.iter().cloned());
    let sp = split(&all).map_err(infeasible)?;
    Ok((shares, sp))
}

/// `KEY=VALUE` of an env file: the first line of the key (quotes stripped). Absent = `None`.
fn env_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let v = l.strip_prefix(key)?.strip_prefix('=')?.trim();
        let v = v.trim_matches(|c| c == '"' || c == '\'');
        (!v.is_empty()).then(|| v.to_string())
    })
}

/// The rendered KV clamp of a triplet yaml (`kv-cache-memory-bytes`, integer or digit string) in MiB, rounded up.
fn yaml_kv_mib(doc: &Value) -> Option<i64> {
    let v = doc.get("kv-cache-memory-bytes")?;
    let bytes = match v {
        Value::Number(n) => n.as_i64()?,
        Value::String(s) => s.trim().parse::<i64>().ok()?,
        _ => return None,
    };
    (bytes > 0).then(|| (bytes + (1 << 20) - 1) >> 20)
}

/// What one concurrent cell of a campaign declaration names: (budget, cell host side, models with weights and declared KV).
/// The planned split of a model is derived (`weights_mib + kv_declared_mib + host_side_mib`), never read as a number.
fn read_cell_decl(
    campaign: &Value,
    cell: &str,
) -> Result<(i64, Option<(i64, String)>, Vec<(String, Option<i64>, Option<String>, Option<i64>)>), CellRefusal> {
    let entry = campaign
        .get("concurrent_cells")
        .and_then(|m| m.get(cell))
        .ok_or_else(|| missing(format!("concurrent_cells.{cell} 가 선언에 없다")))?;
    let budget = entry
        .get("node_budget_mib")
        .and_then(Value::as_i64)
        .filter(|n| *n > 0)
        .ok_or_else(|| missing(format!("concurrent_cells.{cell}.node_budget_mib 가 양의 정수가 아니다")))?;
    let host = match (
        entry.get("host_overhead_mib_per_model").and_then(Value::as_i64),
        entry.get("host_overhead_source").and_then(Value::as_str),
    ) {
        (None, None) => None,
        (Some(n), Some(src)) if n >= 0 => Some((n, src.to_string())),
        _ => {
            return Err(missing(format!(
                "concurrent_cells.{cell}: host_overhead_mib_per_model 와 host_overhead_source 는 함께만 선언한다"
            )))
        }
    };
    let models = entry
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| missing(format!("concurrent_cells.{cell}.models[] 가 없다")))?
        .iter()
        .map(|m| {
            (
                m.get("model").and_then(Value::as_str).unwrap_or_default().to_string(),
                m.get("weights_mib").and_then(Value::as_i64),
                m.get("weights_source").and_then(Value::as_str).map(str::to_string),
                m.get("kv_declared_mib").and_then(Value::as_i64),
            )
        })
        .collect();
    Ok((budget, host, models))
}

fn read_doc(path: &str) -> Result<Value, CellRefusal> {
    let bytes = std::fs::read(path).map_err(|e| missing(format!("{path} 판독 실패: {e}")))?;
    agent_runtime_support::yaml::from_slice(&bytes)
        .map_err(|e| missing(format!("{path} 판독 실패: {e:?}")))
}

/// Reads the cell's inputs from the files the serving itself uses: weights from the campaign declaration (each with its
/// source — `formula:` before the first measurement, `measured:` after), the KV from the rendered triplet yaml (the bytes
/// the engine is clamped to), the container and port from the triplet env.
fn cell_inputs(
    models: &[(String, Option<i64>, Option<String>, Option<i64>)],
    cell: &str,
    host_side_mib: i64,
    configs_dir: &str,
    envs_dir: &str,
    container_key: &str,
    port_key: &str,
) -> Result<Vec<CellInput>, CellRefusal> {
    let mut out = Vec::new();
    for (model, w, wsrc, kv_declared) in models {
        let (Some(weights_mib), Some(weights_source)) = (w, wsrc) else {
            return Err(missing(format!(
                "concurrent_cells.{cell} 모델 {model}: weights_mib + weights_source 선언이 없다 — 출처 없는 가중치로 분할하지 않는다"
            )));
        };
        let yaml = bb::join(configs_dir, &format!("{model}.yaml"));
        let kv_mib = yaml_kv_mib(&read_doc(&yaml)?).ok_or_else(|| {
            missing(format!(
                "{yaml}: kv-cache-memory-bytes 가 없다 — KV 절대클램프 없는 모델은 몫을 정할 수 없다(policy:KV_ABSOLUTE_CLAMP_PORTABILITY)"
            ))
        })?;
        let env = bb::join(envs_dir, &format!(".env.{model}"));
        let text =
            std::fs::read_to_string(&env).map_err(|e| missing(format!("{env} 판독 실패: {e}")))?;
        let container = env_value(&text, container_key)
            .ok_or_else(|| missing(format!("{env}: {container_key} 가 없다")))?;
        let port = match env_value(&text, port_key) {
            None => None,
            Some(p) => Some(
                p.parse::<u16>()
                    .ok()
                    .filter(|p| *p > 0)
                    .ok_or_else(|| missing(format!("{env}: {port_key} 가 1..65535 가 아니다: {p}")))?,
            ),
        };
        out.push(CellInput {
            model: model.clone(),
            container,
            port,
            weights_mib: *weights_mib,
            weights_source: weights_source.clone(),
            kv_mib,
            vram_split_mib: kv_declared
                .map(|kv| role_contract::serve_share::share_mib(*weights_mib, kv, host_side_mib)),
        });
    }
    Ok(out)
}

/// `share declare-cell`: declares every model of `concurrent_cells.<cell>` at once under the node lock — all shares are
/// written, or none (`share_cell_rejected` with its class).
fn cmd_declare_cell(o: &Opts) -> R<i32> {
    o.only(&[
        "node-dir",
        "campaign",
        "cell",
        "configs-dir",
        "envs-dir",
        "mem-total-mib",
        "manifest",
        "mem-floor-mib",
        "mem-floor-source",
        "ttl-s",
        "now",
        "container-key",
        "port-key",
    ])?;
    let node_dir = o.req("node-dir")?;
    let now = bs::parse_now(o.get("now"))?;
    let now_e = bs::epoch(&now)?;
    let cell = o.req("cell")?;
    let ttl = o.int("ttl-s")?;
    if ttl <= 0 || ttl > MAX_TTL_S {
        return Err(Fail::Exit(format!("--ttl-s 는 1..={MAX_TTL_S} 여야 한다: {ttl}")));
    }
    let mem_total_mib = o.int("mem-total-mib")?;
    let refuse = |r: CellRefusal| -> Fail {
        record(
            &node_dir,
            &json!({"kind": "share_cell_rejected", "ts": now, "source": "blackbox_session", "cell": cell,
                    "class": r.class, "reason": r.reason, "formula": SPLIT_FORMULA}),
        );
        Fail::Exit(format!("share_cell_rejected class={} cell={cell}: {}", r.class, r.reason))
    };
    let (mem_floor_mib, mem_floor_source) = node_floor(o).map_err(|f| match f {
        Fail::Exit(m) => refuse(missing(m)),
        other => other,
    })?;
    let campaign = read_doc(&o.req("campaign")?).map_err(&refuse)?;
    let (budget, cell_host, models) = read_cell_decl(&campaign, &cell).map_err(&refuse)?;
    let (host_side_mib, host_side_source) =
        cell_host.unwrap_or_else(|| (HOST_SIDE_MIB, HOST_SIDE_SOURCE.to_string()));
    let inputs = cell_inputs(
        &models,
        &cell,
        host_side_mib,
        &o.req("configs-dir")?,
        &o.req("envs-dir")?,
        o.get("container-key").unwrap_or("CONTAINER_NAME"),
        o.get("port-key").unwrap_or("SERVING_PORT"),
    )
    .map_err(&refuse)?;
    let node = CellNode {
        node_budget_mib: budget,
        mem_total_mib,
        mem_floor_mib,
        mem_floor_source,
        host_side_mib,
        host_side_source,
        expires_epoch: now_e + ttl,
    };
    let _lock = bs::lock_budget_dir(&node_dir, true)?;
    let (live, problems) = read_live(&node_dir, now_e);
    let (shares, sp) = plan_cell(&inputs, &node, &live).map_err(&refuse)?;
    std::fs::create_dir_all(shares_dir(&node_dir))
        .map_err(|e| Fail::Raise(Raised::os(&e, &shares_dir(&node_dir))))?;
    for s in &shares {
        bb::write_atomic(&share_path(&node_dir, &s.label), &s.render(&now))?;
    }
    let rows: Vec<Value> = shares
        .iter()
        .zip(&inputs)
        .map(|(s, i)| json!({"label": s.label, "container": s.container, "share_mib": s.share_mib(),
                             "weights_mib": s.weights_mib, "weights_source": s.weights_source, "kv_mib": s.kv_mib,
                             "host_side_mib": s.host_side_mib, "declared_split_mib": i.vram_split_mib,
                             "split_exceeded": i.vram_split_mib.is_some_and(|d| s.share_mib() > d)}))
        .collect();
    record(
        &node_dir,
        &json!({"kind": "share_cell_declare", "ts": now, "source": "blackbox_session", "cell": cell,
                "node_budget_mib": budget, "host_side_source": node.host_side_source, "models": rows,
                "mem_total_mib": sp.mem_total_mib, "mem_floor_mib": sp.mem_floor_mib,
                "mem_floor_source": node.mem_floor_source, "sum_share_mib": sp.sum_share_mib,
                "headroom_mib": sp.headroom_mib, "ignored_share_files": problems,
                "expires_epoch": node.expires_epoch, "formula": SPLIT_FORMULA}),
    );
    println!(
        "셀 몫 선언: {cell} · 모델 {} · Σ {} + floor {} ≤ total {} (여유 {} MiB) · 셀 예산 {budget}",
        shares.len(),
        sp.sum_share_mib,
        sp.mem_floor_mib,
        sp.mem_total_mib,
        sp.headroom_mib
    );
    for (s, i) in shares.iter().zip(&inputs) {
        println!(
            "  {} [{}] share {} = weights {}({}) + kv {} + host_side {}({})",
            s.label,
            s.container,
            s.share_mib(),
            s.weights_mib,
            s.weights_source,
            s.kv_mib,
            s.host_side_mib,
            s.host_side_source
        );
        if let Some(d) = i.vram_split_mib.filter(|d| s.share_mib() > *d) {
            println!("  ⚠ {}: 계산 몫 {} > 선언 분할 {d} MiB — 분할 선언을 갱신하라(분할 판정은 위 산식이다)", s.label, s.share_mib());
        }
    }
    for p in problems {
        println!("  ⚠ 무시한 몫 파일: {p}");
    }
    Ok(0)
}

// ── serve-time gpu-memory-utilization of a concurrent cell (plan_26120919 S5) ──────────────────────────────────────
//
// With `kv-cache-memory-bytes` set, vLLM 0.35 reads `gpu_memory_utilization` only at startup: `request_memory`
// (v1/worker/utils.py:792-857, called from gpu_worker.py:609) refuses when `free < ceil(total × gmu)`, and
// `determine_available_memory` returns the clamp without profiling ("does not respect the gpu_memory_utilization config",
// gpu_worker.py:759-784); the extensible KV cache that would read it at runtime is off when the clamp is set
// (config/vllm.py:3438). The triplet's cell-locked 0.90 therefore asks for 90 % of the node as *free* memory even when
// another model of the cell is resident. For a model of a declared concurrent cell the gmu is derived from its share,
// so the startup gate asks exactly "does my share fit in what is free now". The triplet yaml is not edited (Band3 · owner
// vllm-recipe-explorer): the value goes on the serve command as a serve-time override.

/// The provenance token of a derived serve-time gmu.
pub fn gmu_source(cell: &str) -> String {
    format!("derived:concurrent_cell/{cell}")
}

/// A gmu in hundredths as vLLM reads it (`0.19`).
pub fn gmu_text(centi: i64) -> String {
    format!("{}.{:02}", centi / 100, centi % 100)
}

/// One model's derived serve-time gmu and the startup gate arithmetic it was checked with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GmuDerivation {
    pub share_mib: i64,
    /// `ceil(share_mib × 100 / mem_total_mib)` — the gmu in hundredths, rounded up so the gate never asks for less
    /// than the share.
    pub gmu_centi: i64,
    /// `ceil(mem_total_mib × gmu)` — what vLLM's startup gate will require as free memory.
    pub requested_mib: i64,
    pub mem_total_mib: i64,
    pub free_mib: i64,
}

/// Derives the serve-time gmu of a share and checks vLLM's startup gate against the free memory measured at launch.
/// Refused (nothing derived): no share/total, a gmu over 1.0, a gmu above the triplet's (the override only lowers),
/// or `requested_mib > free_mib` (the load would fail at startup; it does not start).
pub fn derive_gmu(
    share_mib: i64,
    mem_total_mib: i64,
    free_mib: i64,
    triplet_gmu: Option<f64>,
) -> Result<GmuDerivation, CellRefusal> {
    if share_mib <= 0 || mem_total_mib <= 0 {
        return Err(missing(format!(
            "share {share_mib} MiB · total {mem_total_mib} MiB — 양수가 아니면 gmu 를 정하지 않는다"
        )));
    }
    let gmu_centi = (share_mib.saturating_mul(100) + mem_total_mib - 1) / mem_total_mib;
    if gmu_centi > 100 {
        return Err(infeasible(format!(
            "gmu = ceil({share_mib}×100/{mem_total_mib})/100 = {} > 1.00 — 몫이 노드 총량보다 크다",
            gmu_text(gmu_centi)
        )));
    }
    if let Some(t) = triplet_gmu {
        if (gmu_centi as f64) > t * 100.0 + 1e-9 {
            return Err(infeasible(format!(
                "파생 gmu {} > 트리플렛 gmu {t} — serve-time 오버라이드는 낮추기만 한다(트리플렛 재확정은 explorer)",
                gmu_text(gmu_centi)
            )));
        }
    }
    let requested_mib = (mem_total_mib.saturating_mul(gmu_centi) + 99) / 100;
    if requested_mib > free_mib {
        return Err(infeasible(format!(
            "기동 게이트 불성립: requested ceil({mem_total_mib}×{}) = {requested_mib} MiB > free {free_mib} MiB (부족 {} MiB) — 로드를 시작하지 않는다",
            gmu_text(gmu_centi),
            requested_mib - free_mib
        )));
    }
    Ok(GmuDerivation {
        share_mib,
        gmu_centi,
        requested_mib,
        mem_total_mib,
        free_mib,
    })
}

/// The triplet yaml's `gpu-memory-utilization` (number or numeric string). Absent = `None`.
fn yaml_gmu(doc: &Value) -> Option<f64> {
    match doc.get("gpu-memory-utilization")? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// `share derive-gmu`: the serve-time gmu of one model of `concurrent_cells.<cell>`, printed as
/// `SERVE_TIME_GMU=` / `SERVE_TIME_GMU_SOURCE=` lines (with the arithmetic), recorded as `share_gmu_derived`
/// (`share_gmu_rejected` on refusal, exit 1) when `--node-dir` is given.
fn cmd_derive_gmu(o: &Opts) -> R<i32> {
    o.only(&[
        "campaign",
        "cell",
        "label",
        "configs-dir",
        "envs-dir",
        "mem-total-mib",
        "free-mib",
        "free-source",
        "node-dir",
        "now",
        "container-key",
        "port-key",
    ])?;
    let cell = o.req("cell")?;
    let label = o.req("label")?;
    let mem_total_mib = o.int("mem-total-mib")?;
    let free_mib = o.int("free-mib")?;
    let free_source = o.req("free-source")?;
    if !source_ok(&free_source) {
        return Err(Fail::Exit(format!(
            "--free-source 출처 접두({SOURCE_PREFIXES:?})가 없다: {free_source}"
        )));
    }
    let node_dir = o.get("node-dir").map(str::to_string);
    let now = match &node_dir {
        Some(_) => Some(bs::parse_now(o.get("now"))?),
        None => None,
    };
    let source = gmu_source(&cell);
    let refuse = |r: CellRefusal| -> Fail {
        if let (Some(d), Some(n)) = (&node_dir, &now) {
            record(
                d,
                &json!({"kind": "share_gmu_rejected", "ts": n, "source": "blackbox_session", "cell": cell,
                        "label": label, "class": r.class, "reason": r.reason, "gmu_source": source}),
            );
        }
        Fail::Exit(format!("share_gmu_rejected class={} cell={cell} label={label}: {}", r.class, r.reason))
    };
    let campaign = read_doc(&o.req("campaign")?).map_err(&refuse)?;
    let (_, cell_host, models) = read_cell_decl(&campaign, &cell).map_err(&refuse)?;
    let (host_side_mib, host_side_source) =
        cell_host.unwrap_or_else(|| (HOST_SIDE_MIB, HOST_SIDE_SOURCE.to_string()));
    let configs_dir = o.req("configs-dir")?;
    let inputs = cell_inputs(
        &models,
        &cell,
        host_side_mib,
        &configs_dir,
        &o.req("envs-dir")?,
        o.get("container-key").unwrap_or("CONTAINER_NAME"),
        o.get("port-key").unwrap_or("SERVING_PORT"),
    )
    .map_err(&refuse)?;
    let input = inputs
        .iter()
        .find(|i| i.model == label)
        .ok_or_else(|| refuse(missing(format!("{label} 는 concurrent_cells.{cell} 의 모델이 아니다"))))?;
    let share = role_contract::serve_share::share_mib(input.weights_mib, input.kv_mib, host_side_mib);
    let triplet =
        yaml_gmu(&read_doc(&bb::join(&configs_dir, &format!("{label}.yaml"))).map_err(&refuse)?);
    let d = derive_gmu(share, mem_total_mib, free_mib, triplet).map_err(&refuse)?;
    let gmu = gmu_text(d.gmu_centi);
    if let (Some(dir), Some(n)) = (&node_dir, &now) {
        record(
            dir,
            &json!({"kind": "share_gmu_derived", "ts": n, "source": "blackbox_session", "cell": cell, "label": label,
                    "gmu": gmu, "gmu_source": source, "triplet_gmu": triplet, "share_mib": d.share_mib,
                    "weights_mib": input.weights_mib, "weights_source": input.weights_source, "kv_mib": input.kv_mib,
                    "host_side_mib": host_side_mib, "host_side_source": host_side_source,
                    "declared_split_mib": input.vram_split_mib, "requested_mib": d.requested_mib,
                    "mem_total_mib": d.mem_total_mib, "free_mib": d.free_mib, "free_source": free_source,
                    "formula": "gmu=ceil(share_mib*100/mem_total_mib)/100; ceil(mem_total_mib*gmu)<=free_mib"}),
        );
    }
    println!("SERVE_TIME_GMU={gmu}");
    println!("SERVE_TIME_GMU_SOURCE={source}");
    println!(
        "  {label}: share {} = weights {}({}) + kv {} + host_side {}({}) · gmu = ceil({}×100/{})/100 = {gmu} (트리플렛 {}) · 기동 게이트 ceil({}×{gmu}) = {} MiB ≤ free {} MiB({free_source}) · 여유 {} MiB",
        d.share_mib,
        input.weights_mib,
        input.weights_source,
        input.kv_mib,
        host_side_mib,
        host_side_source,
        d.share_mib,
        d.mem_total_mib,
        triplet.map_or_else(|| "미선언".to_string(), |t| t.to_string()),
        d.mem_total_mib,
        d.requested_mib,
        d.free_mib,
        d.free_mib - d.requested_mib
    );
    Ok(0)
}

/// `share clear-cell`: clears every model share of `concurrent_cells.<cell>` (idempotent per label).
fn cmd_clear_cell(o: &Opts) -> R<i32> {
    o.only(&["node-dir", "campaign", "cell", "now"])?;
    let node_dir = o.req("node-dir")?;
    let now = bs::parse_now(o.get("now"))?;
    let cell = o.req("cell")?;
    let campaign = read_doc(&o.req("campaign")?).map_err(|r| Fail::Exit(r.reason))?;
    let (_, _, models) = read_cell_decl(&campaign, &cell).map_err(|r| Fail::Exit(r.reason))?;
    for (model, ..) in models {
        let argv = vec![
            "--node-dir".to_string(),
            node_dir.clone(),
            "--label".into(),
            model,
            "--now".into(),
            now.clone(),
        ];
        let inner = Opts(opts(&argv).map_err(Fail::Exit)?);
        cmd_clear(&inner)?;
    }
    Ok(0)
}

// ── co-resident scope (plan_26120919 B3): the node declaration is shared, the sidecars are per model ───────────────

/// The other live shares of a node (labels ≠ `label`), sorted.
pub fn coresident(node_dir: &str, label: &str, now: i64) -> Vec<String> {
    let mut v: Vec<String> = read_live(node_dir, now)
        .0
        .into_iter()
        .map(|s| s.label)
        .filter(|l| l != label)
        .collect();
    v.sort();
    v
}

/// `share coresident --node-dir D --label L --now ISO`: exit 0 and the labels when another model's share is live on the
/// node (a second serving must then stack its node declaration, not clear it first), exit 3 when none.
fn cmd_coresident(o: &Opts) -> R<i32> {
    o.only(&["node-dir", "label", "now"])?;
    let node_dir = o.req("node-dir")?;
    let now = bs::parse_now(o.get("now"))?;
    let others = coresident(&node_dir, &o.req("label")?, bs::epoch(&now)?);
    for l in &others {
        println!("{l}");
    }
    Ok(if others.is_empty() { 3 } else { 0 })
}

/// `share release --node-dir D --label L --now ISO`: one model leaves the node. Its share goes; the node declaration
/// (`serve_budget.env`, one per node and shared by every resident model) goes **only when no other live share remains**
/// — taking one model down must not unprotect the ones still serving. A kept declaration is recorded
/// (`budget_clear_deferred` with the remaining labels); the remaining models' renew loops keep it alive.
fn cmd_release(o: &Opts) -> R<i32> {
    o.only(&["node-dir", "label", "now"])?;
    let node_dir = o.req("node-dir")?;
    let now = bs::parse_now(o.get("now"))?;
    let label = o.req("label")?;
    cmd_clear(&Opts(vec![
        ("node-dir".into(), node_dir.clone()),
        ("label".into(), label.clone()),
        ("now".into(), now.clone()),
    ]))?;
    let others = coresident(&node_dir, &label, bs::epoch(&now)?);
    if !others.is_empty() {
        record(
            &node_dir,
            &json!({"kind": "budget_clear_deferred", "ts": now, "source": "blackbox_session", "label": label,
                    "remaining": others}),
        );
        println!("노드 선언 유지: 공존 몫 {others:?} 이 남아 있다 — 마지막 몫이 나갈 때 회수한다.");
        return Ok(0);
    }
    bs::cmd_clear_budget(&bs::A {
        node_dir,
        now: Some(now),
        ..bs::A::default()
    })
}

/// Selects resident sidecar processes from `ps -eo pid= -o args=` text by argv **position** only (never a substring of
/// the whole line — a command that merely names the script must not match): `bash <…/script> …` or a process whose
/// argv[0] is `<…/script>` (the launchers' `exec -a`). `container` narrows to `--container <C>` in the argv (renew
/// loops); `token` narrows to an argument equal to `<T>` (the narrow watchdog's filter). `self_pid` is never selected.
pub fn select_procs(
    ps: &str,
    script: &str,
    container: Option<&str>,
    token: Option<&str>,
    self_pid: Option<&str>,
) -> Vec<String> {
    let named = |p: &str| p == script || p.ends_with(&format!("/{script}"));
    ps.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (pid, a0) = (*f.first()?, *f.get(1)?);
            if Some(pid) == self_pid {
                return None;
            }
            let rest = if (a0 == "bash" || a0.ends_with("/bash")) && f.get(2).is_some_and(|a| named(a)) {
                &f[3..]
            } else if named(a0) {
                &f[2..]
            } else {
                return None;
            };
            if let Some(c) = container {
                if !rest.windows(2).any(|w| w[0] == "--container" && w[1] == c) {
                    return None;
                }
            }
            if let Some(t) = token {
                if !rest.contains(&t) {
                    return None;
                }
            }
            Some(pid.to_string())
        })
        .collect()
}

/// `share select-procs --script S [--container C] [--token T] [--self PID]` — stdin = `ps -eo pid= -o args=`, stdout =
/// the selected pids, one per line. Teardown kills only what is bound to its own container.
fn cmd_select_procs(o: &Opts) -> R<i32> {
    o.only(&["script", "container", "token", "self"])?;
    let script = o.req("script")?;
    if script.contains('/') {
        return Err(Fail::Exit(format!("--script 는 파일 이름이다: {script}")));
    }
    if o.get("container").is_none() && o.get("token").is_none() {
        return Err(Fail::Exit(
            "--container 또는 --token 이 필요하다 — 노드 전체를 고르는 선택은 하지 않는다(공존 모델의 사이드카 보존)".into(),
        ));
    }
    let mut ps = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut ps)
        .map_err(|e| Fail::Exit(format!("stdin 판독 실패: {e}")))?;
    for p in select_procs(&ps, &script, o.get("container"), o.get("token"), o.get("self")) {
        println!("{p}");
    }
    Ok(0)
}

/// `blackbox_session.sh share <declare|declare-cell|renew|clear|clear-cell|status|defaults|release|coresident|select-procs> …`.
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
        "renew" => cmd_renew(&o),
        "declare-cell" => cmd_declare_cell(&o),
        "clear-cell" => cmd_clear_cell(&o),
        "derive-gmu" => cmd_derive_gmu(&o),
        "defaults" => cmd_defaults(&o),
        "release" => cmd_release(&o),
        "coresident" => cmd_coresident(&o),
        "select-procs" => cmd_select_procs(&o),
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
    fn cell_node(budget: i64) -> CellNode {
        CellNode {
            node_budget_mib: budget,
            mem_total_mib: 124_608,
            mem_floor_mib: 10_240,
            mem_floor_source: "declared:manifest/x".into(),
            host_side_mib: HOST_SIDE_MIB,
            host_side_source: HOST_SIDE_SOURCE.into(),
            expires_epoch: 2_000_000_000,
        }
    }

    fn input(model: &str, w: i64, kv: i64) -> CellInput {
        CellInput {
            model: model.into(),
            container: format!("c-{model}"),
            port: Some(8000),
            weights_mib: w,
            weights_source: "formula:config".into(),
            kv_mib: kv,
            vram_split_mib: None,
        }
    }

    #[test]
    fn the_host_side_declaration_is_sourced() {
        assert!(source_ok(HOST_SIDE_SOURCE));
        assert!(HOST_SIDE_SOURCE.starts_with("measured:"));
    }

    #[test]
    fn plan_cell_is_the_plan_formula_and_refuses_all_or_nothing() {
        // plan_26120919 §4 cc-single-3: Σ(weights + KV + host side) + floor ≤ total, budget = total − floor = 114368.
        let gib = 1024;
        let cell = [
            input("qwen3-4b-e2e-v035", 8 * gib, 12 * gib),
            input("granite-42-8b-v035", 16 * gib, 14 * gib),
            input("gpt-oss-20b-v035", 13 * gib, 16 * gib),
        ];
        let (shares, sp) = plan_cell(&cell, &cell_node(114_368), &[]).unwrap();
        assert_eq!(shares.len(), 3);
        assert_eq!(sp.sum_share_mib, 79 * gib + 3 * HOST_SIDE_MIB);
        assert_eq!(sp.headroom_mib, 124_608 - 10_240 - 97 * gib);
        assert!(shares.iter().all(|s| s.host_side_source == HOST_SIDE_SOURCE));
        // exactly at the node limit holds; one MiB more refuses the whole cell as vram_infeasible
        let room = sp.headroom_mib;
        let mut fit = cell.to_vec();
        fit.push(input("filler", room - HOST_SIDE_MIB, 0));
        assert_eq!(plan_cell(&fit, &cell_node(114_368), &[]).unwrap().1.headroom_mib, 0);
        fit.last_mut().unwrap().weights_mib += 1;
        let r = plan_cell(&fit, &cell_node(1 << 40), &[]).unwrap_err();
        assert_eq!(r.class, CELL_REFUSAL_CLASS);
        assert!(r.reason.contains("over by 1 MiB"), "{}", r.reason);
        // the declared cell budget binds as well
        let r = plan_cell(&cell, &cell_node(97 * gib - 1), &[]).unwrap_err();
        assert_eq!(r.class, CELL_REFUSAL_CLASS);
        assert!(r.reason.contains("over by 1 MiB"), "{}", r.reason);
        // other live shares of the node count; a share of the same label is replaced, not added
        let other = share("other", "c-other", room, 0, 0);
        assert_eq!(plan_cell(&cell, &cell_node(1 << 40), &[other.clone()]).unwrap().1.headroom_mib, 0);
        let mut bigger = other.clone();
        bigger.weights_mib += 1;
        assert_eq!(plan_cell(&cell, &cell_node(1 << 40), &[bigger]).unwrap_err().class, CELL_REFUSAL_CLASS);
        let stale = share("granite-42-8b-v035", "c-granite-42-8b-v035", 50_000, 0, 0);
        assert!(plan_cell(&cell, &cell_node(1 << 40), &[stale]).is_ok());
    }

    #[test]
    fn plan_cell_refuses_unsourced_or_ambiguous_inputs() {
        let mut a = input("a", 1, 1);
        a.weights_source = "8192".into();
        assert_eq!(plan_cell(&[a], &cell_node(1 << 30), &[]).unwrap_err().class, CELL_INPUT_CLASS);
        let mut b = input("b", 1, 1);
        b.container = "c-a".into();
        assert_eq!(plan_cell(&[input("a", 1, 1), b], &cell_node(1 << 30), &[]).unwrap_err().class, CELL_INPUT_CLASS);
        let taken = share("x", "c-a", 1, 1, 1);
        assert_eq!(plan_cell(&[input("a", 1, 1)], &cell_node(1 << 30), &[taken]).unwrap_err().class, CELL_INPUT_CLASS);
        let mut n = cell_node(1 << 30);
        n.host_side_source = "6144".into();
        assert_eq!(plan_cell(&[input("a", 1, 1)], &n, &[]).unwrap_err().class, CELL_INPUT_CLASS);
        assert_eq!(plan_cell(&[], &cell_node(1), &[]).unwrap_err().class, CELL_INPUT_CLASS);
    }

    #[test]
    fn declare_cell_reads_the_campaign_the_yaml_and_the_env_and_writes_all_or_none() {
        let dir = std::env::temp_dir().join(format!("serve_shares_cell_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (cfg, envs) = (dir.join("configs"), dir.join("envs"));
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::create_dir_all(&envs).unwrap();
        let d = dir.to_string_lossy().into_owned();
        for (m, kv, port) in [("qwen", 12u64 << 30, 8001), ("granite", (14u64 << 30) + 1, 8002)] {
            std::fs::write(cfg.join(format!("{m}.yaml")), format!("model: /m/{m}\nkv-cache-memory-bytes: {kv}\n")).unwrap();
            std::fs::write(envs.join(format!(".env.{m}")), format!("CONTAINER_NAME={m}-serving\nSERVING_PORT={port}\nMASTER_CONTAINER_NAME={m}-master\n")).unwrap();
        }
        let campaign = dir.join("campaign.yaml");
        let write_campaign = |budget: i64, w_granite: i64| {
            std::fs::write(
                &campaign,
                format!(
                    "{{\"concurrent_cells\": {{\"cc\": {{\"node_budget_mib\": {budget}, \"node_budget_source\": \"plan\", \"models\": [\
                     {{\"model\": \"qwen\", \"kv_declared_mib\": 12288, \"weights_mib\": 8192, \"weights_source\": \"formula:config\"}},\
                     {{\"model\": \"granite\", \"kv_declared_mib\": 14336, \"weights_mib\": {w_granite}, \"weights_source\": \"measured:log\"}}]}}}}}}"
                ),
            )
            .unwrap();
        };
        let c = campaign.to_string_lossy().into_owned();
        let (cs, es) = (cfg.to_string_lossy().into_owned(), envs.to_string_lossy().into_owned());
        let declare = |extra: &[&str]| -> i32 {
            let mut argv: Vec<String> = [
                "declare-cell", "--node-dir", &d, "--campaign", &c, "--cell", "cc", "--configs-dir", &cs,
                "--envs-dir", &es, "--mem-total-mib", "124608", "--mem-floor-mib", "10240",
                "--mem-floor-source", "declared:main-manifest/host_safety", "--ttl-s", "600", "--now",
                "2026-12-09T00:00:00Z",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect();
            argv.extend(extra.iter().map(|s| s.to_string()));
            main(&argv)
        };
        let now_e = 1_796_774_400;
        // fits: kv is the yaml's bytes rounded up to MiB, the container comes from the env key
        write_campaign(114_368, 16_384);
        assert_eq!(declare(&[]), 0);
        let (live, _) = read_live(&d, now_e);
        assert_eq!(live.len(), 2);
        let g = live.iter().find(|s| s.label == "granite").unwrap();
        assert_eq!((g.kv_mib, g.container.as_str(), g.port), (14 * 1024 + 1, "granite-serving", Some(8002)));
        assert_eq!(g.weights_source, "measured:log");
        assert_eq!(g.host_side_mib, HOST_SIDE_MIB);
        assert_eq!(g.mem_floor_source, "declared:main-manifest/host_safety");
        // per-node carve-out: another container key (the multi master)
        assert_eq!(declare(&["--container-key", "MASTER_CONTAINER_NAME"]), 0);
        assert_eq!(read_live(&d, now_e).0[0].container, "granite-master");
        // over the node: the whole cell is refused, the earlier shares stay as they were, the refusal is recorded
        write_campaign(1 << 30, 124_608);
        assert_eq!(declare(&[]), 1);
        assert_eq!(read_live(&d, now_e).0.iter().find(|s| s.label == "granite").unwrap().weights_mib, 16_384);
        let events = std::fs::read_to_string(dir.join("events/2026-12.jsonl")).unwrap();
        assert!(events.contains("\"share_cell_rejected\"") && events.contains("\"vram_infeasible\""), "{events}");
        // a model without a sourced weight is not guessed
        std::fs::write(&campaign, "{\"concurrent_cells\": {\"cc\": {\"node_budget_mib\": 9, \"models\": [{\"model\": \"qwen\"}]}}}").unwrap();
        assert_eq!(declare(&[]), 1);
        assert!(std::fs::read_to_string(dir.join("events/2026-12.jsonl")).unwrap().contains("cell_input_missing"));
        // both floor forms at once are refused
        assert_eq!(declare(&["--manifest", "/nonexistent"]), 1);
        // status --label, renew, clear-cell
        let status = |l: &str| main(&["status", "--node-dir", &d, "--now", "2026-12-09T00:00:01Z", "--label", l].map(String::from));
        assert_eq!(status("qwen"), 0);
        assert_eq!(status("absent"), 3);
        assert_eq!(main(&["renew", "--node-dir", &d, "--label", "qwen", "--ttl-s", "900", "--now", "2026-12-09T00:00:05Z"].map(String::from)), 0);
        assert_eq!(read_live(&d, now_e).0.iter().find(|s| s.label == "qwen").unwrap().expires_epoch, now_e + 905);
        assert_eq!(main(&["renew", "--node-dir", &d, "--label", "qwen", "--ttl-s", "900", "--now", "2026-12-10T00:00:00Z"].map(String::from)), 1, "expired: not revived");
        write_campaign(114_368, 16_384);
        assert_eq!(main(&["clear-cell", "--node-dir", &d, "--campaign", &c, "--cell", "cc", "--now", "2026-12-09T00:00:09Z"].map(String::from)), 0);
        assert!(read_live(&d, now_e).0.is_empty());
        assert_eq!(main(&["defaults", "--field", "host_side_mib"].map(String::from)), 0);
        assert_eq!(main(&["defaults", "--field", "nope"].map(String::from)), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn derive_gmu_rounds_the_share_up_and_refuses_what_the_startup_gate_would_refuse() {
        // cc-single-3 gpt-oss-20b-v035: weights 13312 + kv ceil(3475753600 B) 3315 + host_side 6144 = 22771 MiB
        let d = derive_gmu(22_771, 124_608, 97_372, Some(0.9)).unwrap();
        assert_eq!((d.gmu_centi, d.requested_mib), (19, 23_676));
        assert_eq!(gmu_text(d.gmu_centi), "0.19");
        assert!(d.requested_mib >= d.share_mib, "rounded up: the gate never asks for less than the share");
        // granite-42-8b-v035: 16384 + 21374 + 6144 = 43902 MiB → 0.36
        assert_eq!(derive_gmu(43_902, 124_608, 97_372, Some(0.9)).unwrap().gmu_centi, 36);
        assert_eq!(gmu_text(5), "0.05");
        assert_eq!(gmu_text(100), "1.00");
        // the startup gate: requested ceil(124608×0.19) = 23676 > free 23675 → refused with the arithmetic
        let r = derive_gmu(22_771, 124_608, 23_675, Some(0.9)).unwrap_err();
        assert_eq!(r.class, CELL_REFUSAL_CLASS);
        assert!(r.reason.contains("23676 MiB > free 23675 MiB") && r.reason.contains("부족 1 MiB"), "{}", r.reason);
        assert!(derive_gmu(22_771, 124_608, 23_676, Some(0.9)).is_ok(), "equal is enough (vLLM refuses free < requested)");
        // only lowers: a share above the triplet's gmu is refused
        assert_eq!(derive_gmu(120_000, 124_608, 124_608, Some(0.9)).unwrap_err().class, CELL_REFUSAL_CLASS);
        assert!(derive_gmu(120_000, 124_608, 124_608, None).is_ok());
        // over the node, nothing to derive from
        assert_eq!(derive_gmu(130_000, 124_608, 200_000, None).unwrap_err().class, CELL_REFUSAL_CLASS);
        assert_eq!(derive_gmu(0, 124_608, 1, None).unwrap_err().class, CELL_INPUT_CLASS);
        assert_eq!(derive_gmu(1, 0, 1, None).unwrap_err().class, CELL_INPUT_CLASS);
        assert_eq!(gmu_source("cc-single-3"), "derived:concurrent_cell/cc-single-3");
        assert!(source_ok(&gmu_source("cc-single-3")));
    }

    #[test]
    fn derive_gmu_reads_the_cell_and_the_triplet_and_records_the_derivation() {
        let dir = std::env::temp_dir().join(format!("serve_shares_gmu_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (cfg, envs) = (dir.join("configs"), dir.join("envs"));
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::create_dir_all(&envs).unwrap();
        for (m, kv, port) in [("qwen", 5_025_000_000u64, 8902), ("gptoss", 3_475_753_600u64, 8903)] {
            std::fs::write(
                cfg.join(format!("{m}.yaml")),
                format!("model: /m/{m}\ngpu-memory-utilization: 0.9\nkv-cache-memory-bytes: {kv}\n"),
            )
            .unwrap();
            std::fs::write(envs.join(format!(".env.{m}")), format!("CONTAINER_NAME={m}-serving\nSERVING_PORT={port}\n")).unwrap();
        }
        let campaign = dir.join("campaign.yaml");
        std::fs::write(
            &campaign,
            "{\"concurrent_cells\": {\"cc\": {\"node_budget_mib\": 114368, \"models\": [\
             {\"model\": \"qwen\", \"weights_mib\": 8192, \"weights_source\": \"formula:config\", \"kv_declared_mib\": 4793},\
             {\"model\": \"gptoss\", \"weights_mib\": 13312, \"weights_source\": \"formula:config\", \"kv_declared_mib\": 3315}]}}}",
        )
        .unwrap();
        let (d, c) = (dir.to_string_lossy().into_owned(), campaign.to_string_lossy().into_owned());
        let (cs, es) = (cfg.to_string_lossy().into_owned(), envs.to_string_lossy().into_owned());
        let derive = |label: &str, free: &str| -> i32 {
            main(&[
                "derive-gmu", "--campaign", &c, "--cell", "cc", "--label", label, "--configs-dir", &cs, "--envs-dir", &es,
                "--mem-total-mib", "124608", "--free-mib", free, "--free-source", "measured:proc_meminfo/MemAvailable",
                "--node-dir", &d, "--now", "2026-12-09T00:00:00Z",
            ]
            .map(String::from))
        };
        assert_eq!(derive("gptoss", "97372"), 0);
        let events = std::fs::read_to_string(dir.join("events/2026-12.jsonl")).unwrap();
        assert!(events.contains("\"share_gmu_derived\"") && events.contains("\"gmu\": \"0.19\""), "{events}");
        assert!(events.contains("\"gmu_source\": \"derived:concurrent_cell/cc\""), "{events}");
        // refused at the gate: recorded, exit 1
        assert_eq!(derive("gptoss", "20000"), 1);
        assert!(std::fs::read_to_string(dir.join("events/2026-12.jsonl")).unwrap().contains("\"share_gmu_rejected\""));
        // a model outside the cell is not derived
        assert_eq!(derive("granite", "97372"), 1);
        // a free value without provenance is refused before anything is read
        assert_eq!(
            main(&["derive-gmu", "--campaign", &c, "--cell", "cc", "--label", "qwen", "--configs-dir", &cs,
                   "--envs-dir", &es, "--mem-total-mib", "124608", "--free-mib", "97372", "--free-source", "MemAvailable"]
                .map(String::from)),
            1
        );
        // without --node-dir nothing is recorded and the lines are still printed
        assert_eq!(
            main(&["derive-gmu", "--campaign", &c, "--cell", "cc", "--label", "qwen", "--configs-dir", &cs,
                   "--envs-dir", &es, "--mem-total-mib", "124608", "--free-mib", "97372", "--free-source",
                   "measured:proc_meminfo/MemAvailable"]
                .map(String::from)),
            0
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn two_models_one_down_keeps_the_node_declaration_and_the_last_down_clears_it() {
        // B3 sequence: declare A, declare B, down A → B's share and the node declaration survive; down B → node cleared.
        let dir = std::env::temp_dir().join(format!("serve_shares_release_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_string_lossy().into_owned();
        let budget = dir.join("serve_budget.env");
        std::fs::write(&budget, "floor_mib=50000\nexpires_epoch=2000000000\nlabel=serve-b\n").unwrap();
        let m = dir.join("manifest.yaml");
        std::fs::write(&m, "host_safety:\n  mem_floor_mib: 10240\n  mem_floor_source: test\n").unwrap();
        let m = m.to_string_lossy().into_owned();
        let declare = |label: &str| {
            let c = format!("c-{label}");
            main(&["declare", "--node-dir", &d, "--label", label, "--container", &c, "--weights-mib", "8192",
                   "--weights-source", "formula:x", "--kv-mib", "8192", "--host-side-mib", "6144",
                   "--host-side-source", HOST_SIDE_SOURCE, "--mem-total-mib", "124608", "--manifest", &m,
                   "--ttl-s", "600", "--now", "2026-12-09T00:00:00Z"].map(String::from))
        };
        let now = "2026-12-09T00:00:01Z";
        let now_e = 1_796_774_401;
        assert_eq!((declare("a"), declare("b")), (0, 0));
        // a second serving on this node sees the first as co-resident (it must stack, not clear)
        assert_eq!(coresident(&d, "b", now_e), vec!["a".to_string()]);
        assert_eq!(main(&["coresident", "--node-dir", &d, "--label", "b", "--now", now].map(String::from)), 0);
        // down A
        assert_eq!(main(&["release", "--node-dir", &d, "--label", "a", "--now", now].map(String::from)), 0);
        let live: Vec<String> = read_live(&d, now_e).0.into_iter().map(|s| s.label).collect();
        assert_eq!(live, vec!["b".to_string()]);
        assert!(budget.exists(), "the node declaration survives while B serves");
        assert_eq!(main(&["coresident", "--node-dir", &d, "--label", "b", "--now", now].map(String::from)), 3);
        // down B: the last share takes the node declaration with it
        assert_eq!(main(&["release", "--node-dir", &d, "--label", "b", "--now", now].map(String::from)), 0);
        assert!(read_live(&d, now_e).0.is_empty());
        assert!(!budget.exists(), "the last release clears the node declaration");
        let events = std::fs::read_to_string(dir.join("events/2026-12.jsonl")).unwrap();
        assert_eq!(events.matches("\"budget_clear_deferred\"").count(), 1, "{events}");
        assert_eq!(events.matches("\"budget_clear\"").count(), 1, "{events}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn select_procs_takes_only_the_sidecars_of_one_container() {
        let ps = "\
 101 bash /r/node_blackbox/budget_renew_loop.sh --node-dir /n --container a-serving --ttl-s 600 --share-label a
 102 /r/node_blackbox/budget_renew_loop.sh renew-loop --node-dir /n --container b-serving --ttl-s 600
 103 /r/host_safety/mem_watchdog.sh a-serving 10240 2
 104 /r/host_safety/mem_watchdog.sh b-serving 10240 2
 105 bash -c echo budget_renew_loop.sh --container a-serving
 106 grep budget_renew_loop.sh
 107 /r/node_blackbox/budget_renew_loop.sh renew-loop --container a-serving-2
";
        assert_eq!(select_procs(ps, "budget_renew_loop.sh", Some("a-serving"), None, None), vec!["101"]);
        assert_eq!(select_procs(ps, "budget_renew_loop.sh", Some("b-serving"), None, None), vec!["102"]);
        assert_eq!(select_procs(ps, "mem_watchdog.sh", None, Some("a-serving"), None), vec!["103"]);
        assert_eq!(select_procs(ps, "mem_watchdog.sh", None, Some("b-serving"), Some("104")), Vec::<String>::new());
        // the command line has no node-wide form
        assert_eq!(main(&["select-procs", "--script", "mem_watchdog.sh"].map(String::from)), 1);
    }
}
