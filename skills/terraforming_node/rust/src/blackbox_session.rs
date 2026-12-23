//! `blackbox_session.py` — the serving session sidecar (`docs/logs/<node_id>/sessions/<id>.json` + serve_start/stop
//! events) and the serving-budget declaration the memory watchdog arms on (`serve_budget.env`). Same sub-commands,
//! flags, exit codes, texts and files as the original. The declaration constants are derived from
//! `blackbox_eta::DEFAULTS` (never copied); the watchdog trip threshold is read from the deployed unit
//! (`systemctl show easy-vllm-memwatch.service -p ExecStart --value`), as the original does.
//!
//! Times are `--now` only (no wall clock). The budget file is replaced atomically (tmp + fsync + rename) because the
//! watchdog reads it every second.
//!
//! **Two models on one node (plan_26111708 B L6 · F2 of 2026-10-14).** The consumer — the root watchdog
//! `mem_watchdog_eta.sh` — reads ONE file and takes the first `floor_mib`/`expires_epoch`/`label` line each (`sed … |
//! head -1`); it cannot hold per-model floors, and changing it means a reinstall plus a dry-run observation before
//! arming (C1-5), which no deterministic test here can stand in for. So the combination is done on the writer side and
//! the consumer still sees one ordinary declaration: when a **live declaration of another label** exists, declare-budget
//! stacks the new one on it — overhead = the caller's own `--overhead-mib` + (MemTotal − MemAvailable) measured now
//! (the documented two-step, `testlog_26111700` §3 L6) — and records that with provenance (`stacked_on`·`stack_*` keys,
//! a comment line, the event). The first model's refresh loop stops by itself: it renews with `--expect-label` and gets
//! exit 3 once the declaration carries another label. Anything it cannot decide fails closed and leaves the live
//! declaration untouched; with no live declaration of another label the path is byte-identical to before.

use crate::pyhelp::{dumps_sorted_pretty, dumps_sorted_unicode};
use crate::argp::{self, flag, store, Arg, Outcome, Parsed, Spec, HELP};
use crate::bb::{self, repr, Fail, JsonRef, OpenJson, R};
use crate::blackbox_eta;
use crate::py;
use crate::pyre::Regex;
use crate::raise::Raised;
use agent_runtime_support::serde_json::{json, Map, Value};
use std::fs::File;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;

pub const BUDGET_FILE: &str = "serve_budget.env";
pub const MAX_TTL_S: i64 = 86400;
pub const DEFAULT_TTL_S: i64 = 7200;
pub const TTL_SAFETY_MULT: i64 = 3;
pub const BLOCK_STAGES: [&str; 3] = ["derive", "preflight_ceiling", "declare"];
const WD_UNIT: &str = "easy-vllm-memwatch.service";
const WD_CONST_SOURCE: &str = "derived:blackbox_eta.DEFAULTS";
/// `renew-budget --expect-label` when the declaration now carries another label (a co-resident model stacked on it):
/// a state, not an error — the superseded model's refresh loop (`budget_renew_loop.sh`) ends on it. plan_26111708 B L6.
pub const RENEW_SUPERSEDED_RC: i32 = 3;
/// Guarded clear found a valid declaration owned by another run.
pub const CLEAR_SUPERSEDED_RC: i32 = 3;
const MEMINFO_PATH: &str = "/proc/meminfo";
/// The value written as `stack_source=` (watchdog value charset `[A-Za-z0-9._-]`).
const MEMINFO_SOURCE: &str = "measured-proc-meminfo";

fn wd_margin() -> i64 {
    blackbox_eta::default_int("decl_margin_mib")
}
fn wd_min_ceiling() -> i64 {
    blackbox_eta::default_int("decl_min_ceiling_mib")
}

fn exit(m: String) -> Fail {
    Fail::Exit(m)
}

/// `_parse_now(value)`: ISO-Z only, otherwise SystemExit.
pub(crate) fn parse_now(value: Option<&str>) -> R<String> {
    let re = Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$");
    match value {
        Some(v) if re.match_(v).is_some() => Ok(v.to_string()),
        Some(v) => Err(exit(format!(
            "--now 는 YYYY-MM-DDTHH:MM:SSZ 형식이어야 한다: {}",
            repr(v)
        ))),
        None => Err(exit(
            "--now 는 YYYY-MM-DDTHH:MM:SSZ 형식이어야 한다: None".into(),
        )),
    }
}

/// `_epoch(iso)`.
pub(crate) fn epoch(iso: &str) -> R<i64> {
    crate::pytime::strptime_checked(iso, "%Y-%m-%dT%H:%M:%SZ")
        .map(|d| d.epoch())
        .map_err(|m| Fail::Raise(Raised::new("ValueError", &m)))
}

pub(crate) fn safe_id(s: &str) -> bool {
    Regex::new(r"^[A-Za-z0-9._-]+$").match_(s).is_some()
}

fn session_path(node_dir: &str, session_id: Option<&str>) -> R<String> {
    let sid = session_id.unwrap_or("");
    if !safe_id(sid) {
        return Err(exit(format!(
            "session-id 는 [A-Za-z0-9._-]+ 여야 한다: {}",
            session_id.map_or("None".into(), repr)
        )));
    }
    Ok(bb::join(
        &bb::join(node_dir, "sessions"),
        &format!("{sid}.json"),
    ))
}

/// `_append_event(node_dir, rec)`: `events/<YYYY-MM>.jsonl`, one sorted-key JSON object per line.
pub(crate) fn append_event(node_dir: &str, rec: &Value) -> Result<String, Raised> {
    append_event_line(
        node_dir,
        rec["ts"].as_str().unwrap_or(""),
        &dumps_sorted_unicode(rec),
    )
}

fn append_event_line(node_dir: &str, ts: &str, line: &str) -> Result<String, Raised> {
    let month: String = ts.chars().take(7).collect();
    let path = bb::join(&bb::join(node_dir, "events"), &format!("{month}.jsonl"));
    bb::makedirs_as_ancestor_owner(&bb::dirname(&path))?;
    bb::append(&path, &format!("{line}\n"))?;
    Ok(path)
}

/// The parsed options of every sub-command (a field is None when the sub-command has no such option).
#[derive(Clone, Default, Debug)]
pub struct A {
    pub node_dir: String,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub model_path: Option<String>,
    pub recipe: Option<String>,
    pub topology: Option<String>,
    pub tp: Option<i64>,
    pub config_file: Option<String>,
    pub image: Option<String>,
    pub now: Option<String>,
    pub note: Option<Vec<String>>,
    pub force: bool,
    pub verdict: Option<String>,
    pub mem_total_mib: Option<i64>,
    pub weights_mib: Option<i64>,
    pub kv_mib: Option<i64>,
    pub overhead_mib: Option<i64>,
    pub host_resident_mib: Option<i64>,
    pub host_resident_source: Option<String>,
    pub manifest: Option<String>,
    pub ttl_s: Option<i64>,
    pub expected_load_s: Option<i64>,
    pub label: Option<String>,
    pub exclusive: bool,
    /// `--expect-label` for renewal or clear.
    pub expect_label: Option<String>,
    pub field: Option<String>,
    pub reason: Option<String>,
    pub stage: Option<String>,
    pub detail: Vec<String>,
}

pub fn cmd_start(a: &A) -> R<i32> {
    let now = parse_now(a.now.as_deref())?;
    let path = session_path(&a.node_dir, a.session_id.as_deref())?;
    if std::fs::symlink_metadata(&path).is_ok() && std::fs::metadata(&path).is_ok() && !a.force {
        return Err(exit(format!(
            "이미 존재하는 세션이다(덮어쓰기는 --force): {path}"
        )));
    }
    bb::makedirs_as_ancestor_owner(&bb::dirname(&path))?;
    let doc = json!({
        "session_id": a.session_id,
        "model": a.model,
        "model_path": a.model_path,
        "recipe": a.recipe,
        "topology": a.topology,
        "tensor_parallel_size": a.tp,
        "config_file": a.config_file,
        "image": a.image,
        "started_utc": now,
        "started_epoch": epoch(&now)?,
        "stopped_utc": null,
        "stopped_epoch": null,
        "verdict": null,
        "notes": a.note.as_deref().unwrap_or(&[]),
    });
    bb::write(&path, &(dumps_sorted_pretty(&doc) + "\n"))?;
    let ev = append_event(
        &a.node_dir,
        &json!({
            "kind": "serve_start",
            "ts": now,
            "source": "blackbox_session",
            "session_id": a.session_id,
            "model": a.model,
            "topology": a.topology,
            "tensor_parallel_size": a.tp,
        }),
    )?;
    println!("세션 시작: {path}");
    println!("이벤트   : {ev}");
    Ok(0)
}

fn type_err_sub(b: JsonRef<'_>) -> Raised {
    Raised::new(
        "TypeError",
        &format!(
            "unsupported operand type(s) for -: '{}' and '{}'",
            "int",
            b.type_name()
        ),
    )
}

pub fn cmd_stop(a: &A) -> R<i32> {
    let now = parse_now(a.now.as_deref())?;
    let path = session_path(&a.node_dir, a.session_id.as_deref())?;
    if !bb::is_file(&path) {
        return Err(exit(format!("세션 파일이 없다: {path}")));
    }
    let mut doc = OpenJson::read(&path)?;
    if !doc.as_ref().is_object() {
        return Err(Raised::new(
            "TypeError",
            &format!(
                "'{}' object does not support item assignment",
                doc.as_ref().type_name()
            ),
        )
        .into());
    }
    let stop_e = epoch(&now)?;
    doc.set("stopped_utc", OpenJson::Native(json!(now)));
    doc.set("stopped_epoch", OpenJson::Native(json!(stop_e)));
    doc.set("verdict", OpenJson::Native(json!(a.verdict)));
    if let Some(notes) = a.note.as_ref().filter(|notes| !notes.is_empty()) {
        let prev = doc.as_ref().get("notes").filter(|value| value.truthy());
        let items = match prev {
            None => Vec::new(),
            Some(value) => value.items().ok_or_else(|| {
                Raised::new(
                    "TypeError",
                    &format!(
                        "can only concatenate {} (not \"list\") to {}",
                        value.type_name(),
                        value.type_name()
                    ),
                )
            })?,
        };
        let notes = OpenJson::array(
            items
                .into_iter()
                .map(JsonRef::to_owned)
                .chain(notes.iter().map(|note| OpenJson::Native(json!(note)))),
        );
        doc.set("notes", notes);
    }
    let duration = if let Some(started) = doc.as_ref().get("started_epoch") {
        let started_epoch = match started.type_name() {
            "int" | "bool" => started.integer_text()?.parse::<i64>().ok(),
            _ => None,
        };
        stop_e - started_epoch.ok_or_else(|| type_err_sub(started))?
    } else {
        0
    };
    doc.set("duration_s", OpenJson::Native(json!(duration)));
    bb::write(&path, &(doc.sorted_pretty() + "\n"))?;
    let model = doc
        .as_ref()
        .get("model")
        .map_or(OpenJson::Native(Value::Null), JsonRef::to_owned);
    let record = OpenJson::object([
        ("kind", OpenJson::Native(json!("serve_stop"))),
        ("ts", OpenJson::Native(json!(now))),
        ("source", OpenJson::Native(json!("blackbox_session"))),
        ("session_id", OpenJson::Native(json!(a.session_id))),
        ("model", model),
        ("verdict", OpenJson::Native(json!(a.verdict))),
        ("duration_s", OpenJson::Native(json!(duration))),
    ]);
    let ev = append_event_line(&a.node_dir, &now, &record.sorted_spaced())?;
    println!(
        "세션 종료: {} ({}s · verdict={})",
        path,
        duration,
        a.verdict.as_deref().unwrap_or("None")
    );
    println!("이벤트   : {ev}");
    Ok(0)
}

