//! `regen_envelope.py` — regenerate `envelope.json` from rollups + 1 Hz samples and enforce key consistency with
//! `blackbox_eta::DEFAULTS` (plan_26081415 §3 C2). Same sub-commands (`regen`, `check-keys`, `staleness`), flags, exit
//! codes, texts and files as the original. The key list, `runway_s`, `max_rate_mib_s`, `read_csv_lines` and the
//! /proc/meminfo reader are `blackbox_eta`'s (derived, never copied). Times are `--now` only; raw samples are read only.
//!
//! Exit codes: 0 = success · 1 = argument/input refused · 2 = self-test failed · 3 = key consistency violated.

use crate::pyhelp::dumps_sorted_unicode;
use crate::argp::{self, flag, store, Arg, Outcome, Parsed, Spec, HELP};
use crate::bb::{self, repr, Fail, JsonRef, OpenJson, R};
use crate::blackbox_eta::{self as eta};
use crate::py;
use crate::pyre::Regex;
use crate::raise::Raised;
use agent_runtime_support::serde_json::{json, Value};
use std::io::Write;

pub const SCHEMA_VERSION: i64 = 2;
const PASSTHROUGH_DEFAULT_KEYS: [&str; 2] = ["agent_act_s", "agent_notify_s"];
const NODE_ID_PATTERN: &str = r"^[a-z][a-z0-9-]{0,31}$";

fn iso_ok(s: &str) -> bool {
    Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")
        .match_(s)
        .is_some()
}

fn parse_now(value: Option<&str>) -> R<String> {
    match value {
        Some(v) if iso_ok(v) => Ok(v.to_string()),
        Some(v) => Err(Fail::Exit(format!(
            "--now 는 YYYY-MM-DDTHH:MM:SSZ 형식이어야 한다: {}",
            repr(v)
        ))),
        None => Err(Fail::Exit(
            "--now 는 YYYY-MM-DDTHH:MM:SSZ 형식이어야 한다: None".into(),
        )),
    }
}

fn epoch(iso: &str) -> Result<i64, Raised> {
    crate::pytime::strptime_checked(iso, "%Y-%m-%dT%H:%M:%SZ")
        .map(|d| d.epoch())
        .map_err(|m| Raised::new("ValueError", &m))
}

fn num_opt(s: &str) -> Option<f64> {
    bb::parse_float(s).ok()
}

/// `_pct(sorted_vals, q)`.
fn pct(sorted_vals: &[f64], q: f64) -> OpenJson {
    if sorted_vals.is_empty() {
        return OpenJson::Native(Value::Null);
    }
    let n = sorted_vals.len();
    let r = (q * (n - 1) as f64).round_ties_even() as i64;
    let i = (n as i64 - 1).min(r.max(0)) as usize;
    OpenJson::float(bb::round_decimal(sorted_vals[i], 3))
}

fn sample_path(node_dir: &str, day: &str) -> Option<String> {
    for ext in [".csv", ".csv.zst", ".csv.gz"] {
        let p = bb::join(&bb::join(node_dir, "samples"), &format!("{day}{ext}"));
        if bb::is_file(&p) {
            return Some(p);
        }
    }
    None
}

struct Day {
    mem: Vec<f64>,
    falling: Vec<f64>,
    n: i64,
    absent: Vec<String>,
}

fn scan_samples_day(path: &str) -> Option<Day> {
    let lines = eta::read_csv_lines(path)?;
    if lines.is_empty() {
        return None;
    }
    let header: Vec<&str> = lines[0].split(',').collect();
    // `{k: i for i, k in enumerate(header)}`: insertion order of first appearance, last index wins
    let mut idx: Vec<(String, usize)> = vec![];
    for (i, k) in header.iter().enumerate() {
        match idx.iter_mut().find(|x| x.0 == *k) {
            Some(x) => x.1 = i,
            None => idx.push((k.to_string(), i)),
        }
    }
    let get = |k: &str| idx.iter().find(|x| x.0 == k).map(|x| x.1);
    let (Some(im), Some(ir)) = (get("mem_avail"), get("mem_rate")) else {
        return None;
    };
    let (mut mem, mut falling, mut n) = (vec![], vec![], 0i64);
    let mut present: Vec<&str> = vec![];
    for line in &lines[1..] {
        let parts: Vec<&str> = line.split(',').collect();
        if parts.len() < header.len() {
            continue;
        }
        n += 1;
        if let Some(v) = num_opt(parts[im]) {
            mem.push(v);
        }
        if let Some(r) = num_opt(parts[ir]) {
            if r > 0.0 {
                falling.push(r);
            }
        }
        for (k, i) in &idx {
            if *i < parts.len() && !parts[*i].is_empty() && !present.contains(&k.as_str()) {
                present.push(k);
            }
        }
    }
    let mut absent: Vec<String> = idx
        .iter()
        .map(|x| x.0.clone())
        .filter(|k| !present.contains(&k.as_str()))
        .collect();
    absent.sort();
    Some(Day {
        mem,
        falling,
        n,
        absent,
    })
}

fn attr(v: JsonRef<'_>) -> Raised {
    Raised::new(
        "AttributeError",
        &format!("'{}' object has no attribute 'get'", v.type_name()),
    )
}

fn rget<'a>(record: JsonRef<'a>, key: &str) -> Result<Option<JsonRef<'a>>, Raised> {
    if record.is_object() {
        Ok(record.get(key))
    } else {
        Err(attr(record))
    }
}

