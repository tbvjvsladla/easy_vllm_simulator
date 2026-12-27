//! `blackbox_eta.py` — the ETA engine and envelope feedback of the node blackbox (plan_26073109 §2.2, dual rule
//! plan_26081415 C1-A). Same command line, exit codes, texts and files as the original; the decision functions
//! (`compute_eta`, `max_rate_mib_s`, `trip_threshold_mib`, `validate_params`, `replay_samples`) keep the original's
//! arithmetic (IEEE doubles where Python used `float`, integer floor of the dual-rule ceiling) so every TRIP decision is
//! the same. This module is also the single owner of `DEFAULTS` for the other blackbox ports (they derive, never copy).
//!
//! Exit codes: 0 = success · 1 = argument/input refused · 2 = self-test failed (argparse usage errors are 2 as well).

use crate::argp::{self, flag, store, Arg, Outcome, Spec, HELP};
use crate::bb::{self, fr, repr, JsonRef, OpenJson, ScalarNumber, R};
use crate::py;
use crate::raise::Raised;
use agent_runtime_support::serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;

pub const SCHEMA_VERSION: i64 = 1;
pub const ETA_FLOOR_MULTIPLIER: f64 = 1.5;
pub const MAX_RATE_DISABLED: i64 = 0;
pub const ENVELOPE_META_KEYS: [&str; 1] = ["provenance"];

/// One default: an int or a float, as written in the original's `DEFAULTS` dict.
#[derive(Clone, Copy)]
pub enum D {
    F(f64),
    I(i64),
}

/// `DEFAULTS`, in the original's key order (initial arbitrary values; see the original's header).
pub const DEFAULTS: [(&str, D); 12] = [
    ("kill_latency_s", D::F(4.0)),
    ("detect_margin_s", D::F(2.0)),
    ("debounce_polls", D::F(3.0)),
    ("agent_act_s", D::F(300.0)),
    ("agent_notify_s", D::F(900.0)),
    ("min_rate_mib_s", D::F(1.0)),
    ("poll_interval_s", D::F(1.0)),
    ("decl_margin_mib", D::I(3072)),
    ("decl_min_ceiling_mib", D::I(8192)),
    ("hard_floor_mib", D::F(5120.0)),
    // plan_26121404: smoothing window (s) of the fall rate and the dual-rule hold rate (MiB/s; overrides the derived one).
    ("rate_window_s", D::I(3)),
    ("hold_rate_mib_s", D::I(4000)),
];

/// The dual rule's absolute band. It has no default: it is the node's memory-watchdog floor, manifest
/// `host_safety.mem_floor_mib` (plan_26120817 D12 — one concept, one owner). The installer reads the manifest and passes
/// it as `--set abs_band_mib=<MiB>`; without it the parameters are refused (`validate_params`), never filled in.
pub const ABS_BAND_KEY: &str = "abs_band_mib";

/// The parameters without a default (supplied by the caller from their owner).
pub const REQUIRED_KEYS: [&str; 1] = [ABS_BAND_KEY];

pub fn is_default_key(k: &str) -> bool {
    DEFAULTS.iter().any(|(n, _)| *n == k)
}

/// A parameter this engine accepts: a key of [`DEFAULTS`] or of [`REQUIRED_KEYS`].
pub fn is_param_key(k: &str) -> bool {
    is_default_key(k) || REQUIRED_KEYS.contains(&k)
}

/// Every accepted parameter name, sorted (the `가능:` list of the refusal messages).
fn param_names() -> Vec<&'static str> {
    let mut v: Vec<&str> = DEFAULTS.iter().map(|x| x.0).chain(REQUIRED_KEYS).collect();
    v.sort();
    v
}

/// The band of a node: its manifest `host_safety.mem_floor_mib` (read by the single reader
/// `role_contract::host_safety_floor::read_mem_floor_mib`: absent, `__REQUIRED__`, non-integer or sourceless is an
/// error) and the source to record next to it. The one way the blackbox programs turn a manifest into a band.
pub fn manifest_band(manifest_path: &str) -> Result<(i64, String), String> {
    let text = std::fs::read(manifest_path).map_err(|e| format!("{manifest_path} 판독 실패: {e}"))?;
    let manifest = agent_runtime_support::yaml::from_slice(&text)
        .map_err(|e| format!("{manifest_path} manifest YAML 판독 실패: {e}"))?;
    let (mib, source) = role_contract::host_safety_floor::read_mem_floor_mib(&manifest)?;
    let mib = i64::try_from(mib).map_err(|_| format!("manifest host_safety.mem_floor_mib 범위 밖: {mib}"))?;
    Ok((
        mib,
        format!("manifest:host_safety.mem_floor_mib({source})"),
    ))
}

/// The declared lower bound of the kill latency of a node: manifest `host_safety.kill_latency_floor_s` with its
/// mandatory `kill_latency_floor_source`. `Ok(None)` = not declared (the envelope keeps measured / DEFAULTS); a value
/// without a source, or a non-positive value, is an error (a floor without a recorded origin is never read).
pub fn manifest_kill_latency_floor(manifest_path: &str) -> Result<Option<(f64, String)>, String> {
    let text = std::fs::read(manifest_path).map_err(|e| format!("{manifest_path} 판독 실패: {e}"))?;
    let manifest = agent_runtime_support::yaml::from_slice(&text)
        .map_err(|e| format!("{manifest_path} manifest YAML 판독 실패: {e}"))?;
    let Some(block) = manifest.get("host_safety") else {
        return Ok(None);
    };
    let Some(value) = block.get("kill_latency_floor_s") else {
        return Ok(None);
    };
    let secs = value
        .as_f64()
        .filter(|s| s.is_finite() && *s > 0.0)
        .ok_or_else(|| format!("manifest host_safety.kill_latency_floor_s 가 양수가 아니다(got={value})"))?;
    let source = block
        .get("kill_latency_floor_source")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "manifest host_safety.kill_latency_floor_source 부재 — 값 옆 출처가 없으면 읽지 않는다".to_string())?;
    Ok(Some((secs, source.to_owned())))
}

pub fn manifest_hard_floor(manifest_path: &str) -> Result<Option<(u64, String)>, String> {
    let text = std::fs::read(manifest_path).map_err(|e| format!("{manifest_path}: {e}"))?;
    let manifest = agent_runtime_support::yaml::from_slice(&text).map_err(|e| e.to_string())?;
    role_contract::host_safety_floor::read_hard_floor_mib(&manifest)
}

const BAND_MISSING: &str = "abs_band_mib 미지정 — 노드 manifest host_safety.mem_floor_mib 를 --set abs_band_mib=<MiB> 로 넘겨라(기본값 없음 · plan_26120817 D12)";

fn band_missing() -> Raised {
    Raised::new("ValueError", BAND_MISSING)
}

fn dv(value: D) -> OpenJson {
    match value {
        D::F(value) => OpenJson::float(value),
        D::I(value) => int(value),
    }
}

pub(crate) fn default_float(key: &str) -> f64 {
    match DEFAULTS.iter().find(|(name, _)| *name == key).unwrap().1 {
        D::F(value) => value,
        D::I(value) => value as f64,
    }
}

/// The integer value of a default (`int(DEFAULTS[k])`).
pub fn default_int(k: &str) -> i64 {
    match DEFAULTS.iter().find(|(n, _)| *n == k).map(|x| x.1) {
        Some(D::I(n)) => n,
        Some(D::F(x)) => x as i64,
        None => panic!("no default {k}"),
    }
}

#[derive(Default)]
pub struct Params(BTreeMap<String, OpenJson>);

impl Params {
    pub(crate) fn set(&mut self, key: &str, value: OpenJson) {
        self.0.insert(key.to_owned(), value);
    }

    pub(crate) fn get(&self, key: &str) -> Option<JsonRef<'_>> {
        self.0.get(key).map(OpenJson::as_ref)
    }
}

pub fn defaults() -> Params {
    Params(
        DEFAULTS
            .into_iter()
            .map(|(key, value)| (key.to_owned(), dv(value)))
            .collect(),
    )
}

fn merged(params: Option<&Params>) -> Params {
    let mut effective = defaults();
    if let Some(params) = params {
        for (key, value) in &params.0 {
            if is_param_key(key) {
                effective.set(key, value.clone());
            }
        }
    }
    effective
}