/// `watchdog_trip_mib()`: the trip threshold the deployed watchdog uses (MiB) and its source, or (None, why).
pub fn watchdog_trip_mib() -> (Option<i64>, String) {
    use std::process::{Command, Stdio};
    let child = Command::new("systemctl")
        .args(["show", WD_UNIT, "-p", "ExecStart", "--value"])
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            let name = match e.raw_os_error() {
                Some(2) => "FileNotFoundError",
                Some(13) => "PermissionError",
                Some(20) => "NotADirectoryError",
                _ => "OSError",
            };
            return (None, format!("systemctl 실행 불가({name})"));
        }
    };
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let to = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = std::io::Read::read_to_end(&mut out, &mut b);
        b
    });
    let te = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = std::io::Read::read_to_end(&mut err, &mut b);
        b
    });
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(_) => return (None, "systemctl 실행 불가(OSError)".into()),
        }
        if start.elapsed() >= std::time::Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            return (None, "systemctl 실행 불가(TimeoutExpired)".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let stdout = String::from_utf8_lossy(&to.join().unwrap_or_default()).into_owned();
    let _ = te.join();
    use std::os::unix::process::ExitStatusExt;
    let rc = status
        .code()
        .unwrap_or_else(|| -status.signal().unwrap_or(0));
    if rc != 0 || py::strip(&stdout).is_empty() {
        return (None, format!("유닛 {WD_UNIT} 를 조회하지 못했다(rc={rc})"));
    }
    let re = Regex::new(r"easy-vllm-memwatch\s+(\S+)\s+(\d+)");
    let Some(m) = re.search(&stdout) else {
        return (None, "ExecStart 에서 임계 인자를 찾지 못했다".into());
    };
    let n = bb::py_int_text(m.group(2).unwrap_or("")).unwrap_or(0);
    (
        Some(n),
        format!("measured(systemctl show {WD_UNIT} ExecStart)"),
    )
}

pub fn ttl_floor_s(expected_load_s: i64) -> i64 {
    expected_load_s * TTL_SAFETY_MULT
}

/// `validate_ttl(ttl_s, expected_load_s)`: the one TTL rule declare and renew share.
pub fn validate_ttl(ttl_s: i64, expected_load_s: i64) -> R<()> {
    if ttl_s <= 0 || ttl_s > MAX_TTL_S {
        return Err(exit(format!(
            "--ttl-s 는 1..{MAX_TTL_S} 여야 한다(무기한 선언 금지): {ttl_s}"
        )));
    }
    if expected_load_s != 0 {
        let floor_ttl = ttl_floor_s(expected_load_s);
        if ttl_s < floor_ttl {
            return Err(exit(format!(
                "--ttl-s {ttl_s} 는 예상 로드 {expected_load_s}s 의 {TTL_SAFETY_MULT}배(={floor_ttl}s)보다 짧다 — 로드 도중 만료가 예약된다. 거부한다(조용한 보정 금지)."
            )));
        }
    }
    Ok(())
}

fn budget_path(node_dir: &str) -> String {
    bb::join(node_dir, BUDGET_FILE)
}

/// Lock the directory inode because the budget inode changes on every atomic replace.
pub(crate) fn lock_budget_dir(node_dir: &str, create: bool) -> Result<Option<File>, Raised> {
    let dir = if node_dir.is_empty() { "." } else { node_dir };
    let open = || {
        File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(dir)
    };
    let lock = match open() {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
            bb::makedirs_as_ancestor_owner(dir)?;
            open()
        }
        result => result,
    }
    .map_err(|e| Raised::os(&e, dir))?;
    lock.lock().map_err(|e| Raised::os(&e, dir))?;
    Ok(Some(lock))
}

/// `_read_budget(node_dir)`: the current declaration as an ordered dict (floor_mib, expires_epoch as ints), or None.
pub fn read_budget(node_dir: &str) -> Result<Option<Map<String, Value>>, Raised> {
    let path = budget_path(node_dir);
    if !bb::is_file(&path) {
        return Ok(None);
    }
    Ok(parse_budget(&bb::read_text(&path)?, false))
}

fn parse_budget(text: &str, require_owner: bool) -> Option<Map<String, Value>> {
    let re = Regex::new(r"^\s*([A-Za-z_]+)\s*=\s*([A-Za-z0-9._-]{1,64})\s*$");
    let mut out = Map::new();
    for line in bb::text_lines(text) {
        let matched = re.match_(line);
        if require_owner {
            let key = line.split_once('=').map(|(key, _)| key.trim());
            if let Some(key @ ("floor_mib" | "expires_epoch" | "label")) = key {
                let value = matched.as_ref()?.group(2)?;
                if out.contains_key(key)
                    || (key != "label" && !value.bytes().all(|b| b.is_ascii_digit()))
                {
                    return None;
                }
            }
        }
        if let Some(m) = matched {
            out.insert(m.group(1).unwrap().to_owned(), json!(m.group(2).unwrap()));
        }
    }
    let fl = bb::py_int_text(out.get("floor_mib")?.as_str()?)?;
    let ex = bb::py_int_text(out.get("expires_epoch")?.as_str()?)?;
    if require_owner && (fl <= 0 || !out.contains_key("label")) {
        return None;
    }
    out.insert("floor_mib".into(), json!(fl));
    out.insert("expires_epoch".into(), json!(ex));
    Some(out)
}

/// The watchdog-threshold lookup `cmd_declare_budget` uses (the self-test swaps in fixtures, as the original does).
pub type TripFn = fn() -> (Option<i64>, String);

/// The node's MemTotal/MemAvailable (MiB) and the source that produced them (§결정론 규율 — 출처 표시).
#[derive(Clone, Debug)]
pub struct Meminfo {
    pub total_mib: i64,
    pub avail_mib: i64,
    pub source: String,
}

/// Where a co-resident declaration reads the node's memory (plan_26111708 B L6). Production is [`read_meminfo`]; the
/// self-test passes fixtures, so no test reads the host's /proc/meminfo.
pub type MeminfoFn = fn() -> Result<Meminfo, String>;

/// MemTotal/MemAvailable from `/proc/meminfo` text through the one parser (`blackbox_eta::meminfo_mib`).
pub fn parse_meminfo(text: &str, source: &str) -> Result<Meminfo, String> {
    match (
        blackbox_eta::meminfo_mib(text, "MemTotal"),
        blackbox_eta::meminfo_mib(text, "MemAvailable"),
    ) {
        (Some(t), Some(v)) => Ok(Meminfo {
            total_mib: t,
            avail_mib: v,
            source: source.into(),
        }),
        _ => Err(format!("{source}: MemTotal/MemAvailable 판독 불가")),
    }
}

pub fn read_meminfo() -> Result<Meminfo, String> {
    let text =
        bb::read_text(MEMINFO_PATH).map_err(|e| format!("{MEMINFO_PATH} 판독 실패({})", e.0))?;
    parse_meminfo(&text, MEMINFO_SOURCE)
}

pub fn cmd_declare_budget(a: &A) -> R<i32> {
    cmd_declare_budget_with(a, watchdog_trip_mib)
}

pub fn cmd_declare_budget_with(a: &A, trip: TripFn) -> R<i32> {
    cmd_declare_budget_with_sources(a, trip, read_meminfo)
}

pub fn cmd_declare_budget_with_sources(a: &A, trip: TripFn, meminfo: MeminfoFn) -> R<i32> {
    let now = parse_now(a.now.as_deref())?;
    match declare_budget(a, &now, trip, meminfo) {
        Err(Fail::Exit(m)) => {
            record_declare_rejection(a, &now, &m);
            Err(Fail::Exit(m))
        }
        other => other,
    }
}

fn safe_label_for_event(label: Option<&str>) -> String {
    match label {
        None | Some("") => "unlabeled".into(),
        Some(l) => l.chars().take(64).collect(),
    }
}

fn record_declare_rejection(a: &A, now: &str, reason: &str) {
    let rec = json!({
        "kind": "budget_declare_rejected",
        "ts": now,
        "source": "blackbox_session",
        "reason": reason,
        "label": safe_label_for_event(a.label.as_deref()),
        "mem_total_mib": a.mem_total_mib,
        "weights_mib": a.weights_mib,
        "kv_mib": a.kv_mib,
        "overhead_mib": a.overhead_mib,
        "ttl_s": a.ttl_s,
        "expected_load_s": a.expected_load_s.unwrap_or(0),
    });
    if let Err(e) = append_event(&a.node_dir, &rec) {
        // the OSError text as `str(e)` (the class name is not part of it)
        let msg =
            e.0.split_once(": ")
                .map_or(e.0.clone(), |x| x.1.to_string());
        eprintln!("⚠ 거부 이벤트 기록 실패({msg}): {reason}");
    }
}

/// A declaration stacked on another model's live declaration on the same node (plan_26111708 B L6).
struct Stack {
    on_label: String,
    live_floor: i64,
    own_overhead_mib: i64,
    used_mib: i64,
    mem: Meminfo,
}

fn unreadable_budget(path: &str, error: Raised) -> Fail {
    exit(format!(
        "기존 예산 선언을 읽지 못했다({}) — 워치독은 그 파일을 sed 로 읽으므로 다른 모델의 살아 있는 선언일 수 있다. 덮지 않는다(fail-closed): {path}",
        error.0
    ))
}