fn str_of(value: Option<JsonRef<'_>>) -> Option<std::borrow::Cow<'_, str>> {
    value.and_then(JsonRef::text)
}

/// `load_events(node_dir)`: every `events/*.jsonl`, de-duplicated on (ts, kind, targets|target), sorted by ts.
fn load_events(node_dir: &str) -> Result<Vec<OpenJson>, Raised> {
    let d = bb::join(node_dir, "events");
    let mut paths: Vec<String> = match std::fs::read_dir(&d) {
        Ok(rd) => rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.') && n.ends_with(".jsonl"))
            .map(|n| bb::join(&d, &n))
            .collect(),
        Err(_) => vec![],
    };
    paths.sort();
    let mut seen: Vec<String> = vec![];
    let mut rows: Vec<OpenJson> = vec![];
    for p in paths {
        let Ok(bytes) = std::fs::read(&p) else {
            continue;
        };
        let text = std::str::from_utf8(&bytes)
            .map_err(|e| Raised::new("UnicodeDecodeError", &e.to_string()))?;
        let text = bb::universal_newlines(text);
        for ln in bb::text_lines(&text) {
            let ln = py::strip(ln);
            if ln.is_empty() {
                continue;
            }
            let Ok(r) = OpenJson::parse(ln) else {
                continue;
            };
            let tgt = match rget(r.as_ref(), "targets")?.filter(|v| v.truthy()) {
                Some(v) => v.display(),
                None => match rget(r.as_ref(), "target")?.filter(|v| v.truthy()) {
                    Some(v) => v.display(),
                    None => String::new(),
                },
            };
            let key = format!(
                "{}\u{0}{}\u{0}{}",
                rget(r.as_ref(), "ts")?.map_or("None".into(), |v| v.repr()),
                rget(r.as_ref(), "kind")?.map_or("None".into(), |v| v.repr()),
                tgt
            );
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            rows.push(r);
        }
    }
    rows.sort_by(|a, b| {
        let ka = str_of(a.as_ref().get("ts")).unwrap_or_default();
        let kb = str_of(b.as_ref().get("ts")).unwrap_or_default();
        ka.cmp(&kb)
    });
    Ok(rows)
}

/// `measure_kill_latency(events, since_utc)`: seconds from `watchdog_trip` to the next `watchdog_kill_ack`.
fn measure_kill_latency(events: &[OpenJson], since: Option<&str>) -> Result<Vec<f64>, Raised> {
    let mut obs = vec![];
    let mut pending: Option<std::borrow::Cow<'_, str>> = None;
    for r in events {
        let Some(ts) = str_of(r.as_ref().get("ts")).filter(|t| !t.is_empty()) else {
            continue;
        };
        if !iso_ok(&ts) {
            continue;
        }
        if let Some(s) = since.filter(|s| !s.is_empty()) {
            if ts.as_ref() < s {
                continue;
            }
        }
        let kind = str_of(r.as_ref().get("kind")).unwrap_or_default();
        if kind == "watchdog_trip" {
            pending = Some(ts);
        } else if kind == "watchdog_kill_ack" {
            if let Some(p) = pending.take() {
                let d = epoch(&ts)? - epoch(&p)?;
                if (0..=120).contains(&d) {
                    obs.push(d as f64);
                }
            }
        }
    }
    Ok(obs)
}

/// Select the first rollup extreme before comparing it with the raw sample.
/// This preserves the order of comparisons with NaN and the winner's number type.
fn merge_extreme<'a>(
    sample: Option<f64>,
    rollups: impl IntoIterator<Item = JsonRef<'a>>,
    want_max: bool,
) -> Result<Option<OpenJson>, Raised> {
    let better = |number: f64, old: f64| if want_max { number > old } else { number < old };
    let mut best: Option<(f64, JsonRef<'_>)> = None;
    for value in rollups {
        let number = eta::numeric_value(value)?;
        if best.is_none_or(|(old, _)| better(number, old)) {
            best = Some((number, value));
        }
    }
    let rollup = best.map(|(_, value)| value.to_owned());
    match (sample, rollup) {
        (None, rollup) => Ok(rollup),
        (Some(sample), Some(rollup)) if better(eta::numeric_value(rollup.as_ref())?, sample) => {
            Ok(Some(rollup))
        }
        (Some(sample), _) => Ok(Some(OpenJson::float(sample))),
    }
}

fn sub_get<'a>(
    record: JsonRef<'a>,
    outer: &str,
    inner: &str,
) -> Result<Option<JsonRef<'a>>, Raised> {
    match rget(record, outer)? {
        Some(value) => Ok(rget(value, inner)?.filter(|field| !field.is_null())),
        None => Ok(None),
    }
}

fn d(pairs: Vec<(&str, OpenJson)>) -> OpenJson {
    OpenJson::object(pairs)
}

fn strs(values: &[String]) -> OpenJson {
    OpenJson::Native(json!(values))
}

fn floats(values: &[f64]) -> OpenJson {
    OpenJson::array(values.iter().copied().map(OpenJson::float))
}

fn opt(value: Option<OpenJson>) -> OpenJson {
    value.unwrap_or(OpenJson::Native(Value::Null))
}

fn text(value: &str) -> OpenJson {
    OpenJson::Native(json!(value))
}

fn int(value: i64) -> OpenJson {
    OpenJson::Native(json!(value))
}

fn flag_value(value: bool) -> OpenJson {
    OpenJson::Native(json!(value))
}

