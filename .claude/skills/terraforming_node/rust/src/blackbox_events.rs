//! `blackbox_events.py` — the scattered kill paths (memory watchdogs, ETA watchdog, thermal/power watchdog, liveness,
//! earlyoom, kernel OOM) folded into one event plane (`events/<YYYY-MM>.jsonl`), harvested incrementally from journald
//! with per-source cursors (`events/.cursors.json`), plus the unclean-boot scan. Same flags, exit codes, texts and
//! files as the original; journald is read through `journalctl` exactly as the original calls it.
//!
//! Exit codes: 0 = success · 2 = usage error / self-test failed.

use crate::argp::{self, flag, store, Arg, Outcome, Spec, HELP};
use crate::bb::{self, Fail, JsonRef, OpenJson, R};
use crate::py;
use crate::pyre::{Match, Regex};
use crate::raise::Raised;
use agent_runtime_support::pyvalue::PyValue;
use agent_runtime_support::serde_json::{json, Value};
use std::borrow::Cow;
use std::sync::OnceLock;

pub const SCHEMA_VERSION: i64 = 1;
pub const CURSOR_FILE: &str = ".cursors.json";

fn text(value: impl Into<String>) -> OpenJson {
    OpenJson::Native(Value::String(value.into()))
}

fn null() -> OpenJson {
    OpenJson::Native(Value::Null)
}

/// `_num_or_none(text)`: '90' -> 90 · '90.5' -> 90.5 · 'na' (absent) -> None.
fn num_or_none(text: Option<&str>) -> OpenJson {
    let Some(text) = text.filter(|text| *text != "na") else {
        return null();
    };
    if text.contains('.') {
        return bb::parse_float(text).map_or_else(|_| null(), OpenJson::float);
    }
    let Ok(integer) = bb::parse_integer(text) else {
        return null();
    };
    if let Ok(value) = integer.parse::<i64>() {
        OpenJson::Native(json!(value))
    } else if let Ok(value) = integer.parse::<u64>() {
        OpenJson::Native(json!(value))
    } else {
        OpenJson::Historical(PyValue::Int(integer.parse().expect("normalized integer")))
    }
}

fn int_g(m: &Match, i: usize) -> OpenJson {
    // groups are `\d+` / `-?\d+`: Python `int()` of them always succeeds
    num_or_none(m.group(i))
}
fn s_g(m: &Match, i: usize) -> OpenJson {
    text(m.group(i).unwrap_or(""))
}
fn strip_g(m: &Match, i: usize) -> OpenJson {
    text(py::strip(m.group(i).unwrap_or("")))
}