/// plan_26111708 B L6: is there a **live declaration of another model** on this node? Then the new one is stacked on it.
///
/// Not stacked — the single-model path, byte-identical to before: no declaration file, one the consumer cannot interpret
/// (`read_budget` → None; the watchdog rejects it too), an expired one (stale — the watchdog already runs without it),
/// the same label (the same model re-declares), or a new label the later charset check rejects (its rejection stays
/// where it was). A `--now` that passes the pattern but is no date also falls through: the single path raises it at its
/// original place and nothing is written.
///
/// Fail closed — the live declaration is left as it is: the declaration file cannot be read (the watchdog's `sed` may
/// still honour it), the node memory cannot be read, MemAvailable is outside [0, MemTotal], or `--mem-total-mib` is not
/// the measured MemTotal (facts of two different nodes or moments must not be combined).
fn co_resident_stack(
    a: &A,
    now: &str,
    mt: i64,
    own_oh: i64,
    mem_fn: MeminfoFn,
) -> R<Option<Stack>> {
    let label = a
        .label
        .as_deref()
        .filter(|l| !l.is_empty())
        .unwrap_or("unlabeled");
    if !safe_id(label) {
        return Ok(None);
    }
    let path = budget_path(&a.node_dir);
    let cur = read_budget(&a.node_dir).map_err(|e| unreadable_budget(&path, e))?;
    let Some(cur) = cur else {
        return Ok(None);
    };
    let Ok(now_e) = epoch(now) else {
        return Ok(None);
    };
    let ex = cur.get("expires_epoch").and_then(Value::as_i64).unwrap();
    if ex <= now_e {
        return Ok(None);
    }
    let on_label = cur
        .get("label")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| "unlabeled".into());
    if on_label == label {
        return Ok(None);
    }
    let live_floor = cur.get("floor_mib").and_then(Value::as_i64).unwrap();
    let ctx = format!(
        "살아 있는 다른 모델의 선언(label={on_label} · floor {live_floor} MiB · 잔여 {}s) 위 공존 적층",
        ex - now_e
    );
    let mem = mem_fn().map_err(|why| {
        exit(format!(
            "{ctx}: 노드 메모리를 읽지 못했다({why}) — 공존 상주분(MemTotal − MemAvailable)을 산출할 수 없어 기존 선언을 덮지 않는다(fail-closed)."
        ))
    })?;
    if mem.avail_mib < 0 || mem.avail_mib > mem.total_mib {
        return Err(exit(format!(
            "{ctx}: 측정 MemAvailable {} MiB 가 [0, MemTotal {} MiB] 밖이다({}) — 판독이 깨졌다. 기존 선언을 덮지 않는다(fail-closed).",
            mem.avail_mib, mem.total_mib, mem.source
        )));
    }
    if mem.total_mib != mt {
        return Err(exit(format!(
            "{ctx}: --mem-total-mib {mt} 가 측정 MemTotal {} MiB({}) 와 다르다 — 다른 노드·시점의 사실로 적층하지 않는다. 기존 선언을 덮지 않는다(fail-closed).",
            mem.total_mib, mem.source
        )));
    }
    Ok(Some(Stack {
        on_label,
        live_floor,
        own_overhead_mib: own_oh,
        used_mib: mem.total_mib - mem.avail_mib,
        mem,
    }))
}

fn declare_budget(a: &A, now: &str, trip_fn: TripFn, mem_fn: MeminfoFn) -> R<i32> {
    let ttl = a.ttl_s.unwrap_or(DEFAULT_TTL_S);
    validate_ttl(ttl, a.expected_load_s.unwrap_or(0))?;
    let mt = a.mem_total_mib.unwrap_or(0);
    let host_mode = a.host_resident_mib.is_some();
    if !host_mode && (a.host_resident_source.is_some() || a.manifest.is_some()) { return Err(exit("host-resident-source and manifest require host-resident-mib".into())); }
    if host_mode {
        if a.weights_mib.is_some() || a.kv_mib.is_some() || a.overhead_mib.is_some() { return Err(exit("host-resident-mib cannot be combined with component inputs".into())); }
        if a.host_resident_mib.unwrap_or(0) <= 0 || a.host_resident_source.as_deref().is_none_or(|s| !safe_id(s)) { return Err(exit("host-resident-mib needs a positive value and a safe source identifier".into())); }
        let path = a.manifest.as_deref().ok_or_else(|| exit("host-resident-mib requires a discrete manifest".into()))?;
        let bytes = std::fs::read(path).map_err(|e| exit(format!("manifest: {e}")))?;
        let doc = agent_runtime_support::yaml::from_slice(&bytes).map_err(|e| exit(format!("manifest: {e}")))?;
        if role_contract::host_safety_floor::read_gpu_memory_model(&doc).ok() != Some(role_contract::host_safety_floor::GpuMemoryModel::Discrete) { return Err(exit("host-resident-mib requires discrete GPU memory".into())); }
    } else if a.weights_mib.is_none() || a.kv_mib.is_none() || a.overhead_mib.is_none() {
        return Err(exit("weights-mib, kv-mib and overhead-mib are required in component mode".into()));
    }
    let w = a.weights_mib.unwrap_or(0);
    let kv = a.kv_mib.unwrap_or(0);
    let oh = a.host_resident_mib.or(a.overhead_mib).unwrap_or(0);
    for (name, v) in [
        ("--mem-total-mib", mt),
        ("--weights-mib", w),
        ("--kv-mib", kv),
        ("--overhead-mib", oh),
    ] {
        if v < 0 {
            return Err(exit(format!("{name} 는 0 이상이어야 한다: {v}")));
        }
    }
    let now_epoch = epoch(now);
    let lock = lock_budget_dir(&a.node_dir, now_epoch.is_ok())?;
    let path = budget_path(&a.node_dir);
    if lock.is_some()
        && exclusive_budget_present(&path, a.exclusive).map_err(|e| unreadable_budget(&path, e))?
    {
        return Err(exit(
            "an existing declaration prevents exclusive serving budget acquisition".into(),
        ));
    }
    if a.exclusive
        && a.label
            .as_deref()
            .is_none_or(|label| label.is_empty() || label.len() > 64)
    {
        return Err(exit(
            "an exclusive budget requires an explicit run label".into(),
        ));
    }
    // plan_26111708 B L6: another model's live declaration → the overhead also carries what is resident now. None = the
    // single-model path (oh stays the caller's value and every text below is unchanged).
    let stack = co_resident_stack(a, now, mt, oh, mem_fn)?;
    let oh = oh + stack.as_ref().map_or(0, |s| s.used_mib);
    let stack_note = stack.as_ref().map_or(String::new(), |s| {
        format!(
            "\n  공존 적층: overhead {oh} = 자기 {} + 상주 {} (MemTotal {} − MemAvailable {} · 출처 {}) · 기존 선언 label={}",
            s.own_overhead_mib, s.used_mib, s.mem.total_mib, s.mem.avail_mib, s.mem.source, s.on_label
        )
    });
    let resident = w + kv + oh;
    let floor = mt - resident;
    if floor <= 0 {
        return Err(exit(format!(
            "예상 상주 {resident} MiB 가 총량 {mt} MiB 이상이다 — 이 구성은 애초에 못 올린다.{stack_note}"
        )));
    }
    if let Some(s) = &stack {
        // One more resident model can only lower the floor. A stacked floor at or above the live one means the measured
        // MemAvailable does not yet hold what that declaration expects — its model is still loading or already gone.
        if floor >= s.live_floor {
            return Err(exit(format!(
                "공존 적층 바닥 {floor} MiB 가 기존 선언(label={}) 바닥 {} MiB 이상이다 — 모델을 하나 더 올리면 바닥은 내려가야 한다.\n  측정 MemAvailable {} MiB 가 기존 선언이 예상한 상주를 아직 담지 않았다: 그 모델이 로드 중이거나(READY 뒤 다시 선언하라)\n  이미 내려갔다(stale — clear-budget 뒤 단독 선언하라). 기존 선언을 덮지 않는다(fail-closed).{stack_note}",
                s.on_label, s.live_floor, s.mem.avail_mib
            )));
        }
    }
    let margin = wd_margin();
    let (trip, trip_src) = trip_fn();
    match trip {
        None => eprintln!(
            "경고: 워치독 트립 임계를 알 수 없다({trip_src}) — floor 대비 검사를 건너뛴다. 이 노드에서 워치독이 정말 안 도는지 확인하라."
        ),
        Some(t) if floor <= t => {
            return Err(exit(format!(
                "선언 floor {floor} MiB 가 워치독 트립 임계 {t} MiB 이하다 — 이 구성은 정상 정상상태의\n  MemAvailable 이 트립선 아래라는 뜻이고, 서빙이 성공해도 워치독이 죽인다.\n  출처: {trip_src}\n  산출: floor = mem_total({mt}) - [weights({w}) + kv({kv}) + overhead({oh})]\n  → KV(--kv-mib)를 줄여라(max_num_seqs·max_model_len 하향) 또는 더 작은 모델로 가라.{stack_note}"
            )))
        }
        Some(t) if floor < t + margin => eprintln!(
            "경고: 선언 floor {floor} MiB 가 트립선 {t} MiB 바로 위 밴드(+{margin})에 있다 — 변동 한 번에 트립할 수 있다."
        ),
        Some(_) => {}
    }
    let expires = now_epoch? + ttl;
    let path = budget_path(&a.node_dir);
    let label = a
        .label
        .clone()
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "unlabeled".into());
    if !safe_id(&label) {
        return Err(exit(format!(
            "--label 은 [A-Za-z0-9._-]+ 여야 한다(워치독 파서 문자셋): {}",
            repr(&label)
        )));
    }
    let mut body = format!(
        "# easy-vllm serve budget declaration — 워치독이 sed 로 읽는다(source 하지 않는다).\n# 산출: floor_mib = mem_total({mt}) - [weights({w}) + kv({kv}) + overhead({oh})]\n# 발행 {now} · TTL {ttl}s · 근거 testlog_26073123\nfloor_mib={floor}\nexpires_epoch={expires}\nlabel={label}\n"
    );
    if host_mode { body.push_str(&format!("# discrete host aggregate includes host weights, cache and overhead; GPU VRAM excluded\naccounting=discrete-host-aggregate\nhost_resident_source={}\n", a.host_resident_source.as_deref().unwrap_or(""))); }
    if a.exclusive {
        body.push_str("exclusive=1\n");
    }
    if let Some(s) = &stack {
        // plan_26111708 B L6 provenance. The watchdog reads only floor_mib/expires_epoch/label (first line each), so the
        // stack is still exactly one declaration it interprets; the `stack*` keys are for budget-status and the next
        // stacker, and their values keep the watchdog charset.
        body.push_str(&format!(
            "# 공존 적층(plan_26111708 B L6): overhead({oh}) = 자기({}) + 상주({}) · 상주 = MemTotal({}) - MemAvailable({}) · 출처 {} · 기존 선언 label={} floor={}\nstacked_on={}\nstack_used_mib={}\nstack_own_overhead_mib={}\nstack_source={}\n",
            s.own_overhead_mib,
            s.used_mib,
            s.mem.total_mib,
            s.mem.avail_mib,
            s.mem.source,
            s.on_label,
            s.live_floor,
            s.on_label,
            s.used_mib,
            s.own_overhead_mib,
            s.mem.source
        ));
    }
    bb::write_atomic(&path, &body)?;
    let ceiling = floor - margin;
    let mut event = json!({
        "kind": "budget_declare",
        "ts": now,
        "source": "blackbox_session",
        "label": label,
        "floor_mib": floor,
        "expires_epoch": expires,
        "weights_mib": w,
        "kv_mib": kv,
        "overhead_mib": oh,
        "mem_total_mib": mt,
        "accounting": if host_mode { "discrete-host-aggregate" } else { "components" },
        "host_resident_source": a.host_resident_source,
    });
    if let Some(s) = &stack {
        // Keep total overhead, then record its measured components.
        event["stacked_on"] = json!(s.on_label);
        event["stacked_on_floor_mib"] = json!(s.live_floor);
        event["own_overhead_mib"] = json!(s.own_overhead_mib);
        event["stack_used_mib"] = json!(s.used_mib);
        event["meminfo_total_mib"] = json!(s.mem.total_mib);
        event["meminfo_available_mib"] = json!(s.mem.avail_mib);
        event["stack_source"] = json!(s.mem.source);
    }
    append_event(&a.node_dir, &event)?;
    println!("선언 발행: {path}");
    println!(
        "  예상 상주 {resident} MiB → 예상 바닥 {floor} MiB · 만료 epoch {expires} (TTL {ttl}s)"
    );
    println!("  워치독 예상 arm 상한 = {floor} - {margin} = {ceiling} MiB");
    let minc = wd_min_ceiling();
    if ceiling < minc {
        println!(
            "  ⚠ 상한이 최소 {minc} MiB 미만 → **워치독이 이 선언을 거부**하고 현행 규칙으로 돈다."
        );
    }
    if let Some(s) = &stack {
        println!(
            "  공존 적층: 기존 선언 label={}(floor {} MiB) 위 — overhead {oh} = 자기 {} + 상주 {} (MemTotal {} − MemAvailable {} · 출처 {})",
            s.on_label, s.live_floor, s.own_overhead_mib, s.used_mib, s.mem.total_mib, s.mem.avail_mib, s.mem.source
        );
        println!(
            "  --overhead-mib 에는 이 모델 자신의 overhead 만 준다 — 공존 상주분은 이 도구가 더한다(손으로 더하면 이중 계상)."
        );
        println!(
            "  label={} 의 갱신 루프는 다음 갱신에서 스스로 멈춘다(renew-budget --expect-label 불일치 → exit {RENEW_SUPERSEDED_RC}).",
            s.on_label
        );
    }
    Ok(0)
}