/// Configuration parameters can use decimal strings, integers or floating values.
pub(crate) fn as_float(value: JsonRef<'_>) -> Result<f64, Raised> {
    if let Some(number) = value.number() {
        return match number {
            ScalarNumber::Integer(n) => Ok(n as f64),
            ScalarNumber::Float(n) => Ok(n),
            ScalarNumber::Wide(n) => n
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .ok_or_else(|| Raised::new("OverflowError", "int too large to convert to float")),
        };
    }
    if let Some(flag) = value.boolean() {
        return Ok(f64::from(u8::from(flag)));
    }
    if let Some(text) = value.string() {
        return match text.as_str() {
            Some(text) => bb::parse_float(text),
            None => Err(Raised::new(
                "ValueError",
                &format!("could not convert string to float: {}", text.repr()),
            )),
        };
    }
    Err(Raised::new(
        "TypeError",
        &format!(
            "float() argument must be a string or a real number, not '{}'",
            value.type_name()
        ),
    ))
}

pub(crate) fn numeric_value(value: JsonRef<'_>) -> Result<f64, Raised> {
    if matches!(value.type_name(), "int" | "float" | "bool") {
        as_float(value)
    } else {
        Err(Raised::new(
            "TypeError",
            &format!(
                "'<=' not supported between instances of 'float' and '{}'",
                value.type_name()
            ),
        ))
    }
}

fn g<'a>(params: &'a Params, key: &str) -> JsonRef<'a> {
    params.get(key).expect("merged params hold every default")
}

/// The absolute band of merged parameters; an error when the caller did not supply it (no default).
fn band<'a>(params: &'a Params) -> Result<JsonRef<'a>, Raised> {
    params.get(ABS_BAND_KEY).ok_or_else(band_missing)
}

/// The band as recorded in a verdict or a replay: the value, or `null` when it was not supplied (only judged rules
/// that need it fail).
fn band_or_null(params: &Params) -> OpenJson {
    params
        .get(ABS_BAND_KEY)
        .map_or_else(null, JsonRef::to_owned)
}

/// Kill latency + detect margin + the (N-1) polls the debounce delays the kill.
pub fn runway_s(params: &Params) -> Result<f64, Raised> {
    Ok(as_float(g(params, "kill_latency_s"))?
        + as_float(g(params, "detect_margin_s"))?
        + (as_float(g(params, "debounce_polls"))? - 1.0) * as_float(g(params, "poll_interval_s"))?)
}

/// Python `a // b` for floats.
pub fn floordiv(a: f64, b: f64) -> f64 {
    let m = a % b;
    let mut div = (a - m) / b;
    if m != 0.0 && ((b < 0.0) != (m < 0.0)) {
        div -= 1.0;
    }
    if div != 0.0 {
        let f = div.floor();
        if div - f > 0.5 {
            f + 1.0
        } else {
            f
        }
    } else {
        0.0_f64.copysign(a / b)
    }
}

/// `max_rate_mib_s(mem_total_mib, params)`: the dual-rule switch rate `int(mem_total // runway)`; None when unknown.
pub fn max_rate_mib_s(
    mem_total_mib: Option<i64>,
    params: Option<&Params>,
) -> Result<Option<i64>, Raised> {
    let Some(mt) = mem_total_mib.filter(|m| *m > 0) else {
        return Ok(None);
    };
    let p = merged(params);
    Ok(Some(floordiv(mt as f64, runway_s(&p)?) as i64))
}

fn int(value: i64) -> OpenJson {
    OpenJson::Native(json!(value))
}

fn text(value: &str) -> OpenJson {
    OpenJson::Native(json!(value))
}

fn null() -> OpenJson {
    OpenJson::Native(Value::Null)
}

fn opt_int(value: Option<i64>) -> OpenJson {
    value.map_or_else(null, int)
}

fn opt_f(value: Option<f64>) -> OpenJson {
    value.map_or_else(null, OpenJson::float)
}

pub fn round3(x: f64) -> f64 {
    bb::round_decimal(x, 3)
}

/// The verdict of `compute_eta`.
#[derive(Clone, Debug)]
pub struct Eta {
    pub max_rate_mib_s: Option<i64>,
    abs_band_mib: OpenJson,
    pub eta_zero_s: Option<f64>,
    pub eta_actionable_s: Option<f64>,
    pub band: &'static str,
    pub trip: bool,
    pub reason: &'static str,
    pub rule: &'static str,
}

impl Eta {
    fn to_json(&self) -> OpenJson {
        OpenJson::object([
            ("max_rate_mib_s", opt_int(self.max_rate_mib_s)),
            ("abs_band_mib", self.abs_band_mib.clone()),
            ("eta_zero_s", opt_f(self.eta_zero_s)),
            ("eta_actionable_s", opt_f(self.eta_actionable_s)),
            ("band", text(self.band)),
            ("trip", OpenJson::Native(json!(self.trip))),
            ("reason", text(self.reason)),
            ("rule", text(self.rule)),
        ])
    }
}

/// `compute_eta(mem_avail_mib, rate_mib_s, params, mem_total_mib)` — pure. `rate` positive = falling.
pub fn compute_eta(
    mem: f64,
    rate: Option<f64>,
    params: Option<&Params>,
    mem_total_mib: Option<i64>,
) -> Result<Eta, Raised> {
    let p = merged(params);
    if mem < 0.0 {
        return Err(Raised::new("ValueError", "mem_avail_mib must be >= 0"));
    }
    let ceiling = max_rate_mib_s(mem_total_mib, Some(&p))?;
    let band_v = band_or_null(&p);
    let mk = |eta_zero_s, eta_actionable_s, band, trip, reason, rule| Eta {
        max_rate_mib_s: ceiling,
        abs_band_mib: band_v.clone(),
        eta_zero_s,
        eta_actionable_s,
        band,
        trip,
        reason,
        rule,
    };
    let min_rate = numeric_value(g(&p, "min_rate_mib_s"))?;
    if mem <= numeric_value(g(&p, "hard_floor_mib"))? {
        let ez = match rate {
            Some(r) if r != 0.0 && r >= min_rate => Some(round3(mem / r)),
            _ => None,
        };
        return Ok(mk(ez, None, "trip", true, "hard_floor", "hard_floor"));
    }
    // `not (rate < min_rate)` on purpose: a NaN rate goes on to the ETA rule, as in the original.
    let r = match rate {
        Some(r) if r.partial_cmp(&min_rate) != Some(std::cmp::Ordering::Less) => r,
        _ => return Ok(mk(None, None, "green", false, "rate_below_min", "min_rate")),
    };
    let eta_zero = mem / r;
    if let Some(c) = ceiling {
        if r >= c as f64 {
            let trip = mem <= numeric_value(band(&p)?)?;
            return Ok(mk(
                Some(round3(eta_zero)),
                None,
                if trip { "trip" } else { "red" },
                trip,
                if trip { "abs_band" } else { "abs_band_hold" },
                "abs_band",
            ));
        }
    }
    let dm = numeric_value(g(&p, "detect_margin_s"))?;
    let eta_act = eta_zero - (runway_s(&p)? - dm);
    let trip = eta_act <= dm;
    let band = if trip {
        "trip"
    } else if eta_act <= numeric_value(g(&p, "agent_act_s"))? {
        "red"
    } else if eta_act <= numeric_value(g(&p, "agent_notify_s"))? {
        "amber"
    } else {
        "green"
    };
    Ok(mk(
        Some(round3(eta_zero)),
        Some(round3(eta_act)),
        band,
        trip,
        "ok",
        "eta",
    ))
}

/// `trip_threshold_mib(rate, params, mem_total_mib)`: the MemAvailable at which this rate trips.
pub fn trip_threshold_mib(
    rate: Option<f64>,
    params: Option<&Params>,
    mem_total_mib: Option<i64>,
) -> Result<Option<f64>, Raised> {
    let p = merged(params);
    let Some(r) = rate else {
        return Ok(None);
    };
    if r < numeric_value(g(&p, "min_rate_mib_s"))? {
        return Ok(None);
    }
    let ceiling = max_rate_mib_s(mem_total_mib, Some(&p))?;
    if let Some(c) = ceiling {
        if r >= c as f64 {
            return Ok(Some(as_float(band(&p)?)?));
        }
    }
    Ok(Some(bb::round_decimal(r * runway_s(&p)?, 1)))
}

fn raw_get(params: &Params, k: &str) -> OpenJson {
    params
        .get(k)
        .map(JsonRef::to_owned)
        .unwrap_or_else(|| dv(DEFAULTS.iter().find(|(n, _)| *n == k).unwrap().1))
}