type EventFields = Vec<(&'static str, OpenJson)>;
type Build = fn(&Match) -> EventFields;

fn parsers() -> &'static Vec<(Regex, Build)> {
    static P: OnceLock<Vec<(Regex, Build)>> = OnceLock::new();
    P.get_or_init(|| {
        let v: Vec<(&str, Build)> = vec![
            (
                r"\[(?:mem|bb)-watchdog\]\s+TRIP\s+MemAvailable=(\d+)MiB\s+<\s+(\d+)MiB.*?docker kill\s+(\S+)",
                |m| {
                    vec![
                        ("kind", text("watchdog_trip")),
                        ("mem_avail_mib", int_g(m, 1)),
                        ("threshold_mib", int_g(m, 2)),
                        ("target", s_g(m, 3)),
                        ("target_kind", text("container")),
                        ("action", text("docker_kill")),
                        ("rule", text("absolute")),
                    ]
                },
            ),
            (
                r"\[mem-watchdog\]\s+TRIP\s+MemAvailable=(\d+)MiB\s+<\s+(\d+)MiB\s+→\s+target_kind=pgid\s+pgid=(\d+)\s+starttime=(\d+)",
                |m| {
                    vec![
                        ("kind", text("watchdog_trip")),
                        ("mem_avail_mib", int_g(m, 1)),
                        ("threshold_mib", int_g(m, 2)),
                        ("target", text(format!("pgid:{}", m.group(3).unwrap_or("")))),
                        ("target_kind", text("pgid")),
                        ("pgid", int_g(m, 3)),
                        ("starttime", int_g(m, 4)),
                        ("action", text("pgid_term_kill")),
                        ("rule", text("absolute")),
                    ]
                },
            ),
            (
                r"\[bb-watchdog\]\s+TRIP\s+mem=(\d+)MiB\s+rate=(-?\d+)MiB/s\s+streak=(\d+)\s+→\s+docker kill\s+(.+?)\s+\d{4}-",
                |m| {
                    vec![
                        ("kind", text("watchdog_trip")),
                        ("mem_avail_mib", int_g(m, 1)),
                        ("rate_mib_s", int_g(m, 2)),
                        ("streak", int_g(m, 3)),
                        ("target", strip_g(m, 4)),
                        ("target_kind", text("container")),
                        ("action", text("docker_kill")),
                        ("rule", text("eta")),
                    ]
                },
            ),
            (
                r"\[(?:mem|bb)-watchdog\]\s+TRIP-nomatch\s+(?:MemAvailable=|mem=)(\d+)MiB",
                |m| {
                    vec![
                        ("kind", text("watchdog_trip_nomatch")),
                        ("mem_avail_mib", int_g(m, 1)),
                        ("action", text("none")),
                    ]
                },
            ),
            (
                r"\[bb-watchdog\]\s+TRIP-ARM\s+mem=(\d+)MiB\s+rate=(-?\d+)MiB/s",
                |m| {
                    vec![
                        ("kind", text("watchdog_trip_arm")),
                        ("mem_avail_mib", int_g(m, 1)),
                        ("rate_mib_s", int_g(m, 2)),
                    ]
                },
            ),
            (
                r"\[tp-watchdog\]\s+TRIP\s+rule=(\S+)\s+gpu=(\S+?)W\s+soc=(\S+?)C\s+buckets=(\d+)/(\d+)\s+streak=(\d+)\s+→\s+docker kill\s+(.+?)\s+\d{4}-",
                |m| {
                    vec![
                        ("kind", text("thermal_trip")),
                        ("rule", s_g(m, 1)),
                        ("gpu_pwr_w", num_or_none(m.group(2))),
                        ("soc_temp_c", num_or_none(m.group(3))),
                        ("gpu_bucket", int_g(m, 4)),
                        ("soc_bucket", int_g(m, 5)),
                        ("soc_hard_streak", int_g(m, 6)),
                        ("target", strip_g(m, 7)),
                        ("action", text("docker_kill")),
                    ]
                },
            ),
            (
                r"\[tp-watchdog\]\s+TRIP-DRYRUN\s+rule=(\S+)\s+gpu=(\S+?)W\s+soc=(\S+?)C\s+buckets=(\d+)/(\d+)",
                |m| {
                    vec![
                        ("kind", text("thermal_trip_dryrun")),
                        ("rule", s_g(m, 1)),
                        ("gpu_pwr_w", num_or_none(m.group(2))),
                        ("soc_temp_c", num_or_none(m.group(3))),
                        ("gpu_bucket", int_g(m, 4)),
                        ("soc_bucket", int_g(m, 5)),
                        ("action", text("none")),
                    ]
                },
            ),
            (
                r"\[tp-watchdog\]\s+TRIP-nomatch\s+rule=(\S+)\s+gpu=(\S+?)W\s+soc=(\S+?)C",
                |m| {
                    vec![
                        ("kind", text("thermal_trip_nomatch")),
                        ("rule", s_g(m, 1)),
                        ("gpu_pwr_w", num_or_none(m.group(2))),
                        ("soc_temp_c", num_or_none(m.group(3))),
                        ("action", text("none")),
                    ]
                },
            ),
            (
                r"\[tp-watchdog\]\s+GPU-STALE\s+수집기 꼬리가\s+(\d+)s\s+뒤짐",
                |m| {
                    vec![
                        ("kind", text("thermal_gpu_stale")),
                        ("lag_s", int_g(m, 1)),
                        ("axis", text("frozen")),
                    ]
                },
            ),
            (r"\[tp-watchdog\]\s+GPU-STALE\s+해제", |_| {
                vec![
                    ("kind", text("thermal_gpu_stale_clear")),
                    ("axis", text("resumed")),
                ]
            }),
            (
                r"\[tp-watchdog\]\s+start\s+mode=(\S+)\s+filter='([^']*)'",
                |m| {
                    vec![
                        ("kind", text("thermal_watchdog_start")),
                        ("mode", s_g(m, 1)),
                        ("filter", s_g(m, 2)),
                    ]
                },
            ),
            (
                r"\[liveness\]\s+TRIP\s+엔진교착.*?정체\s+(\d+)s.*?docker kill\s+(\S+)",
                |m| {
                    vec![
                        ("kind", text("liveness_trip")),
                        ("stalled_s", int_g(m, 1)),
                        ("target", s_g(m, 2)),
                        ("action", text("docker_kill")),
                    ]
                },
            ),
            (
                r#"sending SIG(TERM|KILL) to process (\d+)\s+uid\s+\d+\s+"([^"]*)""#,
                |m| {
                    vec![
                        ("kind", text("earlyoom_kill")),
                        ("signal", text(format!("SIG{}", m.group(1).unwrap_or("")))),
                        ("pid", int_g(m, 2)),
                        ("process", s_g(m, 3)),
                        ("action", text("signal")),
                    ]
                },
            ),
            (
                r"Out of memory: Killed process (\d+) \(([^)]*)\)",
                |m| {
                    vec![
                        ("kind", text("kernel_oom_kill")),
                        ("pid", int_g(m, 1)),
                        ("process", s_g(m, 2)),
                        ("action", text("kernel_kill")),
                    ]
                },
            ),
            (
                r"\[(?:mem|bb)-watchdog\]\s+start\s+filter='([^']*)'",
                |m| {
                    let f = m.group(1).unwrap_or("");
                    vec![
                        ("kind", text("watchdog_start")),
                        ("filter", text(f)),
                        (
                            "target_kind",
                            text(if f.starts_with("pgid:") { "pgid" } else { "container" }),
                        ),
                    ]
                },
            ),
        ];
        v.into_iter().map(|(p, b)| (Regex::new(p), b)).collect()
    })
}

fn re(pat: &'static str, cell: &'static OnceLock<Regex>) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat))
}