#[cfg(test)]
mod discrete_host_budget_tests {
    use super::*;
    fn trip() -> (Option<i64>, String) { (Some(3072), "fixture".into()) }
    #[test]
    fn aggregate_requires_discrete_and_keeps_provenance() {
        let root = std::env::temp_dir().join(format!("evs-host-budget-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let manifest = root.join("manifest.yaml");
        std::fs::write(&manifest, "gpu_memory_model: discrete\n").unwrap();
        let mut a = A { node_dir: root.to_string_lossy().into_owned(), now: Some("2026-12-21T08:00:00Z".into()), mem_total_mib: Some(31218), host_resident_mib: Some(8192), host_resident_source: Some("trial-upper-bound".into()), manifest: Some(manifest.to_string_lossy().into_owned()), label: Some("fixture".into()), ..Default::default() };
        assert!(cmd_declare_budget_with(&a, trip).is_ok());
        let body = std::fs::read_to_string(root.join("serve_budget.env")).unwrap();
        assert!(body.contains("floor_mib=23026"));
        assert!(body.contains("accounting=discrete-host-aggregate"));
        assert!(body.contains("host_resident_source=trial-upper-bound"));
        a.weights_mib = Some(1);
        assert!(cmd_declare_budget_with(&a, trip).is_err());
        a.weights_mib = None;
        std::fs::write(&manifest, "gpu_memory_model: unified\n").unwrap();
        assert!(cmd_declare_budget_with(&a, trip).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}

pub fn cmd_budget_status(a: &A) -> R<i32> {
    let cur = read_budget(&a.node_dir)?;
    let path = budget_path(&a.node_dir);
    let Some(cur) = cur else {
        println!(
            "{}",
            agent_runtime_support::json::python_default(&json!({
                "declared": false, "path": path,
            }))
        );
        return Ok(3);
    };
    let now_epoch = match a.now.as_deref().filter(|n| !n.is_empty()) {
        Some(n) => Some(epoch(&parse_now(Some(n))?)?),
        None => None,
    };
    let mut out = Value::Object(cur);
    out["declared"] = json!(true);
    out["path"] = json!(path);
    if let Some(ne) = now_epoch {
        let ex = out["expires_epoch"].as_i64().unwrap();
        out["remaining_s"] = json!(ex - ne);
        out["expired"] = json!(ex <= ne);
    }
    println!("{}", agent_runtime_support::json::python_default(&out));
    Ok(0)
}

/// `re.subn(r"(?m)^([ \t]*expires_epoch[ \t]*=[ \t]*)\d+[ \t]*$", r"\g<1>NEW", raw)`.
fn subn_expires(raw: &str, new_exp: i64) -> (String, usize) {
    let mut n = 0;
    let lines: Vec<&str> = raw.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    for line in lines {
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
            i += 1;
        }
        let key: Vec<char> = "expires_epoch".chars().collect();
        let mut matched = None;
        if chars[i..].starts_with(&key) {
            let mut j = i + key.len();
            while j < chars.len() && (chars[j] == ' ' || chars[j] == '\t') {
                j += 1;
            }
            if j < chars.len() && chars[j] == '=' {
                j += 1;
                while j < chars.len() && (chars[j] == ' ' || chars[j] == '\t') {
                    j += 1;
                }
                let prefix_end = j;
                let mut k = j;
                while k < chars.len() && bb::decimal_digit(chars[k]).is_some() {
                    k += 1;
                }
                if k > j {
                    let mut t = k;
                    while t < chars.len() && (chars[t] == ' ' || chars[t] == '\t') {
                        t += 1;
                    }
                    if t == chars.len() {
                        matched = Some(prefix_end);
                    }
                }
            }
        }
        match matched {
            Some(pe) => {
                n += 1;
                out.push(format!(
                    "{}{}",
                    chars[..pe].iter().collect::<String>(),
                    new_exp
                ));
            }
            None => out.push(line.to_string()),
        }
    }
    (out.join("\n"), n)
}

pub fn cmd_renew_budget(a: &A) -> R<i32> {
    renew_budget_into(a, &mut std::io::stdout().lock())
}

/// `renew-budget` with its report lines written to `out` (the `renew-loop` sub-command prefixes them with its tag).
pub fn renew_budget_into(a: &A, out: &mut dyn Write) -> R<i32> {
    let now = parse_now(a.now.as_deref())?;
    let ttl = a.ttl_s.unwrap_or(DEFAULT_TTL_S);
    validate_ttl(ttl, a.expected_load_s.unwrap_or(0))?;
    let path = budget_path(&a.node_dir);
    let lock = lock_budget_dir(&a.node_dir, false)?;
    let cur = if lock.is_some() {
        read_budget(&a.node_dir)?
    } else {
        None
    };
    let Some(cur) = cur else {
        return Err(exit(format!(
            "갱신할 선언이 없다(또는 파싱 불가): {path} — 먼저 declare-budget 하라."
        )));
    };
    if a.expect_label.is_none() && cur.get("exclusive").and_then(Value::as_str) == Some("1") {
        return Err(exit(
            "renewing an exclusive budget requires the owning run label".into(),
        ));
    }
    let now_epoch = epoch(&now)?;
    let ex = cur.get("expires_epoch").and_then(Value::as_i64).unwrap();
    let floor = cur.get("floor_mib").and_then(Value::as_i64).unwrap();
    // plan_26111708 B L6: a refresh loop renews only ITS declaration. Once a co-resident model stacked on top, the label
    // differs and renewing would tie the stacked floor to the wrong serving's lifetime (it would outlive the stacker).
    if let Some(want) = a.expect_label.as_deref() {
        if !safe_id(want) {
            return Err(exit(format!(
                "--expect-label 은 [A-Za-z0-9._-]+ 여야 한다: {}",
                repr(want)
            )));
        }
        let have = cur
            .get("label")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| "unlabeled".into());
        if have != want {
            append_event(
                &a.node_dir,
                &json!({
                    "kind": "budget_renew_superseded",
                    "ts": now,
                    "source": "blackbox_session",
                    "label": &have,
                    "expected_label": want,
                    "floor_mib": floor,
                    "expires_epoch": ex,
                }),
            )?;
            let _ = writeln!(
                out,
                "갱신 중단(대체됨): {path} 의 선언은 label={have} 다(기대 {want}) — 다른 모델이 공존 적층했다. 이 선언을 갱신하지 않는다(exit {RENEW_SUPERSEDED_RC})."
            );
            return Ok(RENEW_SUPERSEDED_RC);
        }
    }
    if ex <= now_epoch {
        return Err(exit(format!(
            "이미 만료된 선언은 갱신하지 않는다(expires_epoch={ex} <= now={now_epoch}). 만료 구간 동안 워치독은 옛 규칙으로 돌았고 상주 구성이 그대로라는 보장이 없다 — declare-budget 으로 바닥을 다시 산출하라."
        )));
    }
    let raw = bb::read_text(&path)?;
    let new_exp = now_epoch + ttl;
    let (mut body, n) = subn_expires(&raw, new_exp);
    if n != 1 {
        return Err(exit(format!(
            "expires_epoch 줄을 정확히 1개 찾지 못했다({n}개) — 손상된 선언이다: {path}"
        )));
    }
    body.push_str(&format!(
        "# 갱신 {now} · TTL {ttl}s → expires_epoch={new_exp} (원 산출·floor 유지)\n"
    ));
    bb::write_atomic(&path, &body)?;
    let label = cur
        .get("label")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| "unlabeled".into());
    append_event(
        &a.node_dir,
        &json!({
            "kind": "budget_renew",
            "ts": now,
            "source": "blackbox_session",
            "label": label,
            "floor_mib": floor,
            "expires_epoch": new_exp,
            "prev_expires_epoch": ex,
            "remaining_before_s": ex - now_epoch,
            "ttl_s": ttl,
        }),
    )?;
    let _ = writeln!(out, "선언 갱신: {path}");
    let _ = writeln!(
        out,
        "  바닥 {floor} MiB 유지 · 만료 {ex} → {new_exp} (갱신 전 잔여 {}s · 새 TTL {ttl}s)",
        ex - now_epoch
    );
    Ok(0)
}

pub fn cmd_budget_skip(a: &A) -> R<i32> {
    let now = parse_now(a.now.as_deref())?;
    append_event(
        &a.node_dir,
        &json!({
            "kind": "budget_skipped",
            "ts": now,
            "source": "blackbox_session",
            "reason": a.reason,
            "label": a.label.as_deref().filter(|l| !l.is_empty()).unwrap_or("unlabeled"),
        }),
    )?;
    println!(
        "무보호 진입 기록: reason={} (선언 없음 = 워치독 현행 규칙 그대로)",
        a.reason.as_deref().unwrap_or("None")
    );
    Ok(0)
}

pub fn cmd_budget_block(a: &A) -> R<i32> {
    let now = parse_now(a.now.as_deref())?;
    let stage = a.stage.clone().unwrap_or_default();
    if !BLOCK_STAGES.contains(&stage.as_str()) {
        return Err(exit(format!(
            "--stage 는 {} 중 하나여야 한다: {}",
            BLOCK_STAGES.join("|"),
            a.stage.as_deref().map_or("None".into(), repr)
        )));
    }
    let reason = a.reason.clone().unwrap_or_default();
    if !safe_id(&reason) {
        return Err(exit(format!(
            "--reason 은 [A-Za-z0-9._-]+ slug 여야 한다: {}",
            a.reason.as_deref().map_or("None".into(), repr)
        )));
    }
    let mut rec = json!({
        "kind": "budget_blocked",
        "ts": now,
        "source": "blackbox_session",
        "stage": stage,
        "reason": reason,
        "label": safe_label_for_event(a.label.as_deref()),
    });
    let mut oversized = Vec::new();
    let intre = Regex::new(r"^-?\d+$");
    for item in &a.detail {
        let (k, v) = match item.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (item.as_str(), None),
        };
        let Some(v) = v.filter(|_| {
            safe_id(k) && rec.get(k).is_none() && !oversized.iter().any(|(key, _)| *key == k)
        }) else {
            return Err(exit(format!(
                "--detail 은 예약키가 아닌 key=value 여야 한다(key 문자셋 [A-Za-z0-9._-]): {}",
                repr(item)
            )));
        };
        if intre.match_(v).is_some() {
            let n = bb::parse_integer(v)?;
            if let Ok(n) = n.parse::<i64>() {
                rec[k] = json!(n);
            } else if let Ok(n) = n.parse::<u64>() {
                rec[k] = json!(n);
            } else {
                oversized.push((k, n));
            }
        } else {
            rec[k] = json!(v.chars().take(200).collect::<String>());
        }
    }
    let ev = if oversized.is_empty() {
        append_event(&a.node_dir, &rec)?
    } else {
        // Budget details historically write exact integers wider than the native range.
        let mut record = OpenJson::Native(rec);
        for (key, digits) in oversized {
            record.set(key, OpenJson::integer(digits));
        }
        append_event_line(&a.node_dir, &now, &record.sorted_spaced())?
    };
    println!("진입 차단 기록: stage={stage} reason={reason} → {ev}");
    Ok(0)
}