/// `validate_params(params)`: the floor guards. `(ok, reasons)`; never corrects a value silently.
pub fn validate_params(params: &Params) -> Result<(bool, Vec<String>), Raised> {
    let mut errs: Vec<String> = vec![];
    let p = merged(Some(params));
    let kl = as_float(g(&p, "kill_latency_s"))?;
    let dm = as_float(g(&p, "detect_margin_s"))?;
    let db = as_float(g(&p, "debounce_polls"))?;
    let floor = kl * ETA_FLOOR_MULTIPLIER;
    let runway = runway_s(&p)?;
    if kl <= 0.0 {
        errs.push("kill_latency_s must be > 0".into());
    }
    if dm <= 0.0 {
        errs.push("detect_margin_s must be > 0".into());
    }
    let bad_db = if db < 1.0 {
        true
    } else {
        db != bb::trunc_float(db)?
    };
    if bad_db {
        errs.push(format!(
            "debounce_polls must be an integer >= 1 (got {})",
            fr(db)
        ));
    }
    if as_float(g(&p, "poll_interval_s"))? <= 0.0 {
        errs.push("poll_interval_s must be > 0".into());
    }
    if as_float(g(&p, "rate_window_s"))? < 1.0 {
        errs.push("rate_window_s must be >= 1".into());
    }
    if as_float(g(&p, "hold_rate_mib_s"))? <= 0.0 {
        errs.push("hold_rate_mib_s must be > 0".into());
    }
    if runway < floor {
        errs.push(format!(
            "runway(kill_latency+detect_margin)={}s < floor(kill_latency*{})={}s",
            bb::fixed(runway, 2),
            bb::fixed(ETA_FLOOR_MULTIPLIER, 1),
            bb::fixed(floor, 2)
        ));
    }
    if as_float(g(&p, "decl_margin_mib"))? < 0.0 {
        errs.push("decl_margin_mib must be >= 0".into());
    }
    if as_float(g(&p, "decl_min_ceiling_mib"))? <= as_float(g(&p, "hard_floor_mib"))? {
        errs.push(format!(
            "decl_min_ceiling_mib({}) must exceed hard_floor_mib({}) — 최소상한이 절대바닥 이하면 어떤 선언도 거부되지 않아 가드가 무력해진다",
            g(&p, "decl_min_ceiling_mib").display(),
            g(&p, "hard_floor_mib").display()
        ));
    }
    match p.get(ABS_BAND_KEY) {
        None => errs.push(BAND_MISSING.into()),
        Some(b) if as_float(b)? <= as_float(g(&p, "hard_floor_mib"))? => errs.push(format!(
            "abs_band_mib({}) must exceed hard_floor_mib({}) — 밴드가 절대바닥 이하면 이중규칙이 상한 위 구간을 조용히 무장해제한다",
            b.display(),
            g(&p, "hard_floor_mib").display()
        )),
        Some(_) => {}
    }
    for k in ["agent_act_s", "agent_notify_s"] {
        if as_float(raw_get(params, k).as_ref())? <= runway {
            errs.push(format!(
                "{k} must exceed runway {}s (에이전트 구간이 데몬 구간보다 안쪽일 수 없음)",
                bb::fixed(runway, 2)
            ));
        }
    }
    if as_float(raw_get(params, "agent_notify_s").as_ref())?
        <= as_float(raw_get(params, "agent_act_s").as_ref())?
    {
        errs.push("agent_notify_s must exceed agent_act_s".into());
    }
    Ok((errs.is_empty(), errs))
}

/// Python `round(x)` to an int (half to even).
fn round_int(x: f64) -> i64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 {
        let t = x.trunc();
        if (t as i64) % 2 == 0 {
            t as i64
        } else {
            r as i64
        }
    } else {
        r as i64
    }
}

/// `emit_shell_params(params, path, mem_total_mib, mem_total_source, abs_band_source)`: the constants the 1 s hot loop
/// sources. Refused when the band (no default) was not supplied; its source is written next to it.
pub fn emit_shell_params(
    params: Option<&Params>,
    path: &str,
    mem_total_mib: Option<i64>,
    mem_total_source: Option<&str>,
    abs_band_source: &str,
) -> Result<i64, Raised> {
    let p = merged(params);
    // The band is the node floor from its owner (no default): a parameter file without it is not written.
    band(&p)?;
    let mut lines: Vec<String> = vec![
        "# generated by blackbox_eta.sh -- 편집 금지(재생성으로 갱신)".into(),
        "# 산식: eta_actionable = mem_avail/rate - kill_latency ; TRIP <=> eta_actionable <= detect_margin".into(),
        "# 핫루프는 등가 형태를 정수로 쓴다: TRIP <=> mem_avail_mib*1000 <= rate_mib_s*RUNWAY_MS".into(),
        "# 이중규칙(C1-A): rate >= BB_MAX_RATE_MIB_S 이면 위 식 대신 TRIP <=> mem <= BB_ABS_BAND_MIB".into(),
    ];
    lines.push(format!("# abs_band_mib 출처: {abs_band_source}"));
    let runway_ms = round_int(runway_s(&p)? * 1000.0);
    let max_rate = max_rate_mib_s(mem_total_mib, Some(&p))?;
    for (key, value) in &p.0 {
        lines.push(format!(
            "BB_{}={}",
            key.to_uppercase(),
            value.as_ref().display()
        ));
    }
    lines.push(format!("BB_RUNWAY_MS={runway_ms}"));
    let deb = g(&p, "debounce_polls").integer_text()?;
    lines.push(format!("BB_DEBOUNCE_N={deb}"));
    lines.push(format!(
        "# mem_total 출처: {}",
        mem_total_source
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown")
    ));
    lines.push(format!("BB_MEM_TOTAL_MIB={}", mem_total_mib.unwrap_or(0)));
    if max_rate.is_none() {
        lines.push(
            "# ⚠ mem_total 미상 → 이중규칙 OFF. 상한 위 구간은 옛 규칙(무조건 트립)이다.".into(),
        );
    }
    lines.push(format!(
        "BB_MAX_RATE_MIB_S={}",
        max_rate.unwrap_or(MAX_RATE_DISABLED)
    ));
    bb::write_atomic(path, &(lines.join("\n") + "\n"))?;
    Ok(runway_ms)
}

/// `load_envelope(node_dir)`: `{}` when stat fails, like `os.path.exists`.
fn load_envelope(node_dir: &str) -> Result<OpenJson, Raised> {
    let path = bb::join(node_dir, "envelope.json");
    let Ok(metadata) = std::fs::metadata(&path) else {
        return Ok(OpenJson::Native(json!({})));
    };
    if metadata.is_dir() {
        return Err(Raised::os(
            &std::io::Error::from_raw_os_error(libc::EISDIR),
            &path,
        ));
    }
    if !metadata.is_file() {
        return Err(Raised::new(
            "OSError",
            &format!("not a regular file: {path}"),
        ));
    }
    OpenJson::read(&path)
}

pub fn read_mem_total_mib() -> Option<i64> {
    read_mem_total_from("/proc/meminfo")
}

pub fn read_mem_total_from(path: &str) -> Option<i64> {
    let text = bb::read_text(path).ok()?;
    meminfo_mib(&text, "MemTotal")
}

/// One `/proc/meminfo` field (`<key>: <kB> kB`) in MiB from the file's text; None when the first `<key>:` line has no
/// integer value or there is no such line. The single parse of that file — the serving-budget co-resident stacking
/// (`blackbox_session`, plan_26111708 B L6) reads MemTotal/MemAvailable through it instead of a second parser.
pub fn meminfo_mib(text: &str, key: &str) -> Option<i64> {
    let head = format!("{key}:");
    for ln in bb::text_lines(text) {
        if ln.starts_with(&head) {
            let f = ln.split_whitespace().collect::<Vec<_>>();
            let v = bb::py_int_text(f.get(1)?)?;
            return Some((v as f64 / 1024.0) as i64);
        }
    }
    None
}

/// `read_csv_lines(path)`: raw, `.gz` or `.zst` samples as lines; None on failure.
pub fn read_csv_lines(path: &str) -> Option<Vec<String>> {
    if path.ends_with(".zst") {
        let out = crate::proc::run(
            &["zstd".to_string(), "-dc".to_string(), path.to_string()],
            None,
            Some(300),
        )
        .ok()?;
        if out.returncode != 0 {
            return None;
        }
        return Some(py::splitlines(&out.stdout));
    }
    let bytes = std::fs::read(path).ok()?;
    let data = if path.ends_with(".gz") {
        crate::gz::decompress(&bytes).ok()?
    } else {
        bytes
    };
    Some(py::splitlines(&bb::universal_newlines(
        &String::from_utf8_lossy(&data),
    )))
}