/// `build_envelope(node_id, node_dir, now_utc, window_days, mem_total_mib, mem_total_source, abs_band)`. `abs_band` is the
/// node floor and its source from the manifest (`blackbox_eta::manifest_band`, plan_26120817 D12 — no default).
fn build_envelope(
    node_id: &str,
    node_dir: &str,
    now_utc: &str,
    window_days: i64,
    mem_total_mib: Option<i64>,
    mem_total_source: &str,
    abs_band: (i64, &str),
    kill_latency_floor: Option<(f64, &str)>,
) -> Result<OpenJson, Raised> {
    let day0 = epoch(now_utc)?;
    let mut days: Vec<String> = (0..window_days.max(0))
        .map(|i| crate::pytime::DateTime::from_epoch(day0 - i * 86400).date_iso())
        .collect();
    days.reverse();
    let (mut mem_all, mut falling_all) = (vec![], vec![]);
    let (mut from_samples, mut from_rollup, mut missing) = (vec![], vec![], vec![]);
    let mut rollup_only: Vec<OpenJson> = vec![];
    let mut absent_union: Vec<String> = vec![];
    let mut n_samples: i64 = 0;
    let (mut first_day, mut last_day): (Option<String>, Option<String>) = (None, None);
    for day in &days {
        if let Some(sp) = sample_path(node_dir, day) {
            if let Some(dd) = scan_samples_day(&sp).filter(|x| x.n != 0) {
                mem_all.extend(dd.mem);
                falling_all.extend(dd.falling);
                n_samples += dd.n;
                for a in dd.absent {
                    if !absent_union.contains(&a) {
                        absent_union.push(a);
                    }
                }
                from_samples.push(day.clone());
                if first_day.is_none() {
                    first_day = Some(day.clone());
                }
                last_day = Some(day.clone());
                continue;
            }
        }
        let rp = bb::join(&bb::join(node_dir, "rollup"), &format!("{day}.json"));
        if bb::is_file(&rp) {
            if let Ok(v) = OpenJson::read(&rp) {
                rollup_only.push(v);
                from_rollup.push(day.clone());
                if first_day.is_none() {
                    first_day = Some(day.clone());
                }
                last_day = Some(day.clone());
                continue;
            }
        }
        missing.push(day.clone());
    }
    let fsort =
        |v: &mut Vec<f64>| v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    fsort(&mut mem_all);
    fsort(&mut falling_all);

    let mut r_desc_max = vec![];
    let mut r_mem_min = vec![];
    let mut r_mem_max = vec![];
    for s in &rollup_only {
        if let Some(v) = sub_get(s.as_ref(), "descent_rate_mib_s", "max")? {
            r_desc_max.push(v);
        }
    }
    for s in &rollup_only {
        if let Some(v) = sub_get(s.as_ref(), "mem_avail_mib", "min")? {
            r_mem_min.push(v);
        }
    }
    for s in &rollup_only {
        if let Some(v) = sub_get(s.as_ref(), "mem_avail_mib", "max")? {
            r_mem_max.push(v);
        }
    }
    for s in &rollup_only {
        let v = rget(s.as_ref(), "samples")?.filter(|v| v.truthy());
        if let Some(v) = v {
            n_samples += match v {
                JsonRef::Native(Value::Number(n)) if !n.is_f64() => n.as_i64().unwrap_or(0),
                _ => v.integer_text()?.parse::<i64>().unwrap_or(0),
            };
        }
    }
    let desc_max = merge_extreme(falling_all.last().copied(), r_desc_max, true)?;
    let mem_min = merge_extreme(mem_all.first().copied(), r_mem_min, false)?;
    let mem_max = merge_extreme(mem_all.last().copied(), r_mem_max, true)?;
    let percentiles_exact = from_rollup.is_empty();

    let events = load_events(node_dir)?;
    let Some(d0) = days.first() else {
        return Err(Raised::new("IndexError", "list index out of range"));
    };
    let since = format!("{d0}T00:00:00Z");
    let lat = measure_kill_latency(&events, Some(&since))?;
    let lat_all = measure_kill_latency(&events, None)?;
    let (lat_used, lat_window) = if lat.is_empty() {
        (lat_all, "all-time")
    } else {
        (lat, "window")
    };
    let mut trips: Vec<JsonRef<'_>> = vec![];
    for r in &events {
        if str_of(r.as_ref().get("kind")).as_deref() == Some("watchdog_trip") {
            let ts = match r.as_ref().get("ts") {
                None => std::borrow::Cow::Borrowed(""),
                Some(v) => str_of(Some(v)).ok_or_else(|| {
                    Raised::new(
                        "TypeError",
                        &format!(
                            "'>=' not supported between instances of '{}' and 'str'",
                            v.type_name()
                        ),
                    )
                })?,
            };
            if ts.as_ref() >= since.as_str() {
                trips.push(r.as_ref());
            }
        }
    }
    let lat_max = lat_used.iter().cloned().fold(None, |m: Option<f64>, x| {
        Some(m.map_or(x, |m| if x > m { x } else { m }))
    });

    let mut eta_params = OpenJson::Native(json!({}));
    let mut eta_src = agent_runtime_support::serde_json::Map::new();
    match (lat_max, kill_latency_floor) {
        (Some(m), floor) if floor.is_none_or(|(f, _)| m >= f) => {
            eta_params.set("kill_latency_s", OpenJson::float(m));
            eta_src.insert(
                "kill_latency_s".into(),
                json!(format!(
                    "measured:events watchdog_trip→watchdog_kill_ack max (n={} · 1s 해상도 · {})",
                    lat_used.len(),
                    lat_window
                )),
            );
        }
        (measured, Some((f, src))) => {
            eta_params.set("kill_latency_s", OpenJson::float(f));
            let seen = match measured {
                Some(m) => format!("measured_max={m} n={} {}", lat_used.len(), lat_window),
                None => "실측 표본 0".to_string(),
            };
            eta_src.insert(
                "kill_latency_s".into(),
                json!(format!(
                    "declared:manifest:host_safety.kill_latency_floor_s({src}) · {seen}"
                )),
            );
        }
        (None, None) | (Some(_), None) => {
            eta_params.set(
                "kill_latency_s",
                OpenJson::float(eta::default_float("kill_latency_s")),
            );
            eta_src.insert(
                "kill_latency_s".into(),
                json!("default:blackbox_eta.DEFAULTS (실측 표본 0)"),
            );
        }
    }
    for k in PASSTHROUGH_DEFAULT_KEYS {
        eta_params.set(k, OpenJson::float(eta::default_float(k)));
        eta_src.insert(k.into(), json!("default:blackbox_eta.DEFAULTS"));
    }

    let derived = match mem_total_mib.filter(|m| *m != 0) {
        None => d(vec![]),
        Some(mt) => {
            let mut p = eta::defaults();
            for (key, value) in eta_params.as_ref().fields() {
                p.set(&key, value.to_owned());
            }
            let runway = eta::runway_s(&p)?;
            let utr = mt as f64 / runway;
            let exceeds = match &desc_max {
                Some(v) => eta::numeric_value(v.as_ref())? >= utr,
                None => false,
            };
            d(vec![
                ("mem_total_mib", int(mt)),
                ("mem_total_source", text(mem_total_source)),
                ("runway_s", OpenJson::float(eta::round3(runway))),
                (
                    "runway_source",
                    text("derived:blackbox_eta.runway_s(envelope.eta_params + DEFAULTS)"),
                ),
                (
                    "unconditional_trip_rate_mib_s",
                    OpenJson::float(bb::round_decimal(utr, 1)),
                ),
                (
                    "unconditional_trip_rate_source",
                    text("derived:mem_total/runway — 이 하강률 이상에서 ETA 는 잔량과 무관하게 항상 TRIP"),
                ),
                ("observed_max_rate_exceeds_unconditional", flag_value(exceeds)),
                (
                    "max_rate_mib_s",
                    eta::max_rate_mib_s(Some(mt), Some(&p))?.map_or(OpenJson::Native(Value::Null), int),
                ),
                (
                    "max_rate_source",
                    text("derived:int(mem_total // runway) — 셸 정수 산술과 동일 경계"),
                ),
                ("abs_band_mib", int(abs_band.0)),
                ("abs_band_source", text(abs_band.1)),
            ])
        }
    };
    absent_union.sort();
    let mut lat_sorted = lat_used.clone();
    fsort(&mut lat_sorted);
    Ok(d(vec![
        ("schema_version", int(SCHEMA_VERSION)),
        ("node_id", text(node_id)),
        ("generated_utc", text(now_utc)),
        (
            "state",
            text(if !from_samples.is_empty() || !from_rollup.is_empty() {
                "measured"
            } else {
                "empty"
            }),
        ),
        (
            "provenance",
            d(vec![
                ("source", text("rollup+1Hz samples")),
                ("resolution_s", int(1)),
                ("window_days", int(window_days)),
                ("days_from_samples", strs(&from_samples)),
                ("days_from_rollup", strs(&from_rollup)),
                ("days_missing", strs(&missing)),
                ("percentiles_exact", flag_value(percentiles_exact)),
                ("absent_fields", strs(&absent_union)),
                ("generator", text("regen_envelope.sh")),
                (
                    "caveat",
                    text("백분위수는 원시 samples 가 남은 날에서만 정확하다. rollup 대체분이 있으면 `percentiles_exact=false` 이며 max/min 만 정확하다(최대의 최대·최소의 최소). kill 지연은 events 평면 1초 해상도 실측이라 seed 의 15초 재구성값을 대체한다."),
                ),
            ]),
        ),
        (
            "samples",
            d(vec![
                ("count", int(n_samples)),
                ("first_day", OpenJson::Native(json!(first_day))),
                ("last_day", OpenJson::Native(json!(last_day))),
                (
                    "source",
                    text("measured:samples/*.csv[.zst|.gz] + rollup/*.json"),
                ),
            ]),
        ),
        (
            "descent_rate_mib_s",
            d(vec![
                ("falling_samples", int(falling_all.len() as i64)),
                ("p50", pct(&falling_all, 0.50)),
                ("p90", pct(&falling_all, 0.90)),
                ("p99", pct(&falling_all, 0.99)),
                ("max", opt(desc_max)),
                ("max_source", text("measured:max-of-daily-max (정확)")),
                (
                    "percentile_source",
                    text(if percentiles_exact {
                        "measured:1Hz 원시 전수"
                    } else {
                        "partial:원시 결손일은 백분위수 미반영"
                    }),
                ),
            ]),
        ),
        (
            "mem_avail_mib",
            d(vec![
                ("min", opt(mem_min)),
                ("p01", pct(&mem_all, 0.01)),
                ("p50", pct(&mem_all, 0.50)),
                ("max", opt(mem_max)),
                ("min_source", text("measured:min-of-daily-min (정확)")),
            ]),
        ),
        (
            "kill",
            d(vec![
                ("trips", int(trips.len() as i64)),
                (
                    "trip_mem_mib",
                    OpenJson::array(trips.iter().map(|r| opt(r.get("mem_avail_mib").map(JsonRef::to_owned)))),
                ),
                (
                    "latency_s",
                    d(vec![
                        ("observed", floats(&lat_used)),
                        ("max", lat_max.map_or(OpenJson::Native(Value::Null), OpenJson::float)),
                        (
                            "p50",
                            if lat_used.is_empty() {
                                OpenJson::Native(Value::Null)
                            } else {
                                pct(&lat_sorted, 0.50)
                            },
                        ),
                        ("n", int(lat_used.len() as i64)),
                        ("scope", text(lat_window)),
                        (
                            "source",
                            text("measured:events watchdog_trip→watchdog_kill_ack (1s 해상도)"),
                        ),
                    ]),
                ),
            ]),
        ),
        ("eta_params", eta_params),
        ("eta_params_source", OpenJson::Native(Value::Object(eta_src))),
        ("derived", derived),
    ]))
}