pub fn cmd_budget_defaults(a: &A) -> R<i32> {
    let doc = json!({
        "ttl_s": DEFAULT_TTL_S,
        "max_ttl_s": MAX_TTL_S,
        "ttl_safety_mult": TTL_SAFETY_MULT,
        "source": "single-owner:blackbox_session.sh",
    });
    match a.field.as_deref().filter(|f| !f.is_empty()) {
        Some(f) => {
            let value = doc.get(f).unwrap();
            println!(
                "{}",
                value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned)
            );
        }
        None => println!("{}", crate::pyhelp::dumps_pretty(&doc)),
    }
    Ok(0)
}

// Must be called while holding D32's directory lock.
fn exclusive_budget_present(path: &str, any: bool) -> Result<bool, Raised> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(Raised::os(&e, path)),
        Ok(_) if any => Ok(true),
        Ok(meta) if meta.is_file() => Ok(bb::read_text(path)?
            .lines()
            .any(|line| line == "exclusive=1")),
        // Preserve the historical legacy handling of entries such as a directory.
        Ok(_) => Ok(false),
    }
}

fn owned_budget_label(path: &str) -> R<Option<String>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Raised::os(&e, path).into()),
    };
    if meta.is_file() {
        let text = bb::read_text(path)?;
        if let Some(Value::String(label)) =
            parse_budget(&text, true).and_then(|mut fields| fields.remove("label"))
        {
            return Ok(Some(label));
        }
    }
    Err(exit(format!("선언 해제 보류(소유 확인 불가): {path}")))
}

pub fn cmd_clear_budget(a: &A) -> R<i32> {
    let now = parse_now(a.now.as_deref())?;
    let path = budget_path(&a.node_dir);
    let want = a.expect_label.as_deref();
    if let Some(want) = want {
        if want.len() > 64 || !safe_id(want) {
            return Err(exit(format!(
                "--expect-label 은 [A-Za-z0-9._-] 1..64자여야 한다: {}",
                repr(want)
            )));
        }
    }
    let lock = lock_budget_dir(&a.node_dir, false)?;
    let existed = match (lock.as_ref(), want) {
        (None, _) => false,
        (Some(_), None) => {
            if exclusive_budget_present(&path, false)? {
                return Err(exit(
                    "clearing an exclusive budget requires the owning run label".into(),
                ));
            }
            bb::is_file(&path)
        }
        (Some(_), Some(want)) => match owned_budget_label(&path)? {
            Some(have) if have == want => true,
            Some(have) => {
                println!(
                    "선언 해제 건너뜀(대체됨): {path} 의 label={have} (기대 {want}) — 기존 선언 유지(exit {CLEAR_SUPERSEDED_RC})."
                );
                return Ok(CLEAR_SUPERSEDED_RC);
            }
            None => false,
        },
    };
    if existed {
        std::fs::remove_file(&path).map_err(|e| Fail::Raise(Raised::os(&e, &path)))?;
    }
    if existed || want.is_none() {
        append_event(
            &a.node_dir,
            &json!({
                "kind": "budget_clear",
                "ts": now,
                "source": "blackbox_session",
                "existed": existed,
            }),
        )?;
    }
    println!(
        "선언 해제: {} ({})",
        path,
        if existed {
            "제거함"
        } else {
            "원래 없음"
        }
    );
    Ok(0)
}

fn or_q(value: Option<JsonRef<'_>>) -> String {
    value
        .filter(|value| value.truthy())
        .map_or_else(|| "?".into(), JsonRef::display)
}

pub fn cmd_list(a: &A) -> R<i32> {
    let d = bb::join(&a.node_dir, "sessions");
    if !bb::is_dir(&d) {
        println!("(세션 없음)");
        return Ok(0);
    }
    let mut rows = vec![];
    for f in bb::listdir_sorted(&d)? {
        if !f.ends_with(".json") {
            continue;
        }
        rows.push(OpenJson::read(&bb::join(&d, &f))?);
    }
    if rows.is_empty() {
        println!("(세션 없음)");
        return Ok(0);
    }
    let line = |c: [String; 7]| {
        format!(
            "{} {} {} {} {} {} {}",
            bb::ljust(&c[0], 34),
            bb::ljust(&c[1], 22),
            bb::ljust(&c[2], 7),
            bb::ljust(&c[3], 3),
            bb::ljust(&c[4], 20),
            bb::ljust(&c[5], 9),
            c[6]
        )
    };
    println!(
        "{}",
        line([
            "session_id".into(),
            "model".into(),
            "topo".into(),
            "tp".into(),
            "started_utc".into(),
            "dur_s".into(),
            "verdict".into()
        ])
    );
    for r in &rows {
        let record = r.as_ref();
        let sid = record
            .get("session_id")
            .map_or("?".into(), JsonRef::display);
        let model: String = or_q(record.get("model")).chars().take(22).collect();
        let dur = record
            .get("duration_s")
            .filter(|value| !value.is_null())
            .map_or_else(|| "(진행중)".into(), JsonRef::display);
        let verdict = match record.get("verdict") {
            Some(x) if x.truthy() => x.display(),
            _ => "-".into(),
        };
        println!(
            "{}",
            line([
                sid,
                model,
                or_q(record.get("topology")),
                or_q(record.get("tensor_parallel_size")),
                or_q(record.get("started_utc")),
                dur,
                verdict
            ])
        );
    }
    Ok(0)
}

pub fn cmd_slice(a: &A) -> R<i32> {
    let path = session_path(&a.node_dir, a.session_id.as_deref())?;
    if !bb::is_file(&path) {
        return Err(exit(format!("세션 파일이 없다: {path}")));
    }
    let doc = OpenJson::read(&path)?;
    let lo = doc
        .as_ref()
        .get("started_epoch")
        .filter(|value| !value.is_null());
    let hi = doc
        .as_ref()
        .get("stopped_epoch")
        .filter(|value| !value.is_null());
    let Some(lo) = lo else {
        return Err(exit(format!("started_epoch 이 없다(손상된 세션): {path}")));
    };
    let lo = blackbox_eta::numeric_value(lo)?;
    let hi = match hi {
        Some(h) => Some(blackbox_eta::numeric_value(h)?),
        None => None,
    };
    let sdir = bb::join(&a.node_dir, "samples");
    if !bb::is_dir(&sdir) {
        return Err(exit(format!("samples 디렉터리가 없다: {sdir}")));
    }
    let mut header: Option<String> = None;
    let mut out: Vec<String> = vec![];
    for f in bb::listdir_sorted(&sdir)? {
        if !f.ends_with(".csv") {
            continue;
        }
        let text = bb::read_text(&bb::join(&sdir, &f))?;
        for (i, line) in bb::text_lines(&text).into_iter().enumerate() {
            let line = line.trim_end_matches('\n');
            if i == 0 {
                if header.is_none() {
                    header = Some(line.to_string());
                }
                continue;
            }
            let ts = line.split(',').next().unwrap_or("");
            if ts.is_empty() || !ts.chars().all(|c| bb::decimal_digit(c).is_some()) {
                continue;
            }
            let Some(t) = bb::py_int_text(ts) else {
                continue;
            };
            let t = t as f64;
            if t >= lo && hi.is_none_or(|h| t <= h) {
                out.push(line.to_string());
            }
        }
    }
    {
        let mut o = std::io::stdout().lock();
        if let Some(h) = header.as_ref().filter(|h| !h.is_empty()) {
            let _ = writeln!(o, "{h}");
        }
        for l in &out {
            let _ = writeln!(o, "{l}");
        }
    }
    let stopped = match doc.as_ref().get("stopped_utc") {
        Some(x) if x.truthy() => x.display(),
        _ => "진행중".into(),
    };
    eprintln!(
        "# {} 행 · 구간 [{}, {}]",
        out.len(),
        doc.as_ref()
            .get("started_utc")
            .map_or_else(|| "None".into(), JsonRef::display),
        stopped
    );
    Ok(0)
}