/// `resolve_mem_total(node_dir, explicit)`: (MiB, source) — explicit > /proc/meminfo > envelope.derived.
pub fn resolve_mem_total(
    node_dir: Option<&str>,
    explicit: Option<i64>,
) -> Result<(Option<i64>, String), Raised> {
    resolve_mem_total_with(node_dir, explicit, read_mem_total_mib())
}

pub fn resolve_mem_total_with(
    node_dir: Option<&str>,
    explicit: Option<i64>,
    measured: Option<i64>,
) -> Result<(Option<i64>, String), Raised> {
    if let Some(e) = explicit.filter(|e| *e != 0) {
        return Ok((Some(e), "explicit:--mem-total-mib".into()));
    }
    if let Some(mt) = measured.filter(|m| *m != 0) {
        return Ok((Some(mt), "measured:/proc/meminfo MemTotal".into()));
    }
    if let Some(nd) = node_dir.filter(|n| !n.is_empty()) {
        let env = load_envelope(nd)?;
        let env = env.as_ref();
        if !env.is_object() && env.truthy() {
            return Err(no_attribute(env, "get"));
        }
        if let Some(derived) = env.get("derived").filter(|value| value.truthy()) {
            if !derived.is_object() {
                return Err(no_attribute(derived, "get"));
            }
            if let Some(total) = derived.get("mem_total_mib").filter(|value| value.truthy()) {
                let number = total.integer_text()?;
                let source = derived
                    .get("mem_total_source")
                    .filter(|value| value.truthy())
                    .map_or_else(|| "derived".into(), JsonRef::display);
                return Ok((
                    Some(number.parse().unwrap_or(0)),
                    format!("envelope:{source}"),
                ));
            }
        }
    }
    Ok((
        None,
        "unknown:/proc/meminfo 판독 실패 · envelope.derived 부재".into(),
    ))
}

#[derive(Default, Clone)]
struct RuleState {
    streak: i64,
    kills: Vec<(String, f64, f64)>,
    skip_rate: bool,
    trip_polls: i64,
    max_streak: i64,
}

impl RuleState {
    fn kill_count(&self) -> i64 {
        self.kills.len() as i64
    }

    fn to_json(&self, debounce: i64) -> OpenJson {
        let first_kill = self.kills.first().map_or_else(null, |(ts, mem, rate)| {
            OpenJson::object([
                ("ts", text(ts)),
                ("mem_avail_mib", OpenJson::float(*mem)),
                ("rate_mib_s", OpenJson::float(*rate)),
            ])
        });
        OpenJson::object([
            ("kills", int(self.kill_count())),
            ("first_kill", first_kill),
            ("trip_polls", int(self.trip_polls)),
            ("max_streak", int(self.max_streak)),
            ("debounce_polls", int(debounce)),
        ])
    }
}

struct Replay {
    rows: i64,
    max_rate: f64,
    min_mem: Option<f64>,
    max_rate_ceiling: Option<i64>,
    abs_band: OpenJson,
    runway: f64,
    arm_ceiling: Option<f64>,
    debounce: i64,
    eta_only: RuleState,
    dual: RuleState,
}

impl Replay {
    fn into_json(self, path: &str) -> OpenJson {
        OpenJson::object([
            ("path", text(path)),
            ("rows", int(self.rows)),
            ("max_rate_mib_s", OpenJson::float(self.max_rate)),
            ("min_mem_avail_mib", opt_f(self.min_mem)),
            ("max_rate_ceiling_mib_s", opt_int(self.max_rate_ceiling)),
            ("abs_band_mib", self.abs_band),
            ("runway_s", OpenJson::float(self.runway)),
            ("arm_ceiling_mib", opt_f(self.arm_ceiling)),
            ("eta_only", self.eta_only.to_json(self.debounce)),
            ("dual", self.dual.to_json(self.debounce)),
        ])
    }
}

/// Replay CSV samples against both rules. Returns None when unreadable.
fn replay_samples(
    path: &str,
    params: Option<&Params>,
    mem_total_mib: Option<i64>,
    arm_ceiling_mib: Option<i64>,
) -> Result<Option<Replay>, Raised> {
    let Some(lines) = read_csv_lines(path) else {
        return Ok(None);
    };
    let Some((header, lines)) = lines.split_first() else {
        return Ok(None);
    };
    let header: Vec<&str> = header.split(',').collect();
    let [Some(mem_column), Some(rate_column), ts_column] =
        ["mem_avail", "mem_rate", "ts"].map(|name| header.iter().rposition(|&key| key == name))
    else {
        return Ok(None);
    };
    let p = merged(params);
    let debounce = g(&p, "debounce_polls")
        .integer_text()?
        .parse::<i64>()
        .unwrap_or(i64::MAX);
    let ceil_arm = match arm_ceiling_mib.filter(|a| *a != 0) {
        Some(a) => a as f64,
        None => f64::INFINITY,
    };
    let rules = [None, mem_total_mib];
    let mut state = [RuleState::default(), RuleState::default()];
    let mut rows = 0i64;
    let mut max_rate = 0.0f64;
    let mut min_mem: Option<f64> = None;
    let hard = numeric_value(g(&p, "hard_floor_mib"))?;
    for line in lines {
        let parts: Vec<&str> = line.split(',').collect();
        if parts.len() < header.len() {
            continue;
        }
        let Ok(mem) = bb::parse_float(parts[mem_column]) else {
            continue;
        };
        let rate = bb::parse_float(parts[rate_column]).unwrap_or(0.0);
        rows += 1;
        if rate > max_rate {
            max_rate = rate;
        }
        min_mem = Some(match min_mem {
            None => mem,
            Some(m) => {
                if mem < m {
                    mem
                } else {
                    m
                }
            }
        });
        let ts = ts_column.map(|i| parts[i]).unwrap_or_default();
        for (st, mt) in state.iter_mut().zip(rules) {
            let r = if st.skip_rate { 0.0 } else { rate };
            st.skip_rate = false;
            let trip = if mem > hard && mem > ceil_arm {
                false
            } else {
                compute_eta(mem, Some(r), Some(&p), mt)?.trip
            };
            if trip {
                st.streak += 1;
                st.trip_polls += 1;
                st.max_streak = st.max_streak.max(st.streak);
                if st.streak >= debounce {
                    st.kills.push((ts.to_owned(), mem, rate));
                    st.streak = 0;
                    st.skip_rate = true;
                }
            } else {
                st.streak = 0;
            }
        }
    }
    let [eta_only, dual] = state;
    Ok(Some(Replay {
        rows,
        max_rate,
        min_mem,
        max_rate_ceiling: max_rate_mib_s(mem_total_mib, Some(&p))?,
        abs_band: band_or_null(&p),
        runway: runway_s(&p)?,
        arm_ceiling: (!(ceil_arm.is_infinite() && ceil_arm > 0.0)).then_some(ceil_arm),
        debounce,
        eta_only,
        dual,
    }))
}

/// `unknown_envelope_keys(envelope)`: eta_params keys outside DEFAULTS (silently dropped keys), sorted.
fn unknown_envelope_keys(envelope: JsonRef<'_>) -> Vec<String> {
    let Some(params) = envelope.get("eta_params") else {
        return vec![];
    };
    let mut keys: Vec<_> = params
        .fields()
        .into_iter()
        .map(|(key, _)| key.into_owned())
        .filter(|key| !is_default_key(key) && !ENVELOPE_META_KEYS.contains(&key.as_str()))
        .collect();
    keys.sort();
    keys
}

fn no_attribute(value: JsonRef<'_>, name: &str) -> Raised {
    Raised::new(
        "AttributeError",
        &format!("'{}' object has no attribute '{name}'", value.type_name()),
    )
}

fn pd(pairs: &[(&str, OpenJson)]) -> Params {
    Params(
        pairs
            .iter()
            .map(|(key, value)| ((*key).into(), value.clone()))
            .collect(),
    )
}

fn pf(value: f64) -> OpenJson {
    OpenJson::float(value)
}