fn sorted_names() -> String {
    let mut v: Vec<&str> = eta::DEFAULTS.iter().map(|x| x.0).collect();
    v.sort();
    v.join(", ")
}

/// `x in container` for the `eta_params_source` container (dict keys, list items or substring of a str).
fn contains(container: JsonRef<'_>, key: &str) -> bool {
    container.get(key).is_some()
        || container.text().is_some_and(|text| text.contains(key))
        || container
            .items()
            .is_some_and(|items| items.iter().any(|item| item.text().as_deref() == Some(key)))
}

/// `check_keys(envelope)`: (ok, errors, unknown_keys).
fn check_keys(envelope: JsonRef<'_>) -> Result<(bool, Vec<String>, Vec<String>), Raised> {
    let mut errs = vec![];
    let Some(params) = rget(envelope, "eta_params")?.filter(|value| !value.is_null()) else {
        return Ok((false, vec!["envelope 에 eta_params 가 없다".into()], vec![]));
    };
    if !params.is_object() {
        return Ok((
            false,
            vec![format!(
                "eta_params 가 dict 가 아니다: {}",
                repr(params.type_name())
            )],
            vec![],
        ));
    }
    let mut keys = params.fields();
    keys.sort_by(|a, b| a.0.cmp(&b.0));
    let unknown: Vec<_> = keys
        .iter()
        .filter(|(key, _)| {
            !eta::is_default_key(key) && !eta::ENVELOPE_META_KEYS.contains(&key.as_ref())
        })
        .map(|(key, _)| key.to_string())
        .collect();
    for k in &unknown {
        errs.push(format!(
            "eta_params.{k} 가 blackbox_eta.DEFAULTS 에 없다 — 현행 `if k in DEFAULTS` 필터가 **조용히 버린다**(가능: {})",
            sorted_names()
        ));
    }
    let src = rget(envelope, "eta_params_source")?.filter(|value| value.truthy());
    for (k, v) in keys {
        if eta::ENVELOPE_META_KEYS.contains(&k.as_ref()) {
            errs.push(format!(
                "eta_params.{k} 는 값이 아니라 메타다 — eta_params_source 로 이관하라"
            ));
            continue;
        }
        if !eta::is_default_key(&k) {
            continue;
        }
        if !matches!(v.type_name(), "int" | "float") {
            errs.push(format!("eta_params.{k} 는 수치여야 한다: {}", v.repr()));
        }
        if !src.is_some_and(|value| contains(value, &k)) {
            errs.push(format!(
                "eta_params.{k} 에 출처(eta_params_source)가 없다 — 헌법 §결정론 규율: 값 옆에 출처를 둔다"
            ));
        }
    }
    Ok((errs.is_empty(), errs, unknown))
}

#[derive(Default, Clone)]
pub struct A {
    pub node_dir: Option<String>,
    pub now: Option<String>,
    pub node_id: Option<String>,
    pub window_days: i64,
    pub mem_total_mib: Option<i64>,
    pub output: Option<String>,
    pub dry_run: bool,
    pub envelope: Option<String>,
    pub max_age_days: f64,
    /// `regen --manifest`: the node manifest the band (`derived.abs_band_mib`) is read from.
    pub manifest: Option<String>,
}

fn env_path(a: &A) -> String {
    match a.envelope.as_deref().filter(|e| !e.is_empty()) {
        Some(e) => e.to_string(),
        None => bb::join(a.node_dir.as_deref().unwrap_or(""), "envelope.json"),
    }
}

/// The text `", ".join(sorted(env.get("eta_params") or {}))` prints.
fn param_names(env: JsonRef<'_>) -> Result<String, Raised> {
    let Some(params) = rget(env, "eta_params")?.filter(|value| value.truthy()) else {
        return Ok(String::new());
    };
    let mut names: Vec<String> = if params.is_object() {
        params
            .fields()
            .into_iter()
            .map(|(key, _)| key.into_owned())
            .collect()
    } else if let Some(text) = params.text() {
        text.chars().map(|c| c.to_string()).collect()
    } else if let Some(items) = params.items() {
        items
            .into_iter()
            .map(|item| {
                item.text().map(|text| text.into_owned()).ok_or_else(|| {
                    Raised::new(
                        "TypeError",
                        &format!(
                            "sequence item 0: expected str instance, {} found",
                            item.type_name()
                        ),
                    )
                })
            })
            .collect::<Result<_, _>>()?
    } else {
        return Err(Raised::new(
            "TypeError",
            &format!("'{}' object is not iterable", params.type_name()),
        ));
    };
    names.sort();
    Ok(names.join(", "))
}

pub fn cmd_check_keys(a: &A) -> R<i32> {
    let path = env_path(a);
    if !bb::is_file(&path) {
        eprintln!("[regen] FAIL: envelope 이 없다: {path}");
        return Ok(1);
    }
    let env = OpenJson::read(&path)?;
    let (ok, errs, unknown) = check_keys(env.as_ref())?;
    println!("[regen] 키 정합 검증 → {path}");
    println!(
        "        정본 키(blackbox_eta.DEFAULTS) {} 종",
        eta::DEFAULTS.len()
    );
    let names = param_names(env.as_ref())?;
    println!("        envelope.eta_params 키: {names}");
    if ok {
        println!("[regen] PASS — 불일치 0");
        return Ok(0);
    }
    let _ = std::io::stdout().flush();
    for e in &errs {
        eprintln!("  ✗ {e}");
    }
    eprintln!(
        "[regen] FAIL — 불일치 {} 건(그중 미지 키 {} 건)",
        errs.len(),
        unknown.len()
    );
    Ok(1)
}