/// Event fields recognized in a journald MESSAGE body.
fn message_fields(msg: &str) -> Option<EventFields> {
    if msg.is_empty() {
        return None;
    }
    for (rx, build) in parsers() {
        if let Some(m) = rx.search(msg) {
            return Some(build(&m));
        }
    }
    static ACK: OnceLock<Regex> = OnceLock::new();
    static TP_ACK: OnceLock<Regex> = OnceLock::new();
    let stripped = py::strip(msg);
    if let Some(m) = re(r"^\[(?:mem|bb)-watchdog\]\s+([0-9a-f]{8,})\s*$", &ACK).match_(stripped) {
        return Some(vec![
            ("kind", text("watchdog_kill_ack")),
            ("target", s_g(&m, 1)),
        ]);
    }
    if let Some(m) = re(r"^\[tp-watchdog\]\s+([0-9a-f]{8,})\s*$", &TP_ACK).match_(stripped) {
        return Some(vec![
            ("kind", text("thermal_kill_ack")),
            ("target", s_g(&m, 1)),
        ]);
    }
    None
}

/// `re.search(CLEAN_SHUTDOWN, text, re.IGNORECASE)`.
fn clean_shutdown(text: &str) -> bool {
    static CS: OnceLock<Regex> = OnceLock::new();
    let lower = text.to_lowercase();
    re(
        r"(systemd-shutdown|reached target\s+(power-off|reboot|shutdown|halt)|shutting down|powering off|rebooting)",
        &CS,
    )
    .search(&lower)
    .is_some()
}

/// `datetime.fromtimestamp(us / 1e6, tz=utc).strftime("%Y-%m-%dT%H:%M:%SZ")`, None out of range.
fn iso_from_seconds(x: f64) -> Option<String> {
    if !x.is_finite() {
        return None;
    }
    let mut t = x.trunc();
    let frac = x - t;
    let us = (frac * 1e6).round_ties_even();
    if us >= 1e6 {
        t += 1.0;
    } else if us < 0.0 {
        t -= 1.0;
    }
    if !(-62135596800.0..=253402300799.0).contains(&t) {
        return None;
    }
    Some(crate::pytime::DateTime::from_epoch(t as i64).iso_z())
}

fn int_value(value: JsonRef<'_>) -> Result<Option<i64>, Raised> {
    match value {
        JsonRef::Native(Value::Number(number)) if !number.is_f64() => return Ok(number.as_i64()),
        JsonRef::Native(Value::Bool(value)) => return Ok(Some(i64::from(*value))),
        // A signed i64 fits in 20 ASCII bytes. Longer or alternate spellings
        // use the existing Unicode, whitespace, and digit-limit rules.
        JsonRef::Native(Value::String(text)) if text.len() <= 20 => {
            if let Ok(integer) = text.parse() {
                return Ok(Some(integer));
            }
        }
        _ => {}
    }
    Ok(value.integer_text()?.parse().ok())
}

/// Convert a journald time in microseconds, keeping historical string timestamps.
fn us_to_iso(value: Option<JsonRef<'_>>) -> OpenJson {
    let Some(value) = value else { return null() };
    if value.type_name() == "str" {
        return value.to_owned();
    }
    int_value(value)
        .ok()
        .flatten()
        .and_then(|us| iso_from_seconds(us as f64 / 1e6))
        .map_or_else(null, text)
}

fn ts_from_record(record: JsonRef<'_>) -> Result<Option<String>, Raised> {
    let Some(us) = record
        .get("__REALTIME_TIMESTAMP")
        .filter(|value| value.truthy())
    else {
        return Ok(None);
    };
    match int_value(us) {
        Ok(n) => Ok(n.and_then(|n| iso_from_seconds(n as f64 / 1e6))),
        Err(e) if e.0.starts_with("TypeError:") => Err(e),
        Err(_) => Ok(None),
    }
}

fn decode_message_bytes<'a>(items: impl IntoIterator<Item = JsonRef<'a>>) -> String {
    let bytes: Option<Vec<_>> = items
        .into_iter()
        .map(|item| match item {
            JsonRef::Native(Value::Number(n)) => u8::try_from(n.as_u64()?).ok(),
            JsonRef::Native(Value::Bool(b)) => Some(u8::from(*b)),
            JsonRef::Historical(PyValue::Int(_) | PyValue::Bool(_)) => {
                item.integer_text().ok()?.parse::<u8>().ok()
            }
            _ => None,
        })
        .collect();
    bytes.map_or_else(String::new, |bytes| py::decode_replace(&bytes))
}

/// Normalize the journal message and add the shared event metadata.
fn normalize(record: JsonRef<'_>, source: &str) -> Result<Option<OpenJson>, Raised> {
    let msg = match record.get("MESSAGE") {
        Some(JsonRef::Native(Value::Array(items))) => {
            Cow::Owned(decode_message_bytes(items.iter().map(JsonRef::Native)))
        }
        Some(JsonRef::Historical(PyValue::List(items))) => Cow::Owned(decode_message_bytes(
            items.iter().map(|item| JsonRef::Historical(item.peel())),
        )),
        Some(JsonRef::Native(Value::String(message))) => Cow::Borrowed(message.as_str()),
        Some(value @ JsonRef::Historical(PyValue::Str(_))) => value.text().unwrap_or_default(),
        Some(value) if value.truthy() => {
            return Err(Raised::new(
                "TypeError",
                &format!(
                    "expected string or bytes-like object, got '{}'",
                    value.type_name()
                ),
            ));
        }
        _ => Cow::Borrowed(""),
    };
    let Some(mut fields) = message_fields(&msg) else {
        return Ok(None);
    };
    fields.push(("ts", ts_from_record(record)?.map_or_else(null, text)));
    fields.push(("source", text(source)));
    if let Some(boot) = record.get("_BOOT_ID").filter(|value| value.truthy()) {
        fields.push(("boot_id", boot.to_owned()));
    }
    Ok(Some(OpenJson::object(fields)))
}