/// The band the self-test runs with: the GB10 field-verified floor of the role-contract emitter (the single owner of that
/// value), i.e. what the GB10 main manifest records as `host_safety.mem_floor_mib`. A self-test input, not a default: the
/// engine itself has none (see [`ABS_BAND_KEY`]).
fn fixture_band() -> i64 {
    role_contract::host_safety_floor::derive(Some("unified"), Some("NVIDIA GB10"), None, None)
        .mem_floor_mib
        .and_then(|mib| i64::try_from(mib).ok())
        .expect("the GB10 field-verified row")
}
/// Self-test parameters: `pairs` plus the fixture band unless `pairs` sets one.
fn fx(pairs: &[(&str, OpenJson)]) -> Params {
    let mut p = pd(pairs);
    if p.get(ABS_BAND_KEY).is_none() {
        p.set(ABS_BAND_KEY, int(fixture_band()));
    }
    p
}
fn ce(mem: f64, rate: f64) -> Eta {
    compute_eta(mem, Some(rate), Some(&fx(&[])), None).expect("compute_eta")
}
fn cem(mem: f64, rate: f64, mt: i64) -> Eta {
    compute_eta(mem, Some(rate), Some(&fx(&[])), Some(mt)).expect("compute_eta")
}
fn vp(pairs: &[(&str, OpenJson)]) -> (bool, Vec<String>) {
    validate_params(&fx(pairs)).expect("validate_params")
}