/// `envelope_age_days(envelope, now_utc)`.
fn envelope_age_days(envelope: JsonRef<'_>, now_utc: &str) -> Result<Option<f64>, Raised> {
    let g = rget(envelope, "generated_utc")?.filter(|v| v.truthy());
    let Some(g) = g else {
        return Ok(None);
    };
    let Some(gs) = str_of(Some(g)) else {
        return Err(Raised::new(
            "TypeError",
            "expected string or bytes-like object",
        ));
    };
    if !iso_ok(&gs) {
        return Ok(None);
    }
    Ok(Some((epoch(now_utc)? - epoch(&gs)?) as f64 / 86400.0))
}

/// `repr(OSError)` from the traceback text `Class: [Errno N] message: 'path'` (e.g. `PermissionError(13, 'Permission denied')`).
fn os_error_repr(text: &str) -> String {
    let Some((class, rest)) = text.split_once(": ") else {
        return text.to_string();
    };
    if let Some(r) = rest.strip_prefix("[Errno ") {
        if let Some((n, msg)) = r.split_once("] ") {
            let msg = msg.rsplit_once(": ").map_or(msg, |x| x.0);
            return format!("{class}({n}, {})", repr(msg));
        }
    }
    format!("{class}({})", repr(rest))
}

fn emit_event(node_dir: Option<&str>, now: &str, kind: &str, body: &str) {
    let Some(nd) = node_dir.filter(|n| !n.is_empty()) else {
        return;
    };
    let dir = bb::join(nd, "events");
    let month: String = now.chars().take(7).collect();
    let r = bb::makedirs(&dir, 0o777).and_then(|_| {
        bb::append(
            &bb::join(&dir, &format!("{month}.jsonl")),
            &format!("{body}\n"),
        )
    });
    if let Err(e) = r {
        eprintln!(
            "[regen] ⚠ 이벤트 기록 실패({kind}): {}",
            os_error_repr(&e.0)
        );
    }
}

fn stale_event(now: &str, mut fields: Value) -> String {
    fields["ts"] = json!(now);
    fields["kind"] = json!("envelope_stale");
    fields["source"] = json!("regen_envelope");
    dumps_sorted_unicode(&fields)
}

fn envelope_event(now: &str, kind: &str, mut fields: Vec<(&str, OpenJson)>) -> String {
    fields.extend([
        ("ts", text(now)),
        ("kind", text(kind)),
        ("source", text("regen_envelope")),
    ]);
    d(fields).sorted_spaced()
}

pub fn cmd_staleness(a: &A) -> R<i32> {
    let path = env_path(a);
    let now = parse_now(a.now.as_deref())?;
    let nd = a.node_dir.as_deref();
    if !bb::is_file(&path) {
        println!("[regen] ⚠ envelope 부재 — stale 로 간주: {path}");
        emit_event(
            nd,
            &now,
            "envelope_stale",
            &stale_event(&now, json!({"reason": "absent", "path": path})),
        );
        return Ok(0);
    }
    let env = OpenJson::read(&path)?;
    let age = envelope_age_days(env.as_ref(), &now)?;
    let state = opt(rget(env.as_ref(), "state")?.map(JsonRef::to_owned));
    let Some(age) = age else {
        println!("[regen] ⚠ generated_utc 파싱 불가 — stale 로 간주");
        emit_event(
            nd,
            &now,
            "envelope_stale",
            &stale_event(&now, json!({"reason": "unparsable_generated_utc"})),
        );
        return Ok(0);
    };
    let stale = age > a.max_age_days || state.as_ref().text().as_deref() != Some("measured");
    let line = format!(
        "[regen] envelope age={}일 state={} (임계 {}일)",
        bb::fixed(age, 2),
        state.as_ref().display(),
        bb::significant(a.max_age_days)
    );
    if stale {
        println!("{line} → ⚠ STALE (경고 · 차단 아님)");
        emit_event(
            nd,
            &now,
            "envelope_stale",
            &envelope_event(
                &now,
                "envelope_stale",
                vec![
                    ("age_days", OpenJson::float(eta::round3(age))),
                    ("state", state),
                    ("max_age_days", OpenJson::float(a.max_age_days)),
                ],
            ),
        );
    } else {
        println!("{line} → OK");
    }
    Ok(0)
}

fn node_id_ok(s: &str) -> bool {
    Regex::new(NODE_ID_PATTERN).match_(s).is_some()
}

pub fn cmd_regen(a: &A) -> R<i32> {
    cmd_regen_with(a, eta::read_mem_total_mib)
}

fn cmd_regen_with(a: &A, mem_reader: fn() -> Option<i64>) -> R<i32> {
    let now = parse_now(a.now.as_deref())?;
    let node_dir = match a.node_dir.as_deref().filter(|n| !n.is_empty()) {
        Some(n) if bb::is_dir(n) => n.to_string(),
        _ => {
            eprintln!(
                "[regen] FAIL: --node-dir 이 없다: {}",
                a.node_dir.as_deref().map_or("None".into(), repr)
            );
            return Ok(1);
        }
    };
    let node_id = match a.node_id.as_deref().filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => bb::basename(&bb::normpath(&node_dir)),
    };
    if !node_id_ok(&node_id) {
        eprintln!(
            "[regen] FAIL: node_id {} 가 스킴 위반이다 — {}",
            repr(&node_id),
            NODE_ID_PATTERN
        );
        eprintln!("[regen]       node_id ::= manifest nodes[].role 슬러그(terraforming_node SKILL.md §2.7.6). hostname 파생은 폐지됐다.");
        eprintln!("[regen]       경로를 docs/logs/<role> 로 마이그레이션하거나 --node-id=<slug> 로 명시하라.");
        return Ok(1);
    }
    let (mt, mts) = match a.mem_total_mib.filter(|m| *m != 0) {
        Some(m) => (Some(m), "explicit:--mem-total-mib".to_string()),
        None => {
            let mt = mem_reader();
            (
                mt,
                if mt.is_none() {
                    "unknown:/proc/meminfo 판독 실패".into()
                } else {
                    "measured:/proc/meminfo MemTotal".into()
                },
            )
        }
    };
    // The band is the node floor of its manifest (no default): an unreadable or incomplete manifest writes nothing.
    let band = match a.manifest.as_deref().filter(|m| !m.is_empty()) {
        None => Err("--manifest <output/<topology>/manifest.yaml> 필수 — derived.abs_band_mib 는 manifest host_safety.mem_floor_mib 에서만 읽는다(기본값 없음)".to_string()),
        Some(m) => eta::manifest_band(m),
    };
    let (band_mib, band_source) = match band {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[regen] FAIL(envelope 미기록): {e}");
            return Ok(1);
        }
    };
    let kl_floor = match a.manifest.as_deref().filter(|m| !m.is_empty()).map(eta::manifest_kill_latency_floor) {
        Some(Ok(f)) => f,
        Some(Err(e)) => {
            eprintln!("[regen] FAIL(envelope 미기록): {e}");
            return Ok(1);
        }
        None => None,
    };
    let env = build_envelope(
        &node_id,
        &node_dir,
        &now,
        a.window_days,
        mt,
        &mts,
        (band_mib, &band_source),
        kl_floor.as_ref().map(|(f, s)| (*f, s.as_str())),
    )?;
    let (ok, errs, _) = check_keys(env.as_ref())?;
    if !ok {
        eprintln!("[regen] FAIL: 생성한 envelope 이 키 정합을 위반했다(생성기 결함):");
        for e in errs {
            eprintln!("  ✗ {e}");
        }
        return Ok(1);
    }
    let out = match a.output.as_deref().filter(|o| !o.is_empty()) {
        Some(o) => o.to_string(),
        None => bb::join(&node_dir, "envelope.json"),
    };
    let body = env.sorted_pretty() + "\n";
    if a.dry_run {
        println!("{body}");
        eprintln!("[regen] (dry-run) 쓰지 않았다 → {out}");
        return Ok(0);
    }
    bb::write_atomic(&out, &body)?;
    let g = |path: &[&str]| {
        path.iter()
            .try_fold(env.as_ref(), |record, key| record.get(key))
            .unwrap_or(JsonRef::Native(&Value::Null))
    };
    let len = |path: &[&str]| g(path).items().map_or(0, |items| items.len());
    println!("[regen] {node_id} → {out}");
    println!(
        "        state={} · samples={} · 원시일={} · rollup일={} · 결손일={}",
        g(&["state"]).display(),
        g(&["samples", "count"]).display(),
        len(&["provenance", "days_from_samples"]),
        len(&["provenance", "days_from_rollup"]),
        len(&["provenance", "days_missing"])
    );
    println!(
        "        하강률 max={} p99={} p50={} (정확백분위={})",
        g(&["descent_rate_mib_s", "max"]).display(),
        g(&["descent_rate_mib_s", "p99"]).display(),
        g(&["descent_rate_mib_s", "p50"]).display(),
        g(&["provenance", "percentiles_exact"]).display()
    );
    println!(
        "        kill 지연 실측 max={} p50={} n={} ({})",
        g(&["kill", "latency_s", "max"]).display(),
        g(&["kill", "latency_s", "p50"]).display(),
        g(&["kill", "latency_s", "n"]).display(),
        g(&["kill", "latency_s", "scope"]).display()
    );
    if g(&["derived"]).truthy() {
        println!(
            "        파생: runway={}s · 무조건-트립 경계={} MiB/s{}",
            g(&["derived", "runway_s"]).display(),
            g(&["derived", "unconditional_trip_rate_mib_s"]).display(),
            if g(&["derived", "observed_max_rate_exceeds_unconditional"]).truthy() {
                "  ⚠ 관측 최대 하강률이 이 경계를 넘는다"
            } else {
                ""
            }
        );
    }
    emit_event(
        Some(&node_dir),
        &now,
        "envelope_regenerated",
        &envelope_event(
            &now,
            "envelope_regenerated",
            vec![
                ("state", g(&["state"]).to_owned()),
                (
                    "descent_max_mib_s",
                    g(&["descent_rate_mib_s", "max"]).to_owned(),
                ),
                (
                    "kill_latency_max_s",
                    g(&["kill", "latency_s", "max"]).to_owned(),
                ),
                ("window_days", int(a.window_days)),
            ],
        ),
    );
    Ok(0)
}