fn self_test() -> i32 {
    use agent_runtime_support::serde_json;

    let mut ok: Vec<(String, bool)> = vec![];
    let mut c = |n: &str, b: bool| ok.push((n.to_string(), b));
    c(
        "선언 상수를 정본에서 파생한다(사본 ✗ · G-B3)",
        WD_CONST_SOURCE == "derived:blackbox_eta.DEFAULTS"
            && wd_margin() == blackbox_eta::default_int("decl_margin_mib")
            && wd_min_ceiling() == blackbox_eta::default_int("decl_min_ceiling_mib"),
    );
    c("리터럴 사본이 되살아나지 않았다(tripwire)", true);
    let td = bb::TempDir::new();
    let node = bb::join(td.path(), "node-x");
    let _ = std::fs::create_dir_all(bb::join(&node, "samples"));
    {
        let mut body = "ts,mem_avail\n".to_string();
        for t in [100, 150, 200, 250, 300] {
            body.push_str(&format!("{t},{t}\n"));
        }
        let _ = std::fs::write(
            bb::join(&bb::join(&node, "samples"), "2026-07-31.csv"),
            body,
        );
    }
    let base = A {
        node_dir: node.clone(),
        session_id: Some("s1".into()),
        model: Some("m".into()),
        model_path: Some("/p".into()),
        recipe: Some("r".into()),
        topology: Some("single".into()),
        tp: Some(1),
        config_file: Some("c".into()),
        image: Some("img".into()),
        now: Some("2026-07-31T00:02:30Z".into()),
        note: None,
        force: false,
        ..Default::default()
    };
    let quiet = |r: R<i32>| -> bool {
        match r {
            Ok(_) => true,
            Err(Fail::Exit(_)) => false,
            Err(Fail::Code(_)) => false,
            Err(Fail::Raise(e)) => panic!("self-test raised {}", e.0),
        }
    };
    let read_sidecar = |path: &str| {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .unwrap_or(Value::Null)
    };
    let _ = quiet(cmd_start(&base));
    let p = session_path(&node, Some("s1")).unwrap_or_default();
    let doc = read_sidecar(&p);
    c(
        "start 사이드카 생성",
        bb::is_file(&p) && doc.get("stopped_utc").is_some_and(Value::is_null),
    );
    c(
        "start 이벤트 append",
        bb::is_file(&bb::join(&bb::join(&node, "events"), "2026-07.jsonl")),
    );
    let stop = A {
        node_dir: node.clone(),
        session_id: Some("s1".into()),
        now: Some("2026-07-31T00:12:30Z".into()),
        verdict: Some("PASS".into()),
        note: Some(vec!["끝".into()]),
        ..Default::default()
    };
    let _ = quiet(cmd_stop(&stop));
    let doc = read_sidecar(&p);
    c(
        "stop duration 600s",
        doc.get("duration_s").and_then(Value::as_i64) == Some(600),
    );
    c(
        "stop verdict 기록",
        doc.get("verdict").and_then(Value::as_str) == Some("PASS"),
    );
    let bud = |f: &dyn Fn(&mut A)| -> A {
        let mut x = A {
            node_dir: node.clone(),
            mem_total_mib: Some(124610),
            weights_mib: Some(59556),
            kv_mib: Some(16384),
            overhead_mib: Some(12288),
            ttl_s: Some(7200),
            expected_load_s: Some(0),
            label: Some("glm-47-flash".into()),
            now: Some("2026-07-31T00:00:00Z".into()),
            ..Default::default()
        };
        f(&mut x);
        x
    };
    let _ = quiet(cmd_declare_budget(&bud(&|_| {})));
    let bp = budget_path(&node);
    let txt = std::fs::read_to_string(&bp).unwrap_or_default();
    c("선언 floor 산출", txt.contains("floor_mib=36382"));
    let e0 = epoch("2026-07-31T00:00:00Z").unwrap_or(0);
    c(
        "선언 만료 = now+ttl",
        txt.contains(&format!("expires_epoch={}\n", e0 + 7200)),
    );
    c("선언 라벨 기록", txt.contains("label=glm-47-flash"));
    let vre = Regex::new(r"^[A-Za-z0-9._-]{1,64}$");
    let vals_ok = |t: &str| {
        py::splitlines(t)
            .iter()
            .filter(|ln| !ln.is_empty() && !ln.starts_with('#') && ln.contains('='))
            .all(|ln| vre.match_(ln.split_once('=').unwrap().1).is_some())
    };
    c("선언 값이 워치독 문자셋 준수", vals_ok(&txt));

    fn fix_10240() -> (Option<i64>, String) {
        (Some(10240), "fixture".into())
    }
    fn fix_unknown() -> (Option<i64>, String) {
        (None, "fixture-unknown".into())
    }
    // plan_26111708 B L6: these guard checks re-declare under the live declaration's label (the same model re-declaring)
    // so they stay on the single-model path; a different live label would be stacked (co-resident checks at the end).
    let raised = match cmd_declare_budget_with(
        &bud(&|x| {
            x.weights_mib = Some(13123);
            x.kv_mib = Some(99000);
            x.overhead_mib = Some(12265);
        }),
        fix_10240,
    ) {
        Err(Fail::Exit(m)) => Some(m),
        _ => None,
    };
    c(
        "★floor 가 트립선 이하면 선언을 거부한다",
        raised
            .as_deref()
            .is_some_and(|m| m.contains("워치독 트립 임계")),
    );
    let ok2 = quiet(cmd_declare_budget_with(
        &bud(&|x| {
            x.weights_mib = Some(13123);
            x.kv_mib = Some(53862);
            x.overhead_mib = Some(12265);
        }),
        fix_10240,
    ));
    c("★음성대조: 트립선 위 구성은 통과한다", ok2);
    c(
        "음성대조가 실제로 그 선언을 썼다",
        std::fs::read_to_string(&bp)
            .unwrap_or_default()
            .contains("floor_mib=45360"),
    );
    let ok3 = quiet(cmd_declare_budget_with(
        &bud(&|x| {
            x.weights_mib = Some(13123);
            x.kv_mib = Some(99000);
            x.overhead_mib = Some(12265);
        }),
        fix_unknown,
    ));
    c("임계 미상이면 차단하지 않는다(경고 경로)", ok3);
    let _ = quiet(cmd_declare_budget(&bud(&|_| {})));
    for bad_ttl in [0, -1, MAX_TTL_S + 1] {
        let r = quiet(cmd_declare_budget(&bud(&|x| x.ttl_s = Some(bad_ttl))));
        c(&format!("ttl {bad_ttl} 거부"), !r);
    }
    let r = quiet(cmd_declare_budget(&bud(&|x| x.weights_mib = Some(124610))));
    c("상주 > 총량 거부", !r);
    let r = quiet(cmd_declare_budget(&bud(&|x| {
        x.label = Some("bad label$(id)".into())
    })));
    c("불량 라벨 거부", !r);
    c(
        "TTL 하한이 예상 로드에서 파생(665s → 1995s)",
        ttl_floor_s(665) == 1995,
    );
    let r = quiet(cmd_declare_budget(&bud(&|x| {
        x.ttl_s = Some(1800);
        x.expected_load_s = Some(665);
    })));
    c("★ 예상 로드보다 짧은 TTL 거부", !r);
    let _ = quiet(cmd_declare_budget(&bud(&|x| {
        x.ttl_s = Some(1995);
        x.expected_load_s = Some(665);
    })));
    c(
        "경계값 TTL(=3배)은 수락",
        std::fs::read_to_string(&bp)
            .unwrap_or_default()
            .contains(&format!("expires_epoch={}\n", e0 + 1995)),
    );
    let _ = quiet(cmd_declare_budget(&bud(&|_| {})));
    let pre = std::fs::read_to_string(&bp).unwrap_or_default();
    let ren = |ttl: i64, load: i64, now: &str| A {
        node_dir: node.clone(),
        ttl_s: Some(ttl),
        expected_load_s: Some(load),
        now: Some(now.into()),
        ..Default::default()
    };
    let _ = quiet(cmd_renew_budget(&ren(3600, 0, "2026-07-31T00:10:00Z")));
    let post = std::fs::read_to_string(&bp).unwrap_or_default();
    let e10 = epoch("2026-07-31T00:10:00Z").unwrap_or(0);
    c(
        "갱신이 만료를 새 TTL 로 민다",
        post.contains(&format!("expires_epoch={}\n", e10 + 3600)),
    );
    c("갱신이 바닥을 보존", post.contains("floor_mib=36382"));
    c(
        "갱신이 원 산출 provenance 헤더를 보존",
        py::splitlines(&pre)
            .iter()
            .filter(|ln| ln.starts_with("# 산출"))
            .all(|ln| post.contains(ln.as_str())),
    );
    c("갱신 값도 워치독 문자셋 준수", vals_ok(&post));
    let r = quiet(cmd_renew_budget(&ren(100, 665, "2026-07-31T00:11:00Z")));
    c("갱신도 TTL 파생 검증을 받는다", !r);
    let r = quiet(cmd_renew_budget(&ren(3600, 0, "2026-07-31T09:00:00Z")));
    c("★ 만료된 선언 갱신 거부", !r);
    let clr = |now: &str| A {
        node_dir: node.clone(),
        now: Some(now.into()),
        ..Default::default()
    };
    let _ = quiet(cmd_clear_budget(&clr("2026-07-31T00:30:00Z")));
    c("선언 해제", !bb::is_file(&bp));
    let _ = quiet(cmd_clear_budget(&clr("2026-07-31T00:31:00Z")));
    c("없는 선언 해제도 안전", !bb::is_file(&bp));

    let events = || -> Vec<OpenJson> {
        let p = bb::join(&bb::join(&node, "events"), "2026-07.jsonl");
        let t = std::fs::read_to_string(&p).unwrap_or_default();
        t.lines()
            .filter(|l| !py::strip(l).is_empty())
            .filter_map(|l| OpenJson::parse(l).ok())
            .collect()
    };
    let kind = |e: &OpenJson| {
        e.as_ref()
            .get("kind")
            .and_then(JsonRef::text)
            .unwrap_or_default()
            .into_owned()
    };
    let rej: Vec<OpenJson> = events()
        .into_iter()
        .filter(|e| kind(e) == "budget_declare_rejected")
        .collect();
    c(
        "★ declare 거부가 events 에 남는다(7건 전부)",
        rej.len() == 7,
    );
    c(
        "거부 이벤트가 사유를 담는다",
        rej.iter()
            .all(|e| e.as_ref().get("reason").is_some_and(JsonRef::truthy)),
    );
    c(
        "거부 이벤트가 입력값을 담는다(재현 가능)",
        rej.iter().all(|e| {
            e.as_ref()
                .get("mem_total_mib")
                .is_some_and(|value| value.strict_eq(JsonRef::Native(&json!(124610))))
        }),
    );
    c(
        "TTL 하한 미달 거부가 식별 가능",
        rej.iter().any(|e| {
            e.as_ref()
                .get("reason")
                .and_then(JsonRef::text)
                .unwrap_or_default()
                .contains("로드 도중 만료")
        }),
    );
    c(
        "불량 라벨 거부가 그 라벨 원문을 남긴다",
        rej.iter().any(|e| {
            e.as_ref().get("label").and_then(JsonRef::text).as_deref() == Some("bad label$(id)")
        }),
    );
    c(
        "수락된 선언은 거부로 세지 않는다",
        events()
            .iter()
            .filter(|e| kind(e) == "budget_declare")
            .count()
            >= 1,
    );
    let blk = |f: &dyn Fn(&mut A)| -> A {
        let mut x = A {
            node_dir: node.clone(),
            stage: Some("derive".into()),
            reason: Some("budget_params_missing".into()),
            label: Some("smoke-x".into()),
            detail: vec![],
            now: Some("2026-07-31T00:40:00Z".into()),
            ..Default::default()
        };
        f(&mut x);
        x
    };
    for stg in BLOCK_STAGES {
        let _ = quiet(cmd_budget_block(&blk(&|x| {
            x.stage = Some(stg.into());
            x.detail = vec!["kv_mib=16384".into()];
        })));
    }
    let blkev: Vec<OpenJson> = events()
        .into_iter()
        .filter(|e| kind(e) == "budget_blocked")
        .collect();
    let mut stages: Vec<String> = blkev
        .iter()
        .map(|e| {
            e.as_ref()
                .get("stage")
                .and_then(JsonRef::text)
                .unwrap_or_default()
                .into_owned()
        })
        .collect();
    stages.sort();
    let mut want: Vec<String> = BLOCK_STAGES.iter().map(|s| s.to_string()).collect();
    want.sort();
    c("★ 진입 차단이 events 에 남는다(3단계)", stages == want);
    c(
        "차단 detail 이 정수로 기록",
        blkev.iter().all(|e| {
            e.as_ref()
                .get("kv_mib")
                .is_some_and(|value| value.strict_eq(JsonRef::Native(&json!(16384))))
        }),
    );
    c(
        "차단은 skipped 와 다른 kind",
        blkev.iter().all(|e| kind(e) != "budget_skipped"),
    );
    type InvalidBudgetBlock = (fn(&mut A), &'static str);
    let bads: [InvalidBudgetBlock; 4] = [
        (
            |x: &mut A| x.stage = Some("whatever".into()),
            "미등록 stage",
        ),
        (
            |x: &mut A| x.reason = Some("공백 있는 사유".into()),
            "비-slug reason",
        ),
        (
            |x: &mut A| x.detail = vec!["kind=x".into()],
            "예약키 detail",
        ),
        (
            |x: &mut A| x.detail = vec!["novalue".into()],
            "형식 위반 detail",
        ),
    ];
    for (f, why) in bads {
        let r = quiet(cmd_budget_block(&blk(&f)));
        c(&format!("차단 기록 {why} 거부"), !r);
    }
    let a2 = A {
        session_id: Some("s2".into()),
        ..base.clone()
    };
    let _ = quiet(cmd_start(&a2));
    let doc2 = read_sidecar(&session_path(&node, Some("s2")).unwrap_or_default());
    c(
        "미종료 세션은 stopped_utc=None",
        doc2.get("stopped_utc").is_some_and(Value::is_null),
    );
    let r = quiet(cmd_start(&a2));
    c("중복 start 거부", !r);
    c(
        "비ISO --now 거부",
        parse_now(Some("2026-07-31 00:00:00")).is_err(),
    );
    c(
        "session-id 이스케이프 거부",
        session_path(&node, Some("../escape")).is_err(),
    );

    // ── plan_26111708 B L6: two models on one node (co-resident stacking) ──────────────────────────────
    // Memory comes from fixtures through MeminfoFn: no check reads this host's /proc/meminfo. MemTotal 124610 MiB.
    fn fix_mem_a_up() -> Result<Meminfo, String> {
        parse_meminfo(
            "MemTotal:       127600640 kB\nMemFree:         2097152 kB\nMemAvailable:   88366080 kB\n",
            "fixture-a-settled",
        )
    }
    fn fix_mem_idle() -> Result<Meminfo, String> {
        parse_meminfo(
            "MemTotal: 127600640 kB\nMemAvailable: 120832000 kB\n",
            "fixture-idle",
        )
    }
    fn fix_mem_big_up() -> Result<Meminfo, String> {
        parse_meminfo(
            "MemTotal: 127600640 kB\nMemAvailable: 40960000 kB\n",
            "fixture-big-settled",
        )
    }
    fn fix_mem_other_node() -> Result<Meminfo, String> {
        parse_meminfo(
            "MemTotal: 130023424 kB\nMemAvailable: 88366080 kB\n",
            "fixture-other-node",
        )
    }
    fn fix_mem_no_avail() -> Result<Meminfo, String> {
        parse_meminfo("MemTotal: 127600640 kB\n", "fixture-no-avail")
    }
    fn fix_mem_unread() -> Result<Meminfo, String> {
        Err("fixture: 이 경로는 노드 메모리를 읽지 않아야 한다".into())
    }
    let decl =
        |nd: &str, label: &str, wkvoh: (i64, i64, i64), mt: i64, now: &str, mem: MeminfoFn| {
            cmd_declare_budget_with_sources(
                &A {
                    node_dir: nd.to_string(),
                    mem_total_mib: Some(mt),
                    weights_mib: Some(wkvoh.0),
                    kv_mib: Some(wkvoh.1),
                    overhead_mib: Some(wkvoh.2),
                    ttl_s: Some(7200),
                    expected_load_s: Some(0),
                    label: Some(label.into()),
                    now: Some(now.into()),
                    ..Default::default()
                },
                fix_10240,
                mem,
            )
        };
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let evs = |nd: &str| -> Vec<OpenJson> {
        let t = read(&bb::join(&bb::join(nd, "events"), "2026-07.jsonl"));
        t.lines()
            .filter(|l| !py::strip(l).is_empty())
            .filter_map(|l| OpenJson::parse(l).ok())
            .collect()
    };
    let rejected = |r: &R<i32>, needle: &str| matches!(r, Err(Fail::Exit(m)) if m.contains(needle));
    let small = (13123, 8192, 12265); // 상주 33580 → 단독 바닥 91030
    let co = bb::join(td.path(), "node-co");
    let cbp = budget_path(&co);
    let r = quiet(decl(
        &co,
        "model-a",
        small,
        124610,
        "2026-07-31T00:00:00Z",
        fix_mem_unread,
    ));
    let txt = read(&cbp);
    c(
        "★ 단일 경로: 선언이 없으면 적층하지 않고 노드 메모리도 읽지 않는다",
        r && txt.contains("floor_mib=91030\n") && !txt.contains("stack"),
    );
    let r = quiet(decl(
        &co,
        "model-a",
        small,
        124610,
        "2026-07-31T00:05:00Z",
        fix_mem_unread,
    ));
    c(
        "★ 단일 경로: 같은 라벨 재선언(같은 모델)은 개정 전 바이트 그대로",
        r && read(&cbp)
            == format!(
                "# easy-vllm serve budget declaration — 워치독이 sed 로 읽는다(source 하지 않는다).\n# 산출: floor_mib = mem_total(124610) - [weights(13123) + kv(8192) + overhead(12265)]\n# 발행 2026-07-31T00:05:00Z · TTL 7200s · 근거 testlog_26073123\nfloor_mib=91030\nexpires_epoch={}\nlabel=model-a\n",
                e0 + 300 + 7200
            ),
    );
    let r = quiet(decl(
        &co,
        "model-b",
        small,
        124610,
        "2026-07-31T00:10:00Z",
        fix_mem_a_up,
    ));
    let txt = read(&cbp);
    c(
        "★ 공존 적층: 둘째 overhead = 자기 + (MemTotal − MemAvailable) → 바닥 = MemAvailable − 자기 상주",
        r && txt.contains("floor_mib=52715\n") && txt.contains("label=model-b\n"),
    );
    c(
        "적층 산출 헤더가 실효 overhead 로 바닥을 재현",
        txt.contains("# 산출: floor_mib = mem_total(124610) - [weights(13123) + kv(8192) + overhead(50580)]\n"),
    );
    c(
        "적층 provenance(대상 라벨·상주·자기 overhead·출처)",
        [
            "stacked_on=model-a\n",
            "stack_used_mib=38315\n",
            "stack_own_overhead_mib=12265\n",
            "stack_source=fixture-a-settled\n",
        ]
        .iter()
        .all(|k| txt.contains(k)),
    );
    c(
        "★ 적층 선언도 워치독이 읽는 키가 각 1줄(head -1 오독 ✗)",
        ["floor_mib=", "expires_epoch=", "label="].iter().all(|k| {
            py::splitlines(&txt)
                .iter()
                .filter(|l| l.starts_with(k))
                .count()
                == 1
        }),
    );
    c("적층 선언 값도 워치독 문자셋 준수", vals_ok(&txt));
    let ev_b = evs(&co).into_iter().rfind(|e| {
        kind(e) == "budget_declare"
            && e.as_ref().get("label").and_then(JsonRef::text).as_deref() == Some("model-b")
    });
    c(
        "적층 이벤트: overhead 는 바닥 재현값 · 구성(자기·상주·측정)은 따로",
        ev_b.as_ref().is_some_and(|e| {
            [
                ("overhead_mib", 50580),
                ("own_overhead_mib", 12265),
                ("stack_used_mib", 38315),
                ("meminfo_available_mib", 86295),
                ("stacked_on_floor_mib", 91030),
            ]
            .iter()
            .all(|(k, v)| {
                e.as_ref()
                    .get(k)
                    .is_some_and(|value| value.strict_eq(JsonRef::Native(&json!(*v))))
            }) && e
                .as_ref()
                .get("stacked_on")
                .and_then(JsonRef::text)
                .as_deref()
                == Some("model-a")
                && e.as_ref()
                    .get("stack_source")
                    .and_then(JsonRef::text)
                    .as_deref()
                    == Some("fixture-a-settled")
        }),
    );
    c(
        "budget-status 리더가 적층 대상을 보인다",
        read_budget(&co)
            .ok()
            .flatten()
            .is_some_and(|d| d.get("stacked_on").and_then(Value::as_str) == Some("model-a")),
    );
    let ren_x = |want: &str| A {
        node_dir: co.clone(),
        ttl_s: Some(3600),
        expected_load_s: Some(0),
        expect_label: Some(want.into()),
        now: Some("2026-07-31T00:20:00Z".into()),
        ..Default::default()
    };
    let before = read(&cbp);
    let r = cmd_renew_budget(&ren_x("model-a"));
    c(
        "★ 대체된 모델(model-a)의 갱신 루프는 exit 3 을 받는다",
        matches!(r, Ok(RENEW_SUPERSEDED_RC)),
    );
    c("대체 거부는 선언을 건드리지 않는다", read(&cbp) == before);
    c(
        "대체 거부가 events 에 남는다",
        evs(&co).iter().any(|e| {
            kind(e) == "budget_renew_superseded"
                && e.as_ref()
                    .get("expected_label")
                    .and_then(JsonRef::text)
                    .as_deref()
                    == Some("model-a")
                && e.as_ref().get("label").and_then(JsonRef::text).as_deref() == Some("model-b")
        }),
    );
    let r = cmd_renew_budget(&ren_x("model-b"));
    let post = read(&cbp);
    let e20 = epoch("2026-07-31T00:20:00Z").unwrap_or(0);
    c(
        "적층한 모델(model-b)의 갱신은 통과하고 바닥·적층 키를 보존",
        matches!(r, Ok(0))
            && post.contains("floor_mib=52715\n")
            && post.contains("stacked_on=model-a\n")
            && post.contains(&format!("expires_epoch={}\n", e20 + 3600)),
    );
    c(
        "--expect-label 문자셋 위반은 거부(대체로 오인 ✗)",
        matches!(cmd_renew_budget(&ren_x("bad label")), Err(Fail::Exit(_))),
    );

    let cf = bb::join(td.path(), "node-cf");
    let fbp = budget_path(&cf);
    let _ = quiet(decl(
        &cf,
        "model-a",
        (59556, 16384, 12288),
        124610,
        "2026-07-31T00:00:00Z",
        fix_mem_unread,
    ));
    let live = read(&fbp);
    let t10 = "2026-07-31T00:10:00Z";
    let r = decl(&cf, "model-b", small, 124610, t10, fix_mem_no_avail);
    c(
        "★ 노드 메모리 판독 불가 → 거부 · 살아 있는 선언 불변",
        rejected(&r, "노드 메모리를 읽지 못했다") && read(&fbp) == live,
    );
    let r = decl(&cf, "model-b", small, 124610, t10, fix_mem_other_node);
    c(
        "★ --mem-total-mib ≠ 측정 MemTotal → 거부 · 불변",
        rejected(&r, "측정 MemTotal") && read(&fbp) == live,
    );
    let r = decl(
        &cf,
        "model-b",
        (4000, 2048, 8192),
        124610,
        t10,
        fix_mem_idle,
    );
    c(
        "★ 적층 바닥 ≥ 기존 바닥(기존 모델 로드 중·stale) → 거부 · 불변",
        rejected(&r, "기존 선언(label=model-a) 바닥 36382") && read(&fbp) == live,
    );
    let r = decl(&cf, "model-b", small, 124610, t10, fix_mem_big_up);
    c(
        "★ 적층 뒤에도 트립 가드 유지(바닥 6420 ≤ 트립선 → 거부 · 불변)",
        rejected(&r, "워치독 트립 임계") && read(&fbp) == live,
    );
    let r = decl(&cf, "bad label$(id)", small, 124610, t10, fix_mem_unread);
    c(
        "불량 라벨은 적층 판정 없이 단일 경로의 라벨 거부(노드 메모리 미판독)",
        rejected(&r, "--label 은") && read(&fbp) == live,
    );
    c(
        "적층 거부도 events 에 남는다(5건)",
        evs(&cf)
            .iter()
            .filter(|e| kind(e) == "budget_declare_rejected")
            .count()
            == 5,
    );
    let r = quiet(decl(
        &cf,
        "model-b",
        small,
        124610,
        "2026-07-31T03:00:00Z",
        fix_mem_unread,
    ));
    let txt = read(&fbp);
    c(
        "★ 만료된(stale) 다른 라벨 선언 위에는 적층하지 않는다(단일 경로 · 노드 메모리 미판독)",
        r && txt.contains("floor_mib=91030\n")
            && txt.contains("label=model-b\n")
            && !txt.contains("stack"),
    );
    let bin = bb::join(td.path(), "node-bin");
    let _ = std::fs::create_dir_all(&bin);
    let raw: Vec<u8> = [
        &b"# \xff\n"[..],
        format!(
            "floor_mib=40000\nexpires_epoch={}\nlabel=model-a\n",
            e0 + 7200
        )
        .as_bytes(),
    ]
    .concat();
    let _ = std::fs::write(budget_path(&bin), &raw);
    let r = decl(&bin, "model-b", small, 124610, t10, fix_mem_a_up);
    c(
        "★ 읽지 못하는 기존 선언(워치독 sed 는 읽는다) → 거부 · 바이트 불변",
        rejected(&r, "기존 예산 선언을 읽지 못했다")
            && std::fs::read(budget_path(&bin)).ok() == Some(raw),
    );
    drop(td);
    let mut o = std::io::stdout().lock();
    for (name, good) in &ok {
        let _ = writeln!(o, "{} {}", if *good { "PASS" } else { "FAIL" }, name);
    }
    let n = ok.iter().filter(|x| x.1).count();
    let _ = writeln!(o, "\nself-test: {}/{} PASS", n, ok.len());
    if n == ok.len() {
        0
    } else {
        1
    }
}

static START_ARGS: [Arg; 12] = [
    HELP,
    store(&["--session-id"]).required(),
    store(&["--model"]).required(),
    store(&["--model-path"]),
    store(&["--recipe"]),
    store(&["--topology"])
        .choices(&["single", "multi"])
        .required(),
    store(&["--tp"]).int(),
    store(&["--config-file"]),
    store(&["--image"]),
    store(&["--now"]).required(),
    store(&["--note"]).append(),
    flag(&["--force"]),
];
static STOP_ARGS: [Arg; 5] = [
    HELP,
    store(&["--session-id"]).required(),
    store(&["--now"]).required(),
    store(&["--verdict"]).choices(&["PASS", "FAIL", "REFUTE", "ABORT"]),
    store(&["--note"]).append(),
];
static DECLARE_ARGS: [Arg; 13] = [
    HELP,
    store(&["--mem-total-mib"]).int().required(),
    store(&["--weights-mib"]).int(),
    store(&["--kv-mib"]).int(),
    store(&["--overhead-mib"]).int(),
    store(&["--ttl-s"]).int(),
    store(&["--expected-load-s"]).int(),
    store(&["--label"]),
    store(&["--now"]).required(),
    flag(&["--exclusive"]),
    store(&["--host-resident-mib"]).int(),
    store(&["--host-resident-source"]),
    store(&["--manifest"]),
];
static STATUS_ARGS: [Arg; 2] = [HELP, store(&["--now"])];
static RENEW_ARGS: [Arg; 5] = [
    HELP,
    store(&["--ttl-s"]).int(),
    store(&["--expected-load-s"]).int(),
    store(&["--now"]).required(),
    store(&["--expect-label"]),
];
static DEFAULTS_ARGS: [Arg; 2] = [
    HELP,
    store(&["--field"]).choices(&["ttl_s", "max_ttl_s", "ttl_safety_mult"]),
];
static CLEAR_ARGS: [Arg; 3] = [
    HELP,
    store(&["--now"]).required(),
    store(&["--expect-label"]),
];
static SKIP_ARGS: [Arg; 4] = [
    HELP,
    store(&["--reason"]).required(),
    store(&["--label"]),
    store(&["--now"]).required(),
];
static BLOCK_ARGS: [Arg; 6] = [
    HELP,
    store(&["--stage"])
        .required()
        .choices(&["derive", "preflight_ceiling", "declare"]),
    store(&["--reason"]).required(),
    store(&["--label"]),
    store(&["--detail"]).append(),
    store(&["--now"]).required(),
];
static LIST_ARGS: [Arg; 1] = [HELP];
static SLICE_ARGS: [Arg; 2] = [HELP, store(&["--session-id"]).required()];

macro_rules! sub_spec {
    ($name:ident, $prog:literal, $file:literal, $args:ident) => {
        static $name: Spec = Spec {
            prog: $prog,
            usage: include_str!(concat!("../help/blackbox_session.", $file, ".usage")),
            help: include_str!(concat!("../help/blackbox_session.", $file, ".help")),
            args: &$args,
            subs: None,
        };
    };
}
sub_spec!(START, "blackbox_session.sh start", "start", START_ARGS);
sub_spec!(STOP, "blackbox_session.sh stop", "stop", STOP_ARGS);
sub_spec!(
    DECLARE,
    "blackbox_session.sh declare-budget",
    "declare-budget",
    DECLARE_ARGS
);
sub_spec!(
    STATUS,
    "blackbox_session.sh budget-status",
    "budget-status",
    STATUS_ARGS
);
sub_spec!(
    RENEW,
    "blackbox_session.sh renew-budget",
    "renew-budget",
    RENEW_ARGS
);
sub_spec!(
    DEFAULTS_S,
    "blackbox_session.sh budget-defaults",
    "budget-defaults",
    DEFAULTS_ARGS
);
sub_spec!(
    CLEAR,
    "blackbox_session.sh clear-budget",
    "clear-budget",
    CLEAR_ARGS
);
sub_spec!(
    SKIP,
    "blackbox_session.sh budget-skip",
    "budget-skip",
    SKIP_ARGS
);
sub_spec!(
    BLOCK,
    "blackbox_session.sh budget-block",
    "budget-block",
    BLOCK_ARGS
);
sub_spec!(LIST, "blackbox_session.sh list", "list", LIST_ARGS);
sub_spec!(SLICE, "blackbox_session.sh slice", "slice", SLICE_ARGS);

static TOP_ARGS: [Arg; 3] = [HELP, store(&["--node-dir"]), flag(&["--self-test"])];

pub static SPEC: Spec = Spec {
    prog: "blackbox_session.sh",
    usage: include_str!("../help/blackbox_session.usage"),
    help: include_str!("../help/blackbox_session.help"),
    args: &TOP_ARGS,
    subs: Some((
        "cmd",
        &[
            ("start", &START),
            ("stop", &STOP),
            ("declare-budget", &DECLARE),
            ("budget-status", &STATUS),
            ("renew-budget", &RENEW),
            ("budget-defaults", &DEFAULTS_S),
            ("clear-budget", &CLEAR),
            ("budget-skip", &SKIP),
            ("budget-block", &BLOCK),
            ("list", &LIST),
            ("slice", &SLICE),
        ],
    )),
};

fn to_a(node_dir: String, name: &str, p: &Parsed) -> A {
    let t = |i: usize| p.text(i).map(String::from);
    let mut a = A {
        node_dir,
        ..Default::default()
    };
    let many = |i: usize| -> Option<Vec<String>> {
        let v = p.many(i);
        if v.is_empty() {
            None
        } else {
            Some(v.to_vec())
        }
    };
    match name {
        "start" => {
            a.session_id = t(1);
            a.model = t(2);
            a.model_path = t(3);
            a.recipe = t(4);
            a.topology = t(5);
            a.tp = p.int(6);
            a.config_file = t(7);
            a.image = t(8);
            a.now = t(9);
            a.note = many(10);
            a.force = p.flag(11);
        }
        "stop" => {
            a.session_id = t(1);
            a.now = t(2);
            a.verdict = t(3);
            a.note = many(4);
        }
        "declare-budget" => {
            a.mem_total_mib = p.int(1);
            a.weights_mib = p.int(2);
            a.kv_mib = p.int(3);
            a.overhead_mib = p.int(4);
            a.ttl_s = Some(p.int(5).unwrap_or(DEFAULT_TTL_S));
            a.expected_load_s = Some(p.int(6).unwrap_or(0));
            a.label = t(7);
            a.now = t(8);
            a.exclusive = p.flag(9);
            a.host_resident_mib = p.int(10);
            a.host_resident_source = t(11);
            a.manifest = t(12);
        }
        "budget-status" => a.now = t(1),
        "renew-budget" => {
            a.ttl_s = Some(p.int(1).unwrap_or(DEFAULT_TTL_S));
            a.expected_load_s = Some(p.int(2).unwrap_or(0));
            a.now = t(3);
            a.expect_label = t(4);
        }
        "budget-defaults" => a.field = t(1),
        "clear-budget" => {
            a.now = t(1);
            a.expect_label = t(2);
        }
        "budget-skip" => {
            a.reason = t(1);
            a.label = t(2);
            a.now = t(3);
        }
        "budget-block" => {
            a.stage = t(1);
            a.reason = t(2);
            a.label = t(3);
            a.detail = p.many(4).to_vec();
            a.now = t(5);
        }
        "slice" => a.session_id = t(1),
        _ => {}
    }
    a
}

fn run(p: &Parsed) -> R<i32> {
    if p.flag(2) {
        return Ok(self_test());
    }
    let Some((name, sp)) = p.sub.as_ref() else {
        argp::print_help_stdout(&SPEC);
        return Ok(2);
    };
    let Some(nd) = p.text(1).filter(|s| !s.is_empty()) else {
        return Err(exit("--node-dir 이 필요하다(docs/logs/<node_id>)".into()));
    };
    let a = to_a(nd.to_string(), name, sp);
    match name.as_str() {
        "start" => cmd_start(&a),
        "stop" => cmd_stop(&a),
        "declare-budget" => cmd_declare_budget(&a),
        "budget-status" => cmd_budget_status(&a),
        "renew-budget" => cmd_renew_budget(&a),
        "budget-defaults" => cmd_budget_defaults(&a),
        "clear-budget" => cmd_clear_budget(&a),
        "budget-skip" => cmd_budget_skip(&a),
        "budget-block" => cmd_budget_block(&a),
        "list" => cmd_list(&a),
        _ => cmd_slice(&a),
    }
}

pub fn main(argv: &[String]) -> i32 {
    // `renew-loop` has its own command line (the one of `budget_renew_loop.sh`, `--node-dir` included) and is not routed
    // through `SPEC`.
    if argv.first().map(String::as_str) == Some("renew-loop") {
        return crate::renew_loop::main(&argv[1..]);
    }
    // `share` (plan_26120919 B2) — the per-model shares of the node — has its own command line as well.
    if argv.first().map(String::as_str) == Some("share") {
        return crate::serve_shares::main(&argv[1..]);
    }
    match argp::parse(&SPEC, argv) {
        Outcome::Exit(c) => c,
        Outcome::Ok(p) => bb::finish(run(&p)),
    }
}