fn self_test() -> i32 {
    let mut checks: Vec<(String, bool)> = vec![];
    let mut c = |n: &str, b: bool| checks.push((n.to_string(), b));

    let r = ce(50000.0, 0.0);
    c(
        "정지 -> ETA None·green·무트립",
        r.eta_zero_s.is_none() && r.band == "green" && !r.trip,
    );
    let th = trip_threshold_mib(Some(6241.07), None, None)
        .unwrap()
        .unwrap();
    c(
        "6.1GiB/s 트립 지점 ~49.9GiB(디바운스 포함)",
        (th - 49928.6).abs() < 1.0,
    );
    let p1 = pd(&[("debounce_polls", pf(1.0))]);
    let th1 = trip_threshold_mib(Some(6241.07), Some(&p1), None)
        .unwrap()
        .unwrap();
    c(
        "디바운스 1폴 -> 활주로 6s -> ~37.4GiB",
        (th1 - 37446.4).abs() < 1.0,
    );
    c("디바운스↑ -> 트립 지점↑(지연분 보상)", th > th1);
    let r = ce(10186.0, 44.0);
    c("44MiB/s·10.2GiB -> 무트립(오발 제거)", !r.trip);
    c(
        "같은 지점 eta_zero ~231s",
        (r.eta_zero_s.unwrap() - 10186.0 / 44.0).abs() < 0.01,
    );
    let slow = trip_threshold_mib(
        Some(1000.0),
        Some(&pd(&[("kill_latency_s", pf(4.0))])),
        None,
    )
    .unwrap()
    .unwrap();
    let fast = trip_threshold_mib(
        Some(1000.0),
        Some(&pd(&[("kill_latency_s", pf(10.0))])),
        None,
    )
    .unwrap()
    .unwrap();
    c("kill 지연↑ -> 트립 지점↑(보수)", fast > slow);
    let r = ce(5000.0, 2000.0);
    c("2GiB/s·5GiB -> TRIP", r.trip && r.band == "trip");
    c("500s -> amber", ce(100000.0, 200.0).band == "amber");
    c("196s -> red", ce(100000.0, 500.0).band == "red");
    c("2000s -> green", ce(100000.0, 50.0).band == "green");
    let (ok, _) = vp(&[("kill_latency_s", pf(4.0)), ("detect_margin_s", pf(2.0))]);
    c("정상 파라미터 통과", ok);
    let (ok2, errs2) = vp(&[("kill_latency_s", pf(10.0)), ("detect_margin_s", pf(0.5))]);
    c(
        "runway < floor 거부",
        !ok2 && errs2.iter().any(|e| e.contains("floor")),
    );
    let (ok3, _) = vp(&[
        ("kill_latency_s", pf(4.0)),
        ("detect_margin_s", pf(2.0)),
        ("agent_act_s", pf(3.0)),
    ]);
    c("에이전트 구간이 데몬 안쪽이면 거부", !ok3);
    let (ok4, _) = vp(&[("agent_act_s", pf(900.0)), ("agent_notify_s", pf(300.0))]);
    c("notify <= act 거부", !ok4);
    let (ok5, errs5) = vp(&[("debounce_polls", pf(0.0))]);
    c(
        "디바운스 0폴 거부",
        !ok5 && errs5.iter().any(|e| e.contains("debounce")),
    );
    let (ok6, errs6) = vp(&[("debounce_polls", pf(2.5))]);
    c(
        "디바운스 비정수 거부",
        !ok6 && errs6.iter().any(|e| e.contains("debounce")),
    );
    let r = ce(4000.0, 0.2);
    c(
        "느린 누수라도 바닥 밑이면 TRIP",
        r.trip && r.reason == "hard_floor",
    );
    let r = ce(6000.0, 0.2);
    c(
        "바닥 위 느린 하강은 무트립",
        !r.trip && r.reason == "rate_below_min",
    );
    c("7/22 오발 지점(10,186)은 바닥 밖", !ce(10186.0, 44.0).trip);
    let r = ce(5120.0, 0.0);
    c("바닥 경계값 포함", r.trip && r.reason == "hard_floor");

    let td = bb::TempDir::new();
    let p = bb::join(td.path(), "eta_params.env");
    let runway_ms = emit_shell_params(Some(&fx(&[])), &p, None, None, "fixture:self-test").unwrap();
    let txt = std::fs::read_to_string(&p).unwrap_or_default();
    let floor = 5120.0;
    let mut agree = true;
    let mut dis: Vec<String> = vec![];
    for (mem, rate) in [
        (5000.0, 2000.0),
        (10186.0, 44.0),
        (37000.0, 6241.07),
        (120000.0, 1.0),
        (4000.0, 0.2),
        (6000.0, 0.2),
        (5120.0, 0.0),
        (49000.0, 6241.07),
    ] {
        let pyv = ce(mem, rate).trip;
        let sh = (mem <= floor) || ((mem * 1000.0) <= (rate * runway_ms as f64));
        if pyv != sh {
            agree = false;
            dis.push(format!(
                "({}, {}, {}, {})",
                mem as i64,
                fr(rate),
                if pyv { "True" } else { "False" },
                if sh { "True" } else { "False" }
            ));
        }
    }
    c(
        &format!(
            "셸 등가식 == 파이썬 판정 (8 케이스){}",
            if agree {
                String::new()
            } else {
                format!(" 불일치=[{}]", dis.join(", "))
            }
        ),
        agree,
    );
    let mt = 124610i64;
    let emit2 = bb::join(td.path(), "eta_params_dual.env");
    let runway_ms2 = emit_shell_params(
        Some(&fx(&[])),
        &emit2,
        Some(mt),
        Some("explicit:self-test"),
        "fixture:self-test",
    )
    .unwrap();
    let txt2 = std::fs::read_to_string(&emit2).unwrap_or_default();
    let sh_max = max_rate_mib_s(Some(mt), None).unwrap().unwrap();
    let band = fixture_band() as f64;
    c(
        "emit 에 BB_MAX_RATE_MIB_S 파생값",
        txt2.contains(&format!("BB_MAX_RATE_MIB_S={sh_max}\n")),
    );
    c(
        "emit 에 BB_ABS_BAND_MIB=<주어진 밴드>(정수) + 출처",
        txt2.contains(&format!("BB_ABS_BAND_MIB={}\n", fixture_band()))
            && txt2.contains("# abs_band_mib 출처: fixture:self-test\n"),
    );
    c(
        "emit 에 BB_MEM_TOTAL_MIB 실값",
        txt2.contains(&format!("BB_MEM_TOTAL_MIB={mt}\n")),
    );
    let mut agree2 = true;
    let mut dis2: Vec<String> = vec![];
    let dual_cases: [(f64, f64); 15] = [
        (50772.0, 21943.0),
        (35158.0, 22799.0),
        (46641.0, 23313.5),
        (74181.0, 27893.0),
        (28686.0, 23162.0),
        (9000.0, 20000.0),
        (fixture_band() as f64, 20000.0),
        ((fixture_band() + 1) as f64, 20000.0),
        (60000.0, sh_max as f64),
        (60000.0, (sh_max - 1) as f64),
        (60000.0, (sh_max + 1) as f64),
        (5000.0, 30000.0),
        (37000.0, 6241.07),
        (120000.0, 1.0),
        (10186.0, 44.0),
    ];
    for (mem, rate) in dual_cases {
        let pyv = cem(mem, rate, mt).trip;
        let sh = (mem <= floor)
            || (rate >= 1.0
                && (if sh_max != 0 && rate >= sh_max as f64 {
                    mem <= band
                } else {
                    (mem * 1000.0) <= (rate * runway_ms2 as f64)
                }));
        if pyv != sh {
            agree2 = false;
            dis2.push(format!(
                "({}, {}, {}, {})",
                mem as i64,
                fr(rate),
                if pyv { "True" } else { "False" },
                if sh { "True" } else { "False" }
            ));
        }
    }
    c(
        &format!(
            "★ 이중규칙 셸 등가식 == 파이썬 ({} 케이스){}",
            dual_cases.len(),
            if agree2 {
                String::new()
            } else {
                format!(" 불일치=[{}]", dis2.join(", "))
            }
        ),
        agree2,
    );
    let emit3 = bb::join(td.path(), "eta_params_nomt.env");
    emit_shell_params(
        Some(&fx(&[])),
        &emit3,
        None,
        Some("unknown:self-test"),
        "fixture:self-test",
    )
    .unwrap();
    let txt3 = std::fs::read_to_string(&emit3).unwrap_or_default();
    c(
        "mem_total 미상 → BB_MAX_RATE_MIB_S=0(이중규칙 OFF)",
        txt3.contains("BB_MAX_RATE_MIB_S=0\n") && txt3.contains("이중규칙 OFF"),
    );
    c(
        "mem_total 미상 → 판정이 옛 규칙과 동일(더 죽이는 쪽)",
        compute_eta(50772.0, Some(21943.0), None, None)
            .unwrap()
            .trip,
    );
    c(
        "emit 파일에 RUNWAY_MS=8000",
        txt.contains("BB_RUNWAY_MS=8000"),
    );
    c("emit 파일에 DEBOUNCE_N=3", txt.contains("BB_DEBOUNCE_N=3"));
    let (dm, dc) = (
        default_int("decl_margin_mib"),
        default_int("decl_min_ceiling_mib"),
    );
    c(
        "emit 에 DECL_MARGIN_MIB=정본",
        txt.contains(&format!("BB_DECL_MARGIN_MIB={dm}\n")),
    );
    c(
        "emit 에 DECL_MIN_CEILING_MIB=정본",
        txt.contains(&format!("BB_DECL_MIN_CEILING_MIB={dc}\n")),
    );
    c(
        "선언 상수가 정수 표기",
        !txt.contains(&format!("BB_DECL_MARGIN_MIB={dm}.0"))
            && !txt.contains(&format!("BB_DECL_MIN_CEILING_MIB={dc}.0")),
    );
    let (bad, _) = vp(&[("decl_min_ceiling_mib", int(5120))]);
    c("최소상한 <= 절대바닥 거부", !bad);
    let (bad2, _) = vp(&[("decl_margin_mib", int(-1))]);
    c("음수 여유 거부", !bad2);
    drop(td);

    let seed_env = OpenJson::object([(
        "eta_params",
        OpenJson::object([
            ("agent_act_s", int(300)),
            ("agent_notify_s", int(900)),
            ("daemon_kill_s", int(6)),
            ("eta_floor_s", pf(6.0)),
            ("provenance", text("plan_26073109 §2.2 초기 임의값")),
        ]),
    )]);
    c(
        "★ seed envelope 미지 키 = daemon_kill_s·eta_floor_s 2건",
        unknown_envelope_keys(seed_env.as_ref()) == vec!["daemon_kill_s", "eta_floor_s"],
    );
    c(
        "eta_params.provenance 는 미지 키로 세지 않는다(메타)",
        !unknown_envelope_keys(seed_env.as_ref()).contains(&"provenance".to_string()),
    );
    c(
        "정본 키만 있으면 미지 키 0",
        unknown_envelope_keys(
            OpenJson::object([(
                "eta_params",
                OpenJson::object([("kill_latency_s", pf(6.0))]),
            )])
            .as_ref(),
        )
        .is_empty(),
    );
    c(
        "envelope 부재/빈 dict 도 안전",
        unknown_envelope_keys(JsonRef::Native(&json!({}))).is_empty()
            && unknown_envelope_keys(JsonRef::Native(&Value::Null)).is_empty(),
    );
    let seed_keys = [
        "agent_act_s",
        "agent_notify_s",
        "daemon_kill_s",
        "eta_floor_s",
    ];
    let mut inter: Vec<&str> = seed_keys
        .iter()
        .copied()
        .filter(|k| is_default_key(k))
        .collect();
    inter.sort();
    c(
        "seed 키의 정본 교집합은 알림 밴드 2종뿐",
        inter == vec!["agent_act_s", "agent_notify_s"],
    );
    let trip_keys = [
        "kill_latency_s",
        "detect_margin_s",
        "debounce_polls",
        "poll_interval_s",
        "min_rate_mib_s",
        "hard_floor_mib",
    ];
    c(
        "★ seed 키 중 트립 판정에 쓰이는 키는 0개",
        !seed_keys.iter().any(|k| trip_keys.contains(k)),
    );

    let mt = 124610i64;
    let ceil = max_rate_mib_s(Some(mt), None).unwrap();
    c(
        "상한이 mem_total/runway 에서 파생(15,576)",
        ceil == Some(15576),
    );
    c(
        "상한이 mem_total 변경을 따라간다(하드코딩 아님)",
        max_rate_mib_s(Some(mt / 2), None).unwrap() == Some(7788),
    );
    c(
        "kill 지연이 늘면 상한이 내려간다(runway 종속)",
        max_rate_mib_s(Some(mt), Some(&pd(&[("kill_latency_s", pf(6.0))]))).unwrap() == Some(12461),
    );
    c(
        "mem_total 미상 → 상한 None(이중규칙 OFF)",
        max_rate_mib_s(None, None).unwrap().is_none()
            && max_rate_mib_s(Some(0), None).unwrap().is_none(),
    );
    for (mem, rate, tag) in [
        (50772.0, 21943.0, "R0 시도①"),
        (35158.0, 22799.0, "R0 시도②"),
    ] {
        let r = cem(mem, rate, mt);
        c(
            &format!(
                "★ {tag} 사살점({}@{}) → 이중규칙 미발동",
                mem as i64, rate as i64
            ),
            !r.trip && r.rule == "abs_band",
        );
        c(
            "  같은 점이 옛 규칙에서는 발동했다(대조)",
            ce(mem, rate).trip,
        );
    }
    c(
        "★ R0 시도③ 반사실 지점(46,641@23,313) → 이중규칙 미발동",
        !cem(46641.0, 23313.5, mt).trip,
    );
    c(
        &format!("상한 위·밴드 경계값({}) 포함 → 발동", fixture_band()),
        cem(fixture_band() as f64, 20000.0, mt).trip,
    );
    c(
        "상한 위·밴드 위 1MiB → 미발동",
        !cem((fixture_band() + 1) as f64, 20000.0, mt).trip,
    );
    c(
        "상한 위·바닥 밑 → hard_floor 로 발동(밴드와 무관하게 항상 무장)",
        cem(5000.0, 30000.0, mt).rule == "hard_floor",
    );
    for (mem, rate) in [
        (37000.0, 6241.07),
        (10186.0, 44.0),
        (120000.0, 1.0),
        (5000.0, 2000.0),
    ] {
        c(
            &format!(
                "상한 아래 회귀({}@{}) — 옛 판정과 동일",
                mem as i64,
                bb::significant(rate)
            ),
            cem(mem, rate, mt).trip == ce(mem, rate).trip,
        );
    }
    let balloon = [(74181.0, 27893.0), (51848.0, 22333.0), (28686.0, 23162.0)];
    c(
        "⚠ 진성 KV벌룬은 이중규칙에서 **미발동**(설계상 포기 · 방어는 선언/earlyoom)",
        balloon.iter().all(|(m, r)| !cem(*m, *r, mt).trip),
    );
    c(
        "  같은 궤적이 옛 규칙에서는 전부 발동했다(무엇을 포기했는지 대조)",
        balloon.iter().all(|(m, r)| ce(*m, *r).trip),
    );
    c(
        "  벌룬이 밴드까지 내려오면 되찾는다(6,000@23,162 → 발동)",
        cem((fixture_band() - 144) as f64, 23162.0, mt).trip,
    );
    c(
        "상한 위 역산 = 절대 밴드",
        trip_threshold_mib(Some(20000.0), Some(&fx(&[])), Some(mt)).unwrap()
            == Some(fixture_band() as f64),
    );
    c(
        "상한 아래 역산 = rate x runway(기존)",
        trip_threshold_mib(Some(1000.0), None, Some(mt)).unwrap() == Some(8000.0),
    );
    let (bad_band, errs_b) = vp(&[("abs_band_mib", int(5120))]);
    c(
        "밴드 <= 절대바닥 거부(조용한 무장해제 방지)",
        !bad_band && errs_b.iter().any(|e| e.contains("abs_band_mib")),
    );
    c("정상 밴드 통과", vp(&[("abs_band_mib", int(fixture_band()))]).0);

    // The band has no default (plan_26120817 D12): it is the node's manifest host_safety.mem_floor_mib, which the
    // installer passes as `--set abs_band_mib=<floor>` (checks/host_safety_contract.rs pins that argv). Without it the
    // engine refuses instead of falling back to a number.
    let (no_band_ok, no_band_errs) = validate_params(&pd(&[])).expect("validate_params");
    c(
        "★ 밴드 미지정 → 하한 가드가 거부(기본값 없음)",
        !no_band_ok && no_band_errs.iter().any(|e| e.contains("abs_band_mib 미지정")),
    );
    let td_nb = bb::TempDir::new();
    let nb_path = bb::join(td_nb.path(), "eta_params_noband.env");
    c(
        "★ 밴드 미지정 → emit 거부 · 파일 미생성",
        emit_shell_params(Some(&pd(&[])), &nb_path, Some(mt), None, "-").is_err()
            && !bb::is_file(&nb_path),
    );
    c(
        "★ 밴드 미지정 → 상한 위 판정은 거부(상한 아래 ETA 판정은 밴드 불요)",
        compute_eta(60000.0, Some(20000.0), Some(&pd(&[])), Some(mt)).is_err()
            && compute_eta(37000.0, Some(6241.07), Some(&pd(&[])), Some(mt)).is_ok(),
    );
    let other = fixture_band() + 2048;
    c(
        "밴드가 호출자가 준 값을 따른다(하드코딩 아님)",
        compute_eta(
            (other - 1) as f64,
            Some(20000.0),
            Some(&pd(&[("abs_band_mib", int(other))])),
            Some(mt),
        )
        .map(|r| r.trip)
        .unwrap_or(false),
    );
    drop(td_nb);

    let td2 = bb::TempDir::new();
    let hdr = "ts,mem_avail,mem_rate,gpu_temp,gpu_pwr,gpu_sm,gpu_util,gpu_mem,load1,ctr_n\n";
    let write = |name: &str, rows: &[(f64, f64)]| -> String {
        let p = bb::join(td2.path(), name);
        let mut body = hdr.to_string();
        for (i, (m, r)) in rows.iter().enumerate() {
            body.push_str(&format!(
                "{},{},{},50,10,1,0,,0.5,1\n",
                1000 + i,
                bb::significant(*m),
                bb::significant(*r)
            ));
        }
        std::fs::write(&p, body).unwrap();
        p
    };
    let load = write(
        "load.csv",
        &[
            (112195.0, 0.0),
            (90000.0, 22195.0),
            (68000.0, 22000.0),
            (46000.0, 22000.0),
            (24000.0, 22000.0),
            (24100.0, -100.0),
            (24100.0, 0.0),
        ],
    );
    let r = replay_samples(&load, Some(&fx(&[])), Some(mt), None)
        .unwrap()
        .unwrap();
    c(
        "★ 재생: 대형 로드 — 옛 규칙 kill>=1 · 이중규칙 kill=0",
        r.eta_only.kill_count() >= 1 && r.dual.kill_count() == 0,
    );
    let r = r.into_json(&load);
    c(
        "  재생 요약이 상한·밴드를 함께 보고(출처 표시)",
        r.as_ref()
            .get("max_rate_ceiling_mib_s")
            .map(JsonRef::to_owned)
            == Some(opt_int(ceil))
            && r.as_ref().get("abs_band_mib").map(JsonRef::to_owned) == Some(int(fixture_band())),
    );
    let thru = write(
        "through.csv",
        &[
            (30000.0, 0.0),
            (20000.0, 20000.0),
            ((fixture_band() - 144) as f64, 20000.0),
            ((fixture_band() - 244) as f64, 20000.0),
            ((fixture_band() - 344) as f64, 20000.0),
        ],
    );
    let r2 = replay_samples(&thru, Some(&fx(&[])), Some(mt), None)
        .unwrap()
        .unwrap();
    c(
        "재생: 밴드 관통 → 이중규칙도 kill>=1",
        r2.dual.kill_count() >= 1,
    );
    let idle = write(
        "idle.csv",
        &[
            (100000.0, 0.0),
            (99990.0, 10.0),
            (99980.0, 10.0),
            (99970.0, 10.0),
        ],
    );
    let r3 = replay_samples(&idle, Some(&fx(&[])), Some(mt), None)
        .unwrap()
        .unwrap();
    c(
        "재생: 유휴 궤적 — 두 규칙 모두 kill=0",
        r3.eta_only.kill_count() == 0 && r3.dual.kill_count() == 0,
    );
    let two = write(
        "two.csv",
        &[
            (30000.0, 0.0),
            (18000.0, 12000.0),
            (30000.0, -12000.0),
            (30000.0, 0.0),
        ],
    );
    let r4 = replay_samples(&two, Some(&fx(&[])), Some(mt), None).unwrap().unwrap();
    c(
        "재생: 2폴만 지속 → 미발동(디바운스 보존)",
        r4.eta_only.kill_count() == 0 && r4.dual.kill_count() == 0,
    );
    let r5 = replay_samples(&load, Some(&fx(&[])), Some(mt), Some(32768))
        .unwrap()
        .unwrap();
    c(
        "재생: arm 상한 적용 시 옛 규칙도 kill=0(선언 효과 재현)",
        r5.eta_only.kill_count() == 0,
    );

    {
        use std::os::unix::fs::MetadataExt;
        let d = bb::TempDir::new();
        let target = format!("{}/proj/docs/logs/sub/samples", d.path());
        let made = bb::makedirs_as_ancestor_owner(&target).unwrap_or_default();
        c(
            "없는 체인을 전부 만든다",
            made.len() == 5 && bb::is_dir(&target),
        );
        let uid = |p: &str| std::fs::metadata(p).map(|m| m.uid()).unwrap_or(u32::MAX);
        c(
            "만든 경로가 조상 소유자를 물려받는다",
            uid(&format!("{}/proj", d.path())) == uid(d.path()),
        );
        c(
            "멱등 — 이미 있으면 신규 0건",
            bb::makedirs_as_ancestor_owner(&target)
                .map(|v| v.is_empty())
                .unwrap_or(false),
        );
        let pre = format!("{}/preexisting", d.path());
        let created_fixture = std::fs::create_dir_all(&pre);
        let before = uid(&pre);
        let child = format!("{pre}/child");
        let created_child = bb::makedirs_as_ancestor_owner(&child);
        c(
            "기존 경로의 소유권은 변경하지 않는다",
            created_fixture.is_ok()
                && created_child.is_ok()
                && before != u32::MAX
                && uid(&pre) == before,
        );
        c(
            "비-root 에서도 예외 없이 동작",
            created_child.is_ok() && bb::is_dir(&child),
        );
        let f = format!("{pre}/child/x.csv");
        let wrote_fixture = std::fs::write(&f, "");
        let rr = bb::inherit_dir_owner(&f, &bb::dirname(&f));
        c(
            "파일 소유 상속: 비-root 는 no-op(False) · 파일 보존",
            wrote_fixture.is_ok() && !rr && bb::is_file(&f),
        );
        c(
            "파일 소유 상속: 없는 파일도 예외 없이 False",
            !bb::inherit_dir_owner(&format!("{pre}/none.csv"), &pre),
        );
        c(
            "재생: 판독 불가 경로는 None(조용한 0 아님)",
            replay_samples(&bb::join(td2.path(), "없다.csv"), None, None, None)
                .map(|r| r.is_none())
                .unwrap_or(false),
        );
    }
    drop(td2);

    let ok_all = bb::print_checks(&checks);
    println!(
        "self-test: {} ({} 케이스)",
        if ok_all { "PASS" } else { "FAIL" },
        checks.len()
    );
    if ok_all {
        0
    } else {
        1
    }
}