struct Boot {
    boot_id: OpenJson,
    is_current: bool,
    first_ts: OpenJson,
    last_ts: OpenJson,
    tail_messages: Vec<String>,
}

fn detect_unclean_boots(boots: &[Boot]) -> Vec<OpenJson> {
    boots
        .iter()
        .filter(|boot| !boot.is_current && !clean_shutdown(&boot.tail_messages.join("\n")))
        .map(|boot| {
            OpenJson::object([
                ("kind", text("unclean_boot")),
                ("boot_id", boot.boot_id.clone()),
                ("first_ts", boot.first_ts.clone()),
                ("last_ts", boot.last_ts.clone()),
                ("reason", text("no_clean_shutdown_marker")),
            ])
        })
        .collect()
}

fn run_capture(cmd: &[String], timeout: u64) -> Option<String> {
    crate::proc::run(cmd, None, Some(timeout))
        .ok()
        .map(|c| c.stdout)
}

/// `journal_read(unit, kernel, after_cursor)`: (records, last cursor); a failed run is ([], after_cursor).
fn journal_read(
    unit: Option<&str>,
    kernel: bool,
    after: Option<JsonRef<'_>>,
) -> Result<(Vec<OpenJson>, Option<OpenJson>), Raised> {
    let mut cmd: Vec<String> = ["journalctl", "-o", "json", "--no-pager"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if kernel {
        cmd.push("-k".into());
    }
    if let Some(u) = unit {
        cmd.push("-u".into());
        cmd.push(u.into());
    }
    match after.filter(|a| a.truthy()) {
        Some(a) => {
            cmd.push("--after-cursor".into());
            cmd.push(a.display());
        }
        None => {
            cmd.push("-n".into());
            cmd.push("20000".into());
        }
    }
    let Some(out) = run_capture(&cmd, 120) else {
        return Ok((vec![], after.map(JsonRef::to_owned)));
    };
    let mut rows = vec![];
    let mut cursor = after.map(JsonRef::to_owned);
    for line in py::splitlines(&out) {
        let line = py::strip(&line);
        if line.is_empty() {
            continue;
        }
        let Ok(rec) = OpenJson::parse(line) else {
            continue;
        };
        if !rec.as_ref().is_object() {
            return Err(Raised::new(
                "AttributeError",
                &format!(
                    "'{}' object has no attribute 'get'",
                    rec.as_ref().type_name()
                ),
            ));
        }
        if let Some(c) = rec.as_ref().get("__CURSOR") {
            cursor = Some(c.to_owned());
        }
        rows.push(rec);
    }
    Ok((rows, cursor))
}

fn collect_boot_summaries(tail_n: usize) -> Vec<Boot> {
    let cmd: Vec<String> = ["journalctl", "--list-boots", "-o", "json", "--no-pager"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let Some(raw) = run_capture(&cmd, 60) else {
        return vec![];
    };
    let Ok(boots) = OpenJson::parse(&raw) else {
        return vec![];
    };
    let Some(boots) = boots.as_ref().items() else {
        return vec![];
    };
    let mut out = vec![];
    for b in boots {
        let idx = b.get("index").unwrap_or(JsonRef::Native(&Value::Null));
        let bid = b.get("boot_id").map_or_else(null, JsonRef::to_owned);
        let tail = run_capture(
            &[
                "journalctl".into(),
                "-b".into(),
                idx.display(),
                "-n".into(),
                tail_n.to_string(),
                "-o".into(),
                "cat".into(),
                "--no-pager".into(),
            ],
            60,
        )
        .unwrap_or_default();
        let is_current = matches!(idx.type_name(), "int" | "float" | "bool") && !idx.truthy();
        out.push(Boot {
            boot_id: bid,
            is_current,
            first_ts: us_to_iso(b.get("first_entry")),
            last_ts: us_to_iso(b.get("last_entry")),
            tail_messages: py::splitlines(&tail),
        });
    }
    out
}

/// `load_cursors(events_dir)`: `{}` when absent or unreadable.
fn load_cursors(events_dir: &str) -> OpenJson {
    let p = bb::join(events_dir, CURSOR_FILE);
    if std::fs::metadata(&p).is_ok() {
        return OpenJson::read(&p).unwrap_or_else(|_| OpenJson::Native(json!({})));
    }
    OpenJson::Native(json!({}))
}

/// `save_cursors(events_dir, cursors)`: sorted-key indent-2 JSON, atomic, owner inherited.
fn save_cursors(events_dir: &str, cursors: &OpenJson) -> Result<(), Raised> {
    bb::makedirs_as_ancestor_owner(events_dir)?;
    let p = bb::join(events_dir, CURSOR_FILE);
    bb::write_atomic(&p, &(cursors.sorted_pretty() + "\n"))?;
    bb::inherit_dir_owner(&p, events_dir);
    Ok(())
}

/// `append_events(events_dir, events)`: grouped by month, months in sorted order.
fn append_events(events_dir: &str, events: &[OpenJson]) -> Result<(), Raised> {
    bb::makedirs_as_ancestor_owner(events_dir)?;
    let mut by_month: Vec<(String, Vec<&OpenJson>)> = vec![];
    for e in events {
        let ts = match e.as_ref().get("ts") {
            Some(v) if v.truthy() => v.display(),
            _ => "0000-00".into(),
        };
        let month: String = ts.chars().take(7).collect();
        match by_month.iter_mut().find(|(m, _)| *m == month) {
            Some((_, v)) => v.push(e),
            None => by_month.push((month, vec![e])),
        }
    }
    by_month.sort_by(|a, b| a.0.cmp(&b.0));
    for (month, evs) in by_month {
        let path = bb::join(events_dir, &format!("{month}.jsonl"));
        let mut body = String::new();
        for e in evs {
            body.push_str(&e.sorted_spaced());
            body.push('\n');
        }
        bb::append(&path, &body)?;
        bb::inherit_dir_owner(&path, events_dir);
    }
    Ok(())
}

pub const DEFAULT_SOURCES: [(Option<&str>, bool); 7] = [
    (Some("easy-vllm-blackbox-watchdog"), false),
    (Some("easy-vllm-blackbox-thermal"), false),
    (Some("easy-vllm-memwatch"), false),
    (Some("easy-vllm-blackbox-lifecycle"), false),
    (Some("easy-vllm-blackbox-collect"), false),
    (Some("earlyoom"), false),
    (None, true),
];

fn attr_err(v: JsonRef<'_>) -> Raised {
    Raised::new(
        "AttributeError",
        &format!("'{}' object has no attribute 'get'", v.type_name()),
    )
}

/// `collect(node_dir, detect_boots)`: harvest every source after its cursor; returns the new events.
fn collect(node_dir: &str, detect_boots: bool) -> Result<Vec<OpenJson>, Raised> {
    let events_dir = bb::join(node_dir, "events");
    let mut cursors = load_cursors(&events_dir);
    if !cursors.as_ref().is_object() {
        return Err(attr_err(cursors.as_ref()));
    }
    let mut found = Vec::new();
    for (unit, kernel) in DEFAULT_SOURCES {
        let key = if kernel {
            "kernel".to_string()
        } else {
            format!("unit:{}", unit.unwrap_or("None"))
        };
        let (rows, cursor) = journal_read(unit, kernel, cursors.as_ref().get(&key))?;
        for rec in &rows {
            if let Some(ev) = normalize(rec.as_ref(), &key)? {
                found.push(ev);
            }
        }
        if let Some(c) = cursor.filter(|c| c.as_ref().truthy()) {
            cursors.set(&key, c);
        }
    }
    if detect_boots {
        let mut seen = Vec::new();
        if let Some(prior) = cursors.as_ref().get("_unclean_boots") {
            let previous: Vec<_> = if let Some(items) = prior.items() {
                items.into_iter().map(JsonRef::to_owned).collect()
            } else if let Some(string) = prior.text() {
                string.chars().map(|c| text(c.to_string())).collect()
            } else {
                return Err(Raised::new(
                    "TypeError",
                    &format!("'{}' object is not iterable", prior.type_name()),
                ));
            };
            for item in previous {
                if !seen.contains(&item) {
                    seen.push(item);
                }
            }
        }
        for mut ub in detect_unclean_boots(&collect_boot_summaries(40)) {
            let bid = ub
                .as_ref()
                .get("boot_id")
                .map_or_else(null, JsonRef::to_owned);
            if seen.contains(&bid) {
                continue;
            }
            seen.push(bid);
            ub.set("source", text("boot_scan"));
            let lt = ub
                .as_ref()
                .get("last_ts")
                .map_or_else(null, JsonRef::to_owned);
            ub.set("ts", lt);
            found.push(ub);
        }
        // `sorted(seen)`: boot ids are strings (journald); mixed types would make Python raise
        let mut texts = Vec::new();
        for value in seen {
            let key = match value.as_ref() {
                JsonRef::Native(Value::String(text)) => text.chars().map(u32::from).collect(),
                JsonRef::Historical(PyValue::Str(text)) => text.code_points().to_vec(),
                _ if texts.is_empty() => Vec::new(),
                _ => {
                    return Err(Raised::new(
                        "TypeError",
                        "'<' not supported between instances",
                    ))
                }
            };
            texts.push((key, value));
        }
        texts.sort_by(|a, b| a.0.cmp(&b.0));
        cursors.set(
            "_unclean_boots",
            OpenJson::array(texts.into_iter().map(|(_, value)| value)),
        );
    }
    if !found.is_empty() {
        append_events(&events_dir, &found)?;
    }
    save_cursors(&events_dir, &cursors)?;
    Ok(found)
}

fn boot(id: &str, cur: bool, first: PyValue, last: PyValue, tail: &[&str]) -> Boot {
    Boot {
        boot_id: text(id),
        is_current: cur,
        first_ts: JsonRef::Historical(&first).to_owned(),
        last_ts: JsonRef::Historical(&last).to_owned(),
        tail_messages: tail.iter().map(|s| s.to_string()).collect(),
    }
}

fn self_test() -> i32 {
    let mut checks: Vec<(String, bool)> = vec![];
    let mut c = |n: &str, b: bool| checks.push((n.to_string(), b));
    let parse_message = |message: &str| message_fields(message).map(OpenJson::object);
    let gs = |e: &Option<OpenJson>, k: &str| -> Option<String> {
        e.as_ref()?.as_ref().get(k)?.text().map(Cow::into_owned)
    };
    let gi = |e: &Option<OpenJson>, k: &str| -> Option<i64> {
        let value = e.as_ref()?.as_ref().get(k)?;
        (value.type_name() == "int")
            .then(|| int_value(value).ok().flatten())
            .flatten()
    };
    let kind_of = |m: &str| gs(&parse_message(m), "kind");
    let is = |e: &Option<OpenJson>, k: &str, v: &str| gs(e, k).as_deref() == Some(v);

    let e = parse_message("[mem-watchdog] TRIP MemAvailable=10186MiB < 10240MiB → docker kill 249d24630725 2026-07-22T08:48:59Z");
    c(
        "레거시 TRIP 파싱",
        is(&e, "kind", "watchdog_trip")
            && gi(&e, "mem_avail_mib") == Some(10186)
            && is(&e, "target", "249d24630725")
            && is(&e, "rule", "absolute"),
    );
    let e = parse_message("[bb-watchdog] TRIP mem=37000MiB rate=6241MiB/s streak=3 → docker kill abc123 def456 2026-07-31T00:00:00Z");
    c(
        "ETA TRIP 파싱(rate·streak 보존)",
        is(&e, "kind", "watchdog_trip")
            && is(&e, "rule", "eta")
            && gi(&e, "rate_mib_s") == Some(6241)
            && gi(&e, "streak") == Some(3)
            && is(&e, "target", "abc123 def456"),
    );
    let e = parse_message(
        "[bb-watchdog] TRIP-ARM mem=40000MiB rate=6000MiB/s (디바운스 1/3) 2026-07-31T00:00:00Z",
    );
    c(
        "TRIP-ARM(디바운스 진행) 파싱",
        is(&e, "kind", "watchdog_trip_arm"),
    );
    c(
        "TRIP-nomatch 파싱",
        kind_of("[bb-watchdog] TRIP-nomatch mem=5000MiB rate=10MiB/s (filter='@vllm' 매칭 0)")
            .as_deref()
            == Some("watchdog_trip_nomatch"),
    );
    c(
        "kill-ack 파싱",
        kind_of("[mem-watchdog] 249d24630725").as_deref() == Some("watchdog_kill_ack"),
    );
    c(
        "start 파싱",
        kind_of("[bb-watchdog] start filter='@vllm' interval=1s").as_deref()
            == Some("watchdog_start"),
    );
    let e = parse_message("[mem-watchdog] TRIP MemAvailable=9000MiB < 10240MiB → target_kind=pgid pgid=4242 starttime=123456 SIGTERM→2s→SIGKILL 2026-09-23T00:00:00Z");
    c(
        "pgid TRIP 파싱(target_kind=pgid · docker_kill 아님)",
        is(&e, "kind", "watchdog_trip")
            && is(&e, "target_kind", "pgid")
            && gi(&e, "pgid") == Some(4242)
            && gi(&e, "starttime") == Some(123456)
            && is(&e, "action", "pgid_term_kill"),
    );
    let e = parse_message("[mem-watchdog] TRIP MemAvailable=10186MiB < 10240MiB → docker kill 249d24630725 2026-07-22T08:48:59Z");
    c(
        "컨테이너 TRIP 은 target_kind=container",
        is(&e, "target_kind", "container"),
    );
    let e = parse_message("[mem-watchdog] start filter='pgid:4242' target_kind=pgid pgid=4242 starttime=1 threshold=10240MiB");
    c(
        "pgid start 파싱 target_kind=pgid",
        is(&e, "kind", "watchdog_start") && is(&e, "target_kind", "pgid"),
    );
    let e = parse_message("[tp-watchdog] TRIP rule=gpu_pwr_sustained gpu=90W soc=47C buckets=60/0 streak=0 → docker kill cafe1234 2026-08-23T09:24:36Z");
    c(
        "열·전력 TRIP 파싱(축·버킷 보존)",
        is(&e, "kind", "thermal_trip")
            && is(&e, "rule", "gpu_pwr_sustained")
            && gi(&e, "gpu_pwr_w") == Some(90)
            && gi(&e, "soc_temp_c") == Some(47)
            && gi(&e, "gpu_bucket") == Some(60)
            && is(&e, "target", "cafe1234")
            && is(&e, "action", "docker_kill"),
    );
    let e = parse_message("[tp-watchdog] TRIP rule=soc_hard_ceiling gpu=45W soc=97C buckets=0/12 streak=3 → docker kill a1b2c3 d4e5f6 2026-08-23T09:24:36Z");
    c(
        "열·전력 TRIP: SoC 즉시계층 규칙 라벨·다중 타깃",
        is(&e, "rule", "soc_hard_ceiling")
            && gi(&e, "soc_hard_streak") == Some(3)
            && is(&e, "target", "a1b2c3 d4e5f6"),
    );
    let e = parse_message("[tp-watchdog] TRIP rule=gpu_pwr_sustained gpu=90W soc=naC buckets=60/0 streak=0 → docker kill z9 2026-08-23T09:24:36Z");
    c(
        "열·전력 TRIP: 부재(na)는 None(0 으로 접지 않는다)",
        e.as_ref()
            .is_some_and(|d| d.as_ref().get("soc_temp_c").is_some_and(JsonRef::is_null))
            && gi(&e, "gpu_pwr_w") == Some(90),
    );
    let e = parse_message("[tp-watchdog] TRIP-DRYRUN rule=gpu_pwr_sustained gpu=90W soc=47C buckets=60/0 streak=0 → 실무장이었으면 docker kill cafe1234 2026-08-23T09:24:36Z");
    c(
        "열·전력 dry-run 은 별도 kind(하류 오독 방지)",
        is(&e, "kind", "thermal_trip_dryrun") && is(&e, "action", "none"),
    );
    c(
        "★dry-run 이 실무장 kind 로 새지 않는다",
        kind_of("[tp-watchdog] TRIP-DRYRUN rule=gpu_pwr_sustained gpu=90W soc=47C buckets=60/0 streak=0 → 실무장이었으면 docker kill x 2026-08-23T09:24:36Z").as_deref()
            != Some("thermal_trip"),
    );
    c(
        "열·전력 TRIP-nomatch 파싱",
        kind_of("[tp-watchdog] TRIP-nomatch rule=gpu_pwr_sustained gpu=90W soc=47C (filter='@vllm' 매칭 0) 2026-08-23T09:24:36Z").as_deref()
            == Some("thermal_trip_nomatch"),
    );
    let e = parse_message("[tp-watchdog] GPU-STALE 수집기 꼬리가 37s 뒤짐(>10s) — 전력 축 동결. 수집기 확인: systemctl status easy-vllm-blackbox-collect 2026-08-23T09:24:36Z");
    c(
        "전력 축 동결(stale) 파싱 — 조용한 무장해제를 사후에 본다",
        is(&e, "kind", "thermal_gpu_stale")
            && gi(&e, "lag_s") == Some(37)
            && is(&e, "axis", "frozen"),
    );
    c(
        "stale 해제 파싱",
        kind_of("[tp-watchdog] GPU-STALE 해제 — 전력 축 재개 2026-08-23T09:24:36Z").as_deref()
            == Some("thermal_gpu_stale_clear"),
    );
    let e = parse_message("[tp-watchdog] start mode=armed filter='@vllm' interval=1s params=/etc/easy-vllm/thermal_params.env node=/x/y");
    c(
        "열·전력 워치독 start 파싱(mode 보존)",
        is(&e, "kind", "thermal_watchdog_start")
            && is(&e, "mode", "armed")
            && is(&e, "filter", "@vllm"),
    );
    c(
        "열·전력 kill-ack 파싱(축별로 갈린다)",
        kind_of("[tp-watchdog] cafe1234deadbeef").as_deref() == Some("thermal_kill_ack"),
    );
    c(
        "RAM 축 kill-ack 은 여전히 RAM kind(축 혼선 없음)",
        kind_of("[bb-watchdog] cafe1234deadbeef").as_deref() == Some("watchdog_kill_ack"),
    );
    c(
        "★열·전력 유닛이 수집 소스에 배선됨(배선 실증)",
        DEFAULT_SOURCES.contains(&(Some("easy-vllm-blackbox-thermal"), false)),
    );
    let e = parse_message("[liveness] TRIP 엔진교착: running=1 reachable=1 progress 정체 600s(>=600) → docker kill mn-x 2026-07-31T00:00:00Z");
    c(
        "liveness TRIP 파싱",
        is(&e, "kind", "liveness_trip")
            && gi(&e, "stalled_s") == Some(600)
            && is(&e, "target", "mn-x"),
    );
    let e = parse_message("earlyoom[123]: sending SIGTERM to process 4567 uid 0 \"VLLM::EngineCore\": badness 100, VmRSS 90000 MiB");
    c(
        "earlyoom 파싱",
        is(&e, "kind", "earlyoom_kill")
            && gi(&e, "pid") == Some(4567)
            && is(&e, "process", "VLLM::EngineCore"),
    );
    let e = parse_message(
        "Out of memory: Killed process 8901 (python3) total-vm:100000kB, anon-rss:50000kB",
    );
    c(
        "커널 OOM 파싱",
        is(&e, "kind", "kernel_oom_kill") && gi(&e, "pid") == Some(8901),
    );
    c(
        "무관 라인 -> None",
        parse_message("Started something.service").is_none(),
    );
    c("빈 입력 -> None", parse_message("").is_none());

    let boots = [
        boot(
            "b1",
            false,
            PyValue::int(1),
            PyValue::int(2),
            &["foo", "systemd-shutdown[1]: Powering off.", "bar"],
        ),
        boot(
            "b2",
            false,
            PyValue::int(3),
            PyValue::int(4),
            &[
                "[mem-watchdog] HB MemAvailable=24000MiB",
                "kernel: something",
            ],
        ),
        boot(
            "b3",
            true,
            PyValue::int(5),
            PyValue::int(6),
            &["still running"],
        ),
    ];
    let ub = detect_unclean_boots(&boots);
    let has = |id: &str| {
        ub.iter()
            .any(|x| x.as_ref().get("boot_id").and_then(JsonRef::text).as_deref() == Some(id))
    };
    c("정상 종료 부팅은 제외", !has("b1"));
    c("종료 흔적 없는 부팅 = 부정클린", has("b2"));
    c("현재 부팅은 판정 제외", !has("b3"));
    c(
        "'Reached target Reboot' 도 정상으로 인정",
        detect_unclean_boots(&[boot(
            "b4",
            false,
            PyValue::None,
            PyValue::None,
            &["Reached target Reboot."],
        )])
        .is_empty(),
    );
    c(
        "epoch 0 -> 1970-01-01T00:00:00Z",
        us_to_iso(Some(JsonRef::Native(&json!(0))))
            .as_ref()
            .text()
            .as_deref()
            == Some("1970-01-01T00:00:00Z"),
    );
    let probe: i64 = 1785464193;
    let back = match us_to_iso(Some(JsonRef::Native(&json!(probe * 1_000_000))))
        .as_ref()
        .text()
    {
        Some(s) => crate::pytime::strptime(&s, "%Y-%m-%dT%H:%M:%SZ").map(|d| d.epoch()),
        _ => None,
    };
    c("정수 μs 변환 왕복 일치", back == Some(probe));
    c(
        "문자열은 그대로 통과",
        us_to_iso(Some(JsonRef::Native(&json!("2026-07-31T00:00:00Z"))))
            .as_ref()
            .text()
            .as_deref()
            == Some("2026-07-31T00:00:00Z"),
    );
    c("None 은 None", us_to_iso(None).as_ref().is_null());
    let ub_int = detect_unclean_boots(&[boot(
        "b5",
        false,
        PyValue::None,
        us_to_iso(Some(JsonRef::Native(&json!(1785464193000000i64)))).into_legacy(),
        &["nothing clean here"],
    )]);
    c(
        "부정클린 이벤트의 ts 가 문자열",
        !ub_int.is_empty()
            && ub_int[0]
                .as_ref()
                .get("last_ts")
                .and_then(JsonRef::text)
                .is_some(),
    );

    let td = bb::TempDir::new();
    let nd = bb::join(td.path(), "spark-x");
    let ed = bb::join(&nd, "events");
    let rec = py::dict(vec![
        (
            "MESSAGE",
            py::s("[bb-watchdog] TRIP mem=5000MiB rate=2000MiB/s streak=3 → docker kill zz 2026-07-31T00:00:00Z"),
        ),
        ("__REALTIME_TIMESTAMP", py::s("1785464193000000")),
        ("_BOOT_ID", py::s("bootA")),
        ("__CURSOR", py::s("s=1;i=2")),
    ]);
    let ev = normalize(JsonRef::Historical(&rec), "unit:test").unwrap_or(None);
    c(
        "정규화: ts UTC 변환",
        gs(&ev, "ts").is_some_and(|t| t.ends_with('Z') && t.starts_with("2026-")),
    );
    c("정규화: boot_id 보존", is(&ev, "boot_id", "bootA"));
    c("정규화: source 부착", is(&ev, "source", "unit:test"));
    let rec_bytes = py::dict(vec![
        (
            "MESSAGE",
            PyValue::List(
                b"Out of memory: Killed process 1 (x)"
                    .iter()
                    .map(|b| PyValue::int(*b as i64))
                    .collect(),
            ),
        ),
        ("__REALTIME_TIMESTAMP", py::s("1785464193000000")),
    ]);
    let nb = normalize(JsonRef::Historical(&rec_bytes), "k").unwrap_or(None);
    c("MESSAGE 바이트열 처리", is(&nb, "kind", "kernel_oom_kill"));
    if let Some(ev) = &ev {
        let _ = append_events(&ed, std::slice::from_ref(ev));
        let _ = append_events(&ed, std::slice::from_ref(ev));
    }
    let n = std::fs::read_to_string(bb::join(&ed, "2026-07.jsonl"))
        .map(|t| py::strip(&t).split('\n').count())
        .unwrap_or(0);
    c("append 는 월별 파일에 누적", n == 2);
    let _ = save_cursors(&ed, &OpenJson::Native(json!({"unit:test":"s=1;i=2"})));
    c(
        "커서 저장/복원",
        load_cursors(&ed)
            .as_ref()
            .get("unit:test")
            .and_then(JsonRef::text)
            .as_deref()
            == Some("s=1;i=2"),
    );
    c(
        "커서 파일 부재 시 빈 dict",
        load_cursors(&bb::join(td.path(), "nope")) == OpenJson::Native(json!({})),
    );
    drop(td);

    let ok = bb::print_checks(&checks);
    println!(
        "self-test: {} ({} 케이스)",
        if ok { "PASS" } else { "FAIL" },
        checks.len()
    );
    if ok {
        0
    } else {
        2
    }
}

static ARGS: [Arg; 4] = [
    HELP,
    store(&["--node-dir"]),
    flag(&["--no-boot-scan"]),
    flag(&["--self-test"]),
];

pub static SPEC: Spec = Spec {
    prog: "blackbox_events.sh",
    usage: include_str!("../help/blackbox_events.usage"),
    help: include_str!("../help/blackbox_events.help"),
    args: &ARGS,
    subs: None,
};

fn run(a: &argp::Parsed) -> R<i32> {
    if a.flag(3) {
        return Ok(self_test());
    }
    let Some(nd) = a.text(1).filter(|s| !s.is_empty()) else {
        return Err(bb::ap_error(&SPEC, "--node-dir 가 필요합니다"));
    };
    let found = collect(nd, !a.flag(2)).map_err(Fail::Raise)?;
    let mut by_kind: Vec<(String, i64)> = vec![];
    for e in &found {
        let k = e
            .as_ref()
            .get("kind")
            .map(JsonRef::display)
            .unwrap_or_default();
        match by_kind.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1 += 1,
            None => by_kind.push((k, 1)),
        }
    }
    by_kind.sort();
    println!("[events] 신규 {}건 -> {}/events", found.len(), nd);
    for (k, v) in by_kind {
        println!("           {} {}", bb::ljust(&k, 24), v);
    }
    Ok(0)
}

pub fn main(argv: &[String]) -> i32 {
    match argp::parse(&SPEC, argv) {
        Outcome::Exit(c) => c,
        Outcome::Ok(a) => bb::finish(run(&a)),
    }
}