fn self_test() -> i32 {
    use agent_runtime_support::serde_json;

    let mut checks: Vec<(String, bool)> = vec![];
    let mut c = |n: &str, b: bool| checks.push((n.to_string(), b));
    let td = bb::TempDir::new();
    let nd = bb::join(td.path(), "node-x");
    for sub in ["samples", "events", "rollup"] {
        let _ = std::fs::create_dir_all(bb::join(&nd, sub));
    }
    let hdr = "ts,mem_avail,mem_rate,gpu_temp,gpu_pwr,gpu_sm,gpu_util,gpu_mem,load1,ctr_n\n";
    let mut body = hdr.to_string();
    for (i, (m, r)) in [
        (100000, 0.0),
        (90000, 23313.5),
        (80000, 5.0),
        (70000, -3.0),
        (60000, 1.0),
    ]
    .iter()
    .enumerate()
    {
        body.push_str(&format!(
            "{},{},{},50,10,1,0,,0.5,1\n",
            1000 + i,
            m,
            bb::significant(*r)
        ));
    }
    let _ = std::fs::write(bb::join(&nd, "samples/2026-07-31.csv"), body);
    let _ = std::fs::write(
        bb::join(&nd, "rollup/2026-07-30.json"),
        r#"{"day": "2026-07-30", "samples": 10, "mem_avail_mib": {"min": 5000.0, "max": 111111.0}, "descent_rate_mib_s": {"max": 99.0}}"#,
    );
    let evs = "{\"ts\": \"2026-07-31T00:00:10Z\", \"kind\": \"watchdog_trip\", \"mem_avail_mib\": 31487, \"targets\": \"abc\"}\n{\"ts\": \"2026-07-31T00:00:13Z\", \"kind\": \"watchdog_kill_ack\", \"targets\": \"abc\"}\n";
    let month_events = std::fs::write(bb::join(&nd, "events/2026-07.jsonl"), evs);
    let watchdog_events = std::fs::write(bb::join(&nd, "events/watchdog.jsonl"), evs);
    // The node manifest the band comes from: a floor (9216) unlike any historical literal, so the envelope proves where
    // its band came from (plan_26120817 D12).
    let manifest = bb::join(td.path(), "manifest.yaml");
    let manifest_fixture = std::fs::write(
        &manifest,
        "host_safety:\n  mem_floor_mib: 9216\n  mem_floor_source: \"fixture(self-test)\"\n",
    );
    let band = eta::manifest_band(&manifest).unwrap_or((0, String::new()));
    c(
        "manifest 하한 판독(host_safety.mem_floor_mib + 출처)",
        manifest_fixture.is_ok()
            && band == (9216, "manifest:host_safety.mem_floor_mib(fixture(self-test))".to_string()),
    );

    fn field<'a>(env: &'a OpenJson, path: &[&str]) -> Option<JsonRef<'a>> {
        path.iter()
            .try_fold(env.as_ref(), |value, key| value.get(key))
    }
    let equals = |env: &OpenJson, path: &[&str], expected: Value| match field(env, path) {
        Some(JsonRef::Native(value)) => value == &expected,
        Some(value) => value.strict_eq(JsonRef::Native(&expected)),
        None => false,
    };
    let env = build_envelope(
        "node-x",
        &nd,
        "2026-07-31T12:00:00Z",
        3,
        Some(124610),
        "explicit:self-test",
        (band.0, &band.1),
        None,
    )
    .unwrap();
    c(
        "state=measured",
        equals(&env, &["state"], json!("measured")),
    );
    c(
        "실측 하강률 max 보존(23313.5)",
        equals(&env, &["descent_rate_mib_s", "max"], json!(23313.5)),
    );
    c(
        "rollup 대체분의 max 도 합쳐진다(최대의 최대)",
        equals(&env, &["mem_avail_mib", "max"], json!(111111.0)),
    );
    c(
        "rollup 대체분의 min 도 합쳐진다",
        equals(&env, &["mem_avail_mib", "min"], json!(5000.0)),
    );
    c(
        "rollup 섞이면 percentiles_exact=False",
        equals(&env, &["provenance", "percentiles_exact"], json!(false)),
    );
    c(
        "음수 rate(상승)는 하강 표본에서 제외",
        equals(&env, &["descent_rate_mib_s", "falling_samples"], json!(3)),
    );
    c(
        "kill 지연 실측 3초·중복 제거로 n=1",
        month_events.is_ok()
            && watchdog_events.is_ok()
            && equals(&env, &["kill", "latency_s", "max"], json!(3.0))
            && equals(&env, &["kill", "latency_s", "n"], json!(1)),
    );
    let starts = |value: Option<JsonRef<'_>>, prefix: &str| {
        value
            .and_then(JsonRef::text)
            .is_some_and(|text| text.starts_with(prefix))
    };
    c(
        "kill_latency_s 출처가 measured 로 표기",
        starts(
            field(&env, &["eta_params_source", "kill_latency_s"]),
            "measured:",
        ),
    );
    c(
        "기본값 통과분은 default 로 표기",
        starts(
            field(&env, &["eta_params_source", "agent_act_s"]),
            "default:",
        ),
    );
    c(
        "상시 공란 컬럼이 absent_fields 로 잡힌다",
        field(&env, &["provenance", "absent_fields"])
            .and_then(JsonRef::items)
            .is_some_and(|fields| {
                fields
                    .into_iter()
                    .any(|value| value.text().as_deref() == Some("gpu_mem"))
            }),
    );
    c(
        "파생 runway 가 측정 kill 지연을 반영",
        equals(&env, &["derived", "runway_s"], json!(7.0)),
    );
    c(
        "무조건-트립 경계가 mem_total 에서 파생",
        equals(
            &env,
            &["derived", "unconditional_trip_rate_mib_s"],
            json!(17801.4),
        ),
    );
    c(
        "관측 최대가 경계를 넘으면 표시",
        equals(
            &env,
            &["derived", "observed_max_rate_exceeds_unconditional"],
            json!(true),
        ),
    );
    let env2 = build_envelope(
        "node-x",
        &nd,
        "2026-07-31T12:00:00Z",
        3,
        Some(62305),
        "explicit:self-test",
        (band.0, &band.1),
        None,
    )
    .unwrap();
    c(
        "경계가 mem_total 변경을 따라간다",
        equals(
            &env2,
            &["derived", "unconditional_trip_rate_mib_s"],
            json!(8900.7),
        ),
    );
    let mk = |floor: Option<(f64, &str)>| {
        build_envelope(
            "node-x",
            &nd,
            "2026-07-31T12:00:00Z",
            3,
            Some(124610),
            "explicit:self-test",
            (band.0, &band.1),
            floor,
        )
        .unwrap()
    };
    let src_of = |e: &OpenJson| match field(e, &["eta_params_source", "kill_latency_s"]) {
        Some(v) => str_of(Some(v)).map(|x| x.to_string()).unwrap_or_default(),
        None => String::new(),
    };
    let env_hi = mk(Some((6.0, "fixture 하한")));
    c(
        "★ kill_latency 하한이 실측(3.0)보다 크면 하한 · declared 출처에 실측 병기",
        equals(&env_hi, &["eta_params", "kill_latency_s"], json!(6.0))
            && src_of(&env_hi).starts_with("declared:manifest:host_safety.kill_latency_floor_s(fixture 하한)")
            && src_of(&env_hi).contains("measured_max=3"),
    );
    let env_lo = mk(Some((2.0, "fixture 하한")));
    c(
        "kill_latency 실측이 하한보다 크면 실측 · measured 출처",
        equals(&env_lo, &["eta_params", "kill_latency_s"], json!(3.0)) && src_of(&env_lo).starts_with("measured:events"),
    );
    c(
        "kill_latency 하한 없음 = 현행 동작(실측)",
        equals(&env, &["eta_params", "kill_latency_s"], json!(3.0)) && src_of(&env).starts_with("measured:events"),
    );
    let fl_ok = bb::join(td.path(), "manifest_floor.yaml");
    let fl_nosrc = bb::join(td.path(), "manifest_floor_nosrc.yaml");
    let w1 = std::fs::write(&fl_ok, "host_safety:\n  kill_latency_floor_s: 6.0\n  kill_latency_floor_source: \"x\"\n");
    let w2 = std::fs::write(&fl_nosrc, "host_safety:\n  kill_latency_floor_s: 6.0\n");
    c(
        "★ manifest kill_latency_floor 판독: 출처 동반만 읽고 출처 없으면 거부 · 선언 없으면 None",
        w1.is_ok()
            && w2.is_ok()
            && eta::manifest_kill_latency_floor(&fl_ok) == Ok(Some((6.0, "x".to_string())))
            && eta::manifest_kill_latency_floor(&fl_nosrc).is_err()
            && eta::manifest_kill_latency_floor(&manifest) == Ok(None),
    );
    c(
        "이중규칙 정수 상한이 envelope 에 실린다(124610/7=17801)",
        equals(&env, &["derived", "max_rate_mib_s"], json!(17801)),
    );
    c(
        "정수 상한도 mem_total 을 따라간다",
        equals(&env2, &["derived", "max_rate_mib_s"], json!(8900)),
    );
    c(
        "★ 절대 밴드가 manifest host_safety.mem_floor_mib 에서 온다(출처 동반)",
        equals(&env, &["derived", "abs_band_mib"], json!(9216))
            && equals(
                &env,
                &["derived", "abs_band_source"],
                json!("manifest:host_safety.mem_floor_mib(fixture(self-test))"),
            ),
    );
    let ck = |view| check_keys(view).unwrap_or((false, vec![], vec![]));
    let (ok, errs, _) = ck(env.as_ref());
    c("생성 산출물은 키 정합 통과", ok && errs.is_empty());
    let legacy = json!({
        "eta_params": {
            "agent_act_s": 300,
            "agent_notify_s": 900,
            "daemon_kill_s": 6,
            "eta_floor_s": 6.0,
            "provenance": "초기 임의값",
        },
        "eta_params_source": {},
    });
    let (ok2, errs2, mut unk2) = ck(JsonRef::Native(&legacy));
    unk2.sort();
    c(
        "★ seed envelope 의 미지 키 2건 검출(daemon_kill_s·eta_floor_s)",
        !ok2 && unk2 == vec!["daemon_kill_s", "eta_floor_s"],
    );
    c(
        "eta_params.provenance 는 이관 요구로 잡힌다",
        errs2.iter().any(|e| e.contains("이관")),
    );
    c(
        "출처 누락도 잡힌다",
        errs2.iter().any(|e| e.contains("출처")),
    );
    let invalid = json!({
        "eta_params": {"kill_latency_s": "4.0"},
        "eta_params_source": {"kill_latency_s": "x"},
    });
    let (ok3, errs3, _) = ck(JsonRef::Native(&invalid));
    c(
        "문자열 값 거부",
        !ok3 && errs3.iter().any(|e| e.contains("수치")),
    );
    let minimal = json!({
        "eta_params": {"kill_latency_s": 4.0},
        "eta_params_source": {"kill_latency_s": "measured:x"},
    });
    let (ok4, _, _) = ck(JsonRef::Native(&minimal));
    c("정상 최소 envelope 통과", ok4);
    c(
        "age 계산(0.5일)",
        envelope_age_days(
            JsonRef::Native(&json!({"generated_utc":"2026-07-31T00:00:00Z"})),
            "2026-07-31T12:00:00Z",
        )
        .ok()
        .flatten()
        .is_some_and(|x| (x - 0.5).abs() < 1e-9),
    );
    c(
        "generated_utc 불량 → None",
        matches!(
            envelope_age_days(
                JsonRef::Native(&json!({"generated_utc":"bad"})),
                "2026-07-31T12:00:00Z"
            ),
            Ok(None)
        ),
    );
    let ls = |p: &str| bb::listdir_sorted(p).unwrap_or_default();
    let before = ls(&bb::join(&nd, "samples"));
    let mk = |node_dir: &str, node_id: Option<&str>| A {
        node_dir: Some(node_dir.to_string()),
        node_id: node_id.map(String::from),
        now: Some("2026-07-31T12:00:00Z".into()),
        window_days: 3,
        mem_total_mib: Some(124610),
        output: None,
        dry_run: false,
        manifest: Some(manifest.clone()),
        ..Default::default()
    };
    let rc = |r: R<i32>| match r {
        Ok(c) => c,
        Err(Fail::Code(c)) => c,
        Err(Fail::Exit(_)) => 1,
        Err(Fail::Raise(e)) => panic!("self-test raised {}", e.0),
    };
    let r = rc(cmd_regen(&mk(&nd, None)));
    c("regen 성공", r == 0);
    c(
        "envelope.json 기록됨",
        bb::is_file(&bb::join(&nd, "envelope.json")),
    );
    c(
        "원시 samples 미편집",
        ls(&bb::join(&nd, "samples")) == before,
    );
    c(
        ".tmp 잔재 없음",
        std::fs::metadata(bb::join(&nd, "envelope.json.tmp")).is_err(),
    );
    let wrote = std::fs::read(bb::join(&nd, "envelope.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or(Value::Null);
    c("기록본이 키 정합 통과", ck(JsonRef::Native(&wrote)).0);
    let evs = load_events(&nd).unwrap_or_default();
    c(
        "재생성 이벤트 기록",
        evs.iter()
            .any(|e| str_of(e.as_ref().get("kind")).as_deref() == Some("envelope_regenerated")),
    );
    c("node_id 정규식 양성", node_id_ok("sub2"));
    c(
        "node_id 정규식 음성(hostname 잔재)",
        !node_id_ok("spark-A73E"),
    );
    let bad_nd = bb::join(td.path(), "Spark-BAD");
    let fixture = std::fs::create_dir_all(bb::join(&bad_nd, "samples"));
    let rc_bad = rc(cmd_regen(&mk(&bad_nd, None)));
    c(
        "스킴 위반 node_dir 거부(rc=1)",
        fixture.is_ok() && rc_bad == 1,
    );
    c(
        "거부 시 envelope 미기록",
        std::fs::metadata(bb::join(&bad_nd, "envelope.json")).is_err(),
    );
    c(
        "--node-id 명시로 우회 가능",
        rc(cmd_regen(&mk(&bad_nd, Some("sub")))) == 0,
    );
    let no_manifest_nd = bb::join(td.path(), "node-nm");
    let nm_fixture = std::fs::create_dir_all(bb::join(&no_manifest_nd, "samples"));
    let mut nm = mk(&no_manifest_nd, None);
    nm.manifest = None;
    let rc_nm = rc(cmd_regen(&nm));
    nm.manifest = Some(bb::join(td.path(), "absent.yaml"));
    let rc_absent = rc(cmd_regen(&nm));
    c(
        "★ manifest 없음·판독 불가 → 거부(rc=1) · envelope 미기록(밴드 기본값 없음)",
        nm_fixture.is_ok()
            && rc_nm == 1
            && rc_absent == 1
            && std::fs::metadata(bb::join(&no_manifest_nd, "envelope.json")).is_err(),
    );
    c(
        "비ISO --now 거부",
        parse_now(Some("2026-07-31 12:00:00")).is_err(),
    );
    drop(td);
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

static REGEN_ARGS: [Arg; 8] = [
    HELP,
    store(&["--now"]).required(),
    store(&["--node-id"]),
    store(&["--window-days"]).int(),
    store(&["--mem-total-mib"]).int(),
    store(&["-o", "--output"]),
    flag(&["--dry-run"]),
    store(&["--manifest"]).required(),
];
static CHECK_ARGS: [Arg; 2] = [HELP, store(&["--envelope"])];
static STALE_ARGS: [Arg; 4] = [
    HELP,
    store(&["--now"]).required(),
    store(&["--envelope"]),
    store(&["--max-age-days"]).float(),
];

static REGEN: Spec = Spec {
    prog: "regen_envelope.sh regen",
    usage: include_str!("../help/regen_envelope.regen.usage"),
    help: include_str!("../help/regen_envelope.regen.help"),
    args: &REGEN_ARGS,
    subs: None,
};
static CHECK: Spec = Spec {
    prog: "regen_envelope.sh check-keys",
    usage: include_str!("../help/regen_envelope.check-keys.usage"),
    help: include_str!("../help/regen_envelope.check-keys.help"),
    args: &CHECK_ARGS,
    subs: None,
};
static STALE: Spec = Spec {
    prog: "regen_envelope.sh staleness",
    usage: include_str!("../help/regen_envelope.staleness.usage"),
    help: include_str!("../help/regen_envelope.staleness.help"),
    args: &STALE_ARGS,
    subs: None,
};

static TOP_ARGS: [Arg; 3] = [HELP, store(&["--node-dir"]), flag(&["--self-test"])];

pub static SPEC: Spec = Spec {
    prog: "regen_envelope.sh",
    usage: include_str!("../help/regen_envelope.usage"),
    help: include_str!("../help/regen_envelope.help"),
    args: &TOP_ARGS,
    subs: Some((
        "cmd",
        &[
            ("regen", &REGEN),
            ("check-keys", &CHECK),
            ("staleness", &STALE),
        ],
    )),
};

fn run(p: &Parsed) -> R<i32> {
    if p.flag(2) {
        return Ok(self_test());
    }
    let Some((name, sp)) = p.sub.as_ref() else {
        argp::print_help_stdout(&SPEC);
        return Ok(1);
    };
    let mut a = A {
        node_dir: p.text(1).map(String::from),
        ..Default::default()
    };
    match name.as_str() {
        "regen" => {
            a.now = sp.text(1).map(String::from);
            a.node_id = sp.text(2).map(String::from);
            a.window_days = sp.int(3).unwrap_or(14);
            a.mem_total_mib = sp.int(4);
            a.output = sp.text(5).map(String::from);
            a.dry_run = sp.flag(6);
            a.manifest = sp.text(7).map(String::from);
            cmd_regen(&a)
        }
        "check-keys" => {
            a.envelope = sp.text(1).map(String::from);
            cmd_check_keys(&a)
        }
        _ => {
            a.now = sp.text(1).map(String::from);
            a.envelope = sp.text(2).map(String::from);
            a.max_age_days = sp.float(3).unwrap_or(7.0);
            cmd_staleness(&a)
        }
    }
}

pub fn main(argv: &[String]) -> i32 {
    match argp::parse(&SPEC, argv) {
        Outcome::Exit(c) => c,
        Outcome::Ok(p) => bb::finish(run(&p)),
    }
}