const A_NODE: usize = 1;
const A_EMIT: usize = 2;
const A_SET: usize = 3;
const A_ALLOW: usize = 4;
const A_EXPLAIN: usize = 5;
const A_MT: usize = 6;
const A_REPLAY: usize = 7;
const A_ARM: usize = 8;
const A_SELF: usize = 9;
const A_BAND_SRC: usize = 10;

static ARGS: [Arg; 11] = [
    HELP,
    store(&["--node-dir"]),
    store(&["--emit-params"]),
    store(&["--set"]).append(),
    flag(&["--allow-unknown-envelope-keys"]),
    store(&["--explain"]).float().nargs(2),
    store(&["--mem-total-mib"]).int(),
    store(&["--replay"]).nargs_plus(),
    store(&["--replay-arm-ceiling"]).int(),
    flag(&["--self-test"]),
    store(&["--abs-band-source"]),
];

pub static SPEC: Spec = Spec {
    prog: "blackbox_eta.sh",
    usage: include_str!("../help/blackbox_eta.usage"),
    help: include_str!("../help/blackbox_eta.help"),
    args: &ARGS,
    subs: None,
};

fn run(a: &argp::Parsed) -> R<i32> {
    if a.flag(A_SELF) {
        return Ok(self_test());
    }
    let mut params = Params::default();
    let mut band_source: Option<String> = None;
    let node_dir = a.text(A_NODE).filter(|s| !s.is_empty());
    if let Some(nd) = node_dir {
        let env = load_envelope(nd)?;
        let unknown = unknown_envelope_keys(env.as_ref());
        if !unknown.is_empty() && !a.flag(A_ALLOW) {
            let mut e = std::io::stderr().lock();
            let all: Vec<&str> = {
                let mut v: Vec<&str> = DEFAULTS.iter().map(|x| x.0).collect();
                v.sort();
                v
            };
            let _ = writeln!(
                e,
                "[eta] envelope.eta_params 에 정본에 없는 키가 있다 — 거부(조용히 버리지 않는다):"
            );
            for k in &unknown {
                let _ = writeln!(e, "  - {} (가능: {})", k, all.join(", "));
            }
            let _ = writeln!(e, "  해소: regen_envelope.sh regen 으로 재생성하거나, 정본 키로 이관하라. (임시 통과는 --allow-unknown-envelope-keys)");
            return Ok(1);
        }
        if !unknown.is_empty() {
            eprintln!(
                "[eta] ⚠ 미지 키 {} 를 무시하고 진행(--allow-unknown-envelope-keys)",
                unknown.join(", ")
            );
        }
        let env = env.as_ref();
        if !env.is_object() {
            return Err(no_attribute(env, "get").into());
        }
        if let Some(fields) = env.get("eta_params").filter(|value| value.truthy()) {
            if !fields.is_object() {
                return Err(no_attribute(fields, "items").into());
            }
            for (key, value) in fields.fields() {
                if is_default_key(&key) {
                    params.set(&key, value.to_owned());
                }
            }
        }
    }
    for kv in a.many(A_SET) {
        let Some((k, v)) = kv.split_once('=') else {
            return Err(bb::ap_error(
                &SPEC,
                &format!("--set 는 K=V 형식: {}", repr(kv)),
            ));
        };
        if !is_param_key(k) {
            return Err(bb::ap_error(
                &SPEC,
                &format!(
                    "알 수 없는 파라미터 {} (가능: {})",
                    repr(k),
                    param_names().join(", ")
                ),
            ));
        }
        if k == ABS_BAND_KEY {
            // An amount of MiB the hot loop compares as an integer; anything else is refused, not rounded.
            let Some(n) = v.trim().parse::<i64>().ok() else {
                return Err(bb::ap_error(
                    &SPEC,
                    &format!("--set abs_band_mib 는 정수 MiB: {}", repr(v)),
                ));
            };
            params.set(k, int(n));
            band_source = Some("argv:--set abs_band_mib".to_owned());
            continue;
        }
        let x = bb::parse_float(v)?;
        params.set(k, OpenJson::float(x));
    }
    if let Some(src) = a.text(A_BAND_SRC).filter(|s| !s.is_empty()) {
        band_source = Some(src.to_owned());
    }
    let (ok, errs) = validate_params(&params)?;
    if !ok {
        let mut e = std::io::stderr().lock();
        let _ = writeln!(e, "[eta] 하한 가드 위반 — 거부:");
        for x in errs {
            let _ = writeln!(e, "  - {x}");
        }
        return Ok(1);
    }
    let (mem_total, mt_src) = resolve_mem_total(node_dir, a.int(A_MT))?;

    if let Some(ex) = a.floats(A_EXPLAIN) {
        let (mem, rate) = (ex[0], ex[1]);
        let r = compute_eta(mem, Some(rate), Some(&params), mem_total)?;
        let eff = merged(Some(&params));
        let display_params = OpenJson::object(
            DEFAULTS
                .into_iter()
                .map(|(key, _)| (key, g(&eff, key).to_owned()))
                .chain([(ABS_BAND_KEY, band_or_null(&eff))]),
        );
        let doc = OpenJson::object([
            (
                "input",
                OpenJson::object([("mem_avail_mib", pf(mem)), ("rate_mib_s", pf(rate))]),
            ),
            ("params", display_params),
            ("result", r.to_json()),
            ("mem_total_mib", opt_int(mem_total)),
            ("mem_total_source", text(&mt_src)),
            (
                "max_rate_mib_s",
                opt_int(max_rate_mib_s(mem_total, Some(&params))?),
            ),
            (
                "trip_threshold_mib_at_this_rate",
                opt_f(trip_threshold_mib(Some(rate), Some(&params), mem_total)?),
            ),
        ]);
        println!("{}", doc.pretty());
        return Ok(0);
    }

    let replay = a.many(A_REPLAY);
    if !replay.is_empty() {
        let mut out: Vec<OpenJson> = vec![];
        let (mut tot_e, mut tot_d) = (0, 0);
        for path in replay {
            let r = replay_samples(path, Some(&params), mem_total, a.int(A_ARM))?;
            let Some(r) = r else {
                eprintln!("[eta] ⚠ 재생 불가(판독 실패 또는 컬럼 부재): {path}");
                out.push(OpenJson::object([
                    ("path", text(path)),
                    ("error", text("unreadable")),
                ]));
                continue;
            };
            let (eta_kills, dual_kills) = (r.eta_only.kill_count(), r.dual.kill_count());
            let minm = r.min_mem.filter(|&mem| mem != 0.0).unwrap_or(0.0);
            let tail = r
                .dual
                .kills
                .first()
                .map_or_else(String::new, |(ts, mem, rate)| {
                    format!("  ← 최초 {ts} mem={} rate={}", fr(*mem), fr(*rate))
                });
            println!(
                "[eta] {} rows={} maxrate={} minmem={} | ETA전용 kill={} · 이중규칙 kill={}{}",
                bb::basename(path),
                r.rows,
                bb::fixed(r.max_rate, 0),
                bb::fixed(minm, 0),
                eta_kills,
                dual_kills,
                tail
            );
            tot_e += eta_kills;
            tot_d += dual_kills;
            out.push(r.into_json(path));
        }
        let mr = max_rate_mib_s(mem_total, Some(&params))?;
        println!(
            "[eta] 합계: ETA전용 kill={} · 이중규칙 kill={} (mem_total={} · 상한={} MiB/s · {})",
            tot_e,
            tot_d,
            mem_total.map_or("None".into(), |m| m.to_string()),
            mr.map_or("None".into(), |m| m.to_string()),
            mt_src
        );
        let doc = OpenJson::object([
            ("files", OpenJson::array(out)),
            ("total_eta_only_kills", int(tot_e)),
            ("total_dual_kills", int(tot_d)),
            ("mem_total_mib", opt_int(mem_total)),
            ("mem_total_source", text(&mt_src)),
            ("max_rate_mib_s", opt_int(mr)),
        ]);
        println!("{}", doc.pretty());
        return Ok(0);
    }

    if let Some(path) = a.text(A_EMIT).filter(|s| !s.is_empty()) {
        let runway_ms = emit_shell_params(
            Some(&params),
            path,
            mem_total,
            Some(&mt_src),
            band_source
                .as_deref()
                .expect("validate_params refuses parameters without the band"),
        )?;
        let mr = max_rate_mib_s(mem_total, Some(&params))?;
        println!(
            "[eta] emit {} (runway={}ms · mem_total={}[{}] · 이중규칙 상한={})",
            path,
            runway_ms,
            mem_total.map_or("None".into(), |m| m.to_string()),
            mt_src,
            match mr {
                Some(m) if m != 0 => format!("{m} MiB/s"),
                _ => "OFF(미상)".into(),
            }
        );
        if mr.is_none() {
            eprintln!(
                "[eta] ⚠ mem_total 미상 → 이중규칙 OFF. 상한 위 구간은 옛 규칙(무조건 트립)이다."
            );
        }
        return Ok(0);
    }
    Err(bb::ap_error(
        &SPEC,
        "--explain / --emit-params / --replay / --self-test 중 하나가 필요합니다",
    ))
}

pub fn main(argv: &[String]) -> i32 {
    match argp::parse(&SPEC, argv) {
        Outcome::Exit(c) => c,
        Outcome::Ok(a) => bb::finish(run(&a)),
    }
}
