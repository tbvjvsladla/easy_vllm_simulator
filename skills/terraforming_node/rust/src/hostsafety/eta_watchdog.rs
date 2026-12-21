//! `blackbox_watchdog mem` — the ETA reflex of the node blackbox (successor of the absolute-threshold `mem_watchdog`):
//! the threshold is the time left until `MemAvailable` reaches zero, not a fixed amount.
//!
//! The verdict (integer arithmetic over the constants `blackbox_eta --emit-params` wrote to `eta_params.env`):
//!
//! ```text
//! TRIP_NOW  <=>  mem <= hard_floor                                          the last absolute floor
//!            ||  ( rate >= min_rate && mem <= arm_ceiling
//!                  && ( max_rate > 0 && rate >= max_rate ? mem <= abs_band     dual rule
//!                                                        : mem * 1000 <= rate * runway_ms ) )
//! kill      <=>  TRIP_NOW on `debounce_n` consecutive polls
//! ```
//!
//! * The arm ceiling is the **declared floor** of a serving (`serve_budget.env`, written by `blackbox_session
//!   declare-budget`): a model load's drop is bounded by the checkpoint size, so the extrapolated ETA is only armed below
//!   the declared floor minus a margin. No declaration means no ceiling (the plain rule). The declaration file is
//!   parsed field by field, never executed; a declaration that is rejected, expired or incomplete restores the plain rule.
//! * Above the fastest rate the ETA inequality is always true (a constant, not a verdict): the dual rule judges that
//!   band by the absolute remainder instead. A missing `max_rate` (0) switches the dual rule off, which is the stricter
//!   direction.
//! * `--dry-run` (or `BB_DRY_RUN=1`) judges and records what an armed instance would have killed, and kills nothing;
//!   every event carries its `mode`.
//! * Targets are selected by [`super::target::bb_target_match`]; stop with `kill <pid>` (TERM), never by process name.
//! * A trip kills the model it is attributed to, not every target (plan_26120919 B1): [`super::attribution`] applies the
//!   memory rule over the per-model shares (`<node_dir>/serve_shares/`). When it cannot decide, every target is killed
//!   and the event says `attribution=unresolved` with the reason; the `hard_floor` rule does not attribute
//!   (`not_applied`). The kill acknowledgement carries `kill_reason=memory_kill`.
//!
//! The log lines (`[bb-watchdog] TRIP …`) keep their text: `blackbox_events` parses them.
use super::attribution::{self as att, Attribution, Decision};
use super::{clock, daemon, target};
use std::path::Path;

const P: &str = "[bb-watchdog]";
const SRC: &str = "mem_watchdog_eta";
/// No declaration: the ceiling that never excludes a reading (the plain rule).
pub const NO_CEILING: i64 = 999_999_999;

/// The constants of the verdict. The fallback values are the conservative ones used when the parameter file is absent:
/// a missing file must never loosen the rule (`max_rate` 0 = dual rule off).
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub hard_floor_mib: i64,
    pub runway_ms: i64,
    pub debounce_n: i64,
    pub min_rate_mib_s: i64,
    pub max_rate_mib_s: i64,
    /// Smoothing window of the fall rate in seconds (1 = the plain one-poll difference).
    pub rate_window_s: i64,
    /// A configured hold rate: replaces the derived `max_rate_mib_s` while the dual rule is on (`None` = keep derived).
    pub hold_rate_mib_s: Option<i64>,
    /// The dual rule's band: the node floor `blackbox_eta --emit-params` wrote from the manifest (`BB_ABS_BAND_MIB`,
    /// plan_26120817 D12). It has no built-in value: `None` switches the dual rule off (the stricter direction).
    pub abs_band_mib: Option<i64>,
    /// `None` = the parameter file did not give it; a declaration is then not interpreted.
    pub decl_margin_mib: Option<i64>,
    pub decl_min_ceiling_mib: Option<i64>,
    pub expiring_s: i64,
}

impl Params {
    pub fn fallback() -> Params {
        Params {
            hard_floor_mib: 5120,
            runway_ms: 8000,
            debounce_n: 3,
            min_rate_mib_s: 1,
            max_rate_mib_s: 0,
            rate_window_s: 1,
            hold_rate_mib_s: None,
            abs_band_mib: None,
            decl_margin_mib: None,
            decl_min_ceiling_mib: None,
            expiring_s: 900,
        }
    }

    /// The fallback overridden by the settings of a parameter file and, for the declaration constants, by the environment
    /// where the file is silent. Returns the parameters and the keys whose value was not a number (kept at the fallback).
    pub fn load(
        settings: &[(String, String)],
        env: &dyn Fn(&str) -> Option<String>,
    ) -> (Params, Vec<String>) {
        let mut p = Params::fallback();
        let mut bad = Vec::new();
        let mut num = |key: &str, slot: &mut i64| {
            if let Some(v) = daemon::setting(settings, key) {
                match daemon::whole_part(v) {
                    Some(n) => *slot = n,
                    None => bad.push(key.to_string()),
                }
            }
        };
        num("BB_HARD_FLOOR_MIB", &mut p.hard_floor_mib);
        num("BB_RUNWAY_MS", &mut p.runway_ms);
        num("BB_DEBOUNCE_N", &mut p.debounce_n);
        num("BB_MIN_RATE_MIB_S", &mut p.min_rate_mib_s);
        num("BB_MAX_RATE_MIB_S", &mut p.max_rate_mib_s);
        num("BB_RATE_WINDOW_S", &mut p.rate_window_s);
        p.rate_window_s = p.rate_window_s.max(1);
        let mut hold = 0;
        num("BB_HOLD_RATE_MIB_S", &mut hold);
        p.hold_rate_mib_s = (hold > 0).then_some(hold);
        if let Some(v) = daemon::setting(settings, "BB_ABS_BAND_MIB") {
            match daemon::whole_part(v) {
                Some(n) => p.abs_band_mib = Some(n),
                None => bad.push("BB_ABS_BAND_MIB".to_string()),
            }
        }
        // A ceiling without a band cannot be judged by the dual rule: switch it off (the plain rule kills more).
        // (announced by `main_with` as BAND-ABSENT; never filled in with a number).
        if p.abs_band_mib.is_none() {
            p.max_rate_mib_s = 0;
        }
        // A configured hold rate replaces the derived one only while the dual rule is on (never switches it on).
        if let (Some(h), true) = (p.hold_rate_mib_s, p.max_rate_mib_s > 0) {
            p.max_rate_mib_s = h;
        }
        let from = |key: &str| {
            daemon::setting(settings, key)
                .map(str::to_string)
                .or_else(|| env(key))
                .and_then(|v| daemon::whole_part(&v))
        };
        p.decl_margin_mib = from("BB_DECL_MARGIN_MIB");
        p.decl_min_ceiling_mib = from("BB_DECL_MIN_CEILING_MIB");
        let notify = from("BB_AGENT_NOTIFY_S").unwrap_or(900);
        p.expiring_s = env("BB_DECL_EXPIRING_S")
            .and_then(|v| daemon::whole_part(&v))
            .unwrap_or(notify);
        (p, bad)
    }
}

/// The pure verdict of one poll: (trip now, the rule that decided). `rate` is positive when memory falls.
pub fn trip_now(p: &Params, ceiling: i64, mem: i64, rate: i64) -> (bool, &'static str) {
    if mem <= p.hard_floor_mib {
        return (true, "hard_floor");
    }
    if rate < p.min_rate_mib_s {
        return (false, "min_rate");
    }
    if mem > ceiling {
        return (false, "arm_ceiling");
    }
    if let (true, Some(band)) = (p.max_rate_mib_s > 0 && rate >= p.max_rate_mib_s, p.abs_band_mib) {
        return (mem <= band, "abs_band");
    }
    (mem * 1000 <= rate * p.runway_ms, "eta")
}

/// One field of the declaration file: the value of the first line `key = value` whose value is 1..64 of `[A-Za-z0-9._-]`.
pub fn decl_field(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let Some(rest) = line.trim_start().strip_prefix(key) else {
            continue;
        };
        let Some(v) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let v = v.trim();
        if (1..=64).contains(&v.len())
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
        {
            return Some(v.to_string());
        }
    }
    None
}

/// What one evaluation of the declaration yields.
#[derive(Clone, Debug, PartialEq)]
pub struct DeclView {
    pub state: &'static str,
    pub ceiling: i64,
    pub reason: String,
    /// The extra JSON fragment of the transition event (`,"floor_mib":…`).
    pub extra: String,
}

/// Evaluates the declaration file at `path` as of `now` (epoch seconds). Every failure restores the plain rule.
pub fn evaluate_decl(p: &Params, path: &str, now: i64) -> DeclView {
    let plain = |state: &'static str, reason: String| DeclView {
        state,
        ceiling: NO_CEILING,
        reason,
        extra: String::new(),
    };
    let (Some(margin), Some(min_ceiling)) = (p.decl_margin_mib, p.decl_min_ceiling_mib) else {
        return plain("params_missing", String::new());
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return plain("none", String::new());
    };
    let num = |k: &str| {
        decl_field(&text, k)
            .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|v| v.parse::<i64>().ok())
    };
    let (Some(floor), Some(exp)) = (num("floor_mib"), num("expires_epoch")) else {
        return plain("rejected", "floor_mib/expires_epoch 파싱 실패".into());
    };
    if exp <= now {
        return plain("expired", format!("만료(expires_epoch={exp} <= now={now})"));
    }
    let ceiling = floor - margin;
    if ceiling < min_ceiling {
        return plain(
            "rejected",
            format!("arm 상한 {ceiling}MiB < 최소 {min_ceiling}MiB — 선언이 게이트를 실명시킨다"),
        );
    }
    let remaining = exp - now;
    let label = decl_field(&text, "label").unwrap_or_default();
    // `arm_ceiling_mib` is already a base field of the event; repeating it would give parsers two values.
    let extra = format!(",\"floor_mib\":{floor},\"expires_epoch\":{exp},\"remaining_s\":{remaining},\"label\":\"{label}\"");
    if remaining <= p.expiring_s {
        let reason = format!(
            "만료 임박(잔여 {remaining}s <= {}s) — 갱신: blackbox_session.sh renew-budget",
            p.expiring_s
        );
        return DeclView {
            state: "expiring",
            ceiling,
            reason,
            extra,
        };
    }
    DeclView {
        state: "honored",
        ceiling,
        reason: String::new(),
        extra,
    }
}

#[derive(Clone, Debug)]
pub struct Cfg {
    pub filter: String,
    pub interval_s: u64,
    pub dry_run: bool,
    pub hb_sec: i64,
    pub params_path: String,
    pub events: String,
    pub decl_path: String,
    pub docker: String,
}

impl Cfg {
    pub fn mode(&self) -> &'static str {
        if self.dry_run {
            "dry-run"
        } else {
            "armed"
        }
    }
}

/// The state the loop carries between polls.
pub struct Watch {
    pub cfg: Cfg,
    pub params: Params,
    pub params_src: String,
    pub ceiling: i64,
    pub decl_state: String,
}

impl Watch {
    fn event(&self, kind: &str, fragment: &str) {
        daemon::emit_event(&self.cfg.events, SRC, self.cfg.mode(), kind, fragment);
    }

    /// Re-evaluates the declaration; only a change of state is logged and recorded.
    pub fn refresh_decl(&mut self, now: i64) {
        let v = evaluate_decl(&self.params, &self.cfg.decl_path, now);
        self.ceiling = v.ceiling;
        if v.state == self.decl_state {
            return;
        }
        if v.state == "params_missing" {
            println!(
                "{P} DECL params_missing — BB_DECL_MARGIN_MIB/BB_DECL_MIN_CEILING_MIB 가 {} 에 없다. 선언을 해석하지 않는다(상한 무한대=옛 규칙). 절대층은 그대로 무장. 고치는 법: blackbox_eta.sh --emit-params 로 {} 를 재생성하고 데몬을 재시작하라. {}",
                self.params_src,
                self.cfg.params_path,
                daemon::ts()
            );
            self.event(
                "budget_params_missing",
                &format!(
                    "\"params_src\":\"{}\"",
                    daemon::json_escape(&self.params_src)
                ),
            );
        } else {
            let paren = if v.reason.is_empty() {
                String::new()
            } else {
                format!("({}) ", v.reason)
            };
            println!(
                "{P} DECL {} {paren}상한={}MiB file={} {}",
                v.state,
                v.ceiling,
                self.cfg.decl_path,
                daemon::ts()
            );
            let reason = if v.reason.is_empty() {
                String::new()
            } else {
                format!(",\"reason\":\"{}\"", daemon::json_escape(&v.reason))
            };
            self.event(
                &format!("budget_{}", v.state),
                &format!("\"arm_ceiling_mib\":{}{reason}{}", v.ceiling, v.extra),
            );
        }
        self.decl_state = v.state.to_string();
    }

    /// The attribution of a trip by `rule` over `targets` (plan_26120919 B1). `hard_floor` is not attributed; the others
    /// apply the memory rule to the live shares of the node directory the declaration lives in.
    pub fn decide(
        &self,
        rule: &str,
        targets: &[daemon::Target],
        now: i64,
        usage: &mut dyn FnMut(&daemon::Target) -> Result<att::Reading<i64>, String>,
    ) -> Decision {
        let node_dir = att::node_dir_of_decl(&self.cfg.decl_path);
        let (shares, problems) = crate::serve_shares::read_live(&node_dir, now);
        if rule == "hard_floor" && targets.len() > 1 {
            return Decision::all(
                targets,
                Attribution::NotApplied,
                att::MEMORY_RULE_ID,
                "hard_floor — 마지막 절대 바닥: 귀속 없이 전부".into(),
                Vec::new(),
                &shares,
            );
        }
        att::attribute_memory(targets, &shares, &problems, usage)
    }

    /// What a trip does. Returns 0 killed · 1 dry-run (nothing killed) · 2 no target matched.
    pub fn fire(
        &self,
        mem: i64,
        rate: i64,
        rule: &str,
        streak: i64,
        decision: &Decision,
        kill: &mut dyn FnMut(&[String]) -> (i32, String),
    ) -> i32 {
        let ids = &decision.kill;
        let list = ids.join(" ");
        let frag = decision.fragment();
        if !ids.is_empty() && decision.attribution != Attribution::Resolved && decision.attribution != Attribution::SingleTarget {
            println!(
                "{P} ATTRIBUTION-{} rule={} — 전부 사살: {} {}",
                decision.attribution.as_str().to_uppercase(),
                decision.rule_id,
                decision.reason,
                daemon::ts()
            );
        }
        if self.cfg.dry_run {
            let shown = if list.is_empty() {
                "<매칭 0>".to_string()
            } else {
                list.clone()
            };
            println!("{P} TRIP-DRYRUN mem={mem}MiB rate={rate}MiB/s rule={rule} streak={streak} → 실무장이었으면 docker kill {shown} {}", daemon::ts());
            self.event(
                "watchdog_trip_dryrun",
                &format!("\"mem_avail_mib\":{mem},\"rate_mib_s\":{rate},\"streak\":{streak},\"rule\":\"{rule}\",\"would_kill_targets\":\"{list}\",\"action\":\"none\"{frag}"),
            );
            return 1;
        }
        if ids.is_empty() {
            println!("{P} TRIP-nomatch mem={mem}MiB rate={rate}MiB/s rule={rule} (filter='{}' 매칭 0) {}", self.cfg.filter, daemon::ts());
            self.event(
                "watchdog_trip_nomatch",
                &format!("\"mem_avail_mib\":{mem},\"rate_mib_s\":{rate},\"rule\":\"{rule}\""),
            );
            return 2;
        }
        println!("{P} TRIP mem={mem}MiB rate={rate}MiB/s rule={rule} streak={streak} → docker kill {list} {}", daemon::ts());
        self.event(
            "watchdog_trip",
            &format!("\"mem_avail_mib\":{mem},\"rate_mib_s\":{rate},\"streak\":{streak},\"rule\":\"{rule}\",\"targets\":\"{list}\",\"action\":\"docker_kill\"{frag}"),
        );
        // The verdict of the side effect decides which event is written: a kill that failed must not be recorded as done.
        let (rc, out) = kill(ids);
        for l in out.trim_end_matches('\n').split('\n') {
            println!("{P} {l}");
        }
        if rc == 0 {
            self.event(
                "watchdog_kill_ack",
                &format!("\"targets\":\"{list}\",\"kill_reason\":\"memory_kill\"{frag}"),
            );
        } else {
            println!(
                "{P} KILL-FAILED rc={rc} targets={list} — 방어가 성립하지 않았다 {}",
                daemon::ts()
            );
            self.event(
                "watchdog_kill_failed",
                &format!("\"targets\":\"{list}\",\"rc\":{rc}{frag}"),
            );
        }
        0
    }
}

/// The debounce over a list of polls `(mem, rate)`: whether `debounce_n` consecutive polls tripped.
pub fn sequence_fires(p: &Params, ceiling: i64, polls: &[(i64, i64)]) -> bool {
    let mut streak = 0;
    let mut fired = false;
    for (mem, rate) in polls {
        if trip_now(p, ceiling, *mem, *rate).0 {
            streak += 1;
            if streak >= p.debounce_n {
                fired = true;
            }
        } else {
            streak = 0;
        }
    }
    fired
}

fn mem_available_mib() -> Result<i64, String> {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let raw = text
        .lines()
        .find_map(|l| l.strip_prefix("MemAvailable:"))
        .map(|r| r.split_whitespace().next().unwrap_or("").to_string())
        .unwrap_or_default();
    raw.parse::<i64>().map(|kb| kb / 1024).map_err(|_| raw)
}

/// The fall rate (MiB/s, positive = falling) over the last `window_s` seconds: the readings are kept in `hist` (newest
/// last) and the rate counts only while every step inside the window falls (strictly monotone); otherwise 0. A window of
/// 1 is the one-poll difference. Until the window is full the rate is the plain one-poll difference's safe side: 0.
pub fn smoothed_rate(hist: &mut Vec<i64>, mem: i64, window_s: i64, interval: i64) -> i64 {
    let polls = (window_s / interval.max(1)).max(1) as usize;
    hist.push(mem);
    if hist.len() > polls + 1 {
        hist.remove(0);
    }
    if hist.len() < 2 {
        return 0;
    }
    if polls == 1 {
        return (hist[hist.len() - 2] - mem) / interval.max(1);
    }
    if hist.len() < polls + 1 || hist.windows(2).any(|w| w[1] >= w[0]) {
        return 0;
    }
    (hist[0] - mem) / (polls as i64 * interval.max(1))
}

/// The daemon loop; returns the exit code (128 + signum on a stop signal).
fn run_loop(w: &mut Watch) -> i32 {
    let mut highrate_ep = false;
    let mut hist: Vec<i64> = Vec::new();
    let mut streak: i64 = 0;
    let mut last_hb: i64 = 0;
    let mut min_since_hb = i64::MAX;
    let interval = w.cfg.interval_s.max(1) as i64;
    loop {
        if let Some((code, _)) = daemon::stop_requested() {
            return code;
        }
        w.refresh_decl(clock::epoch_secs() as i64);
        // A read that fails is "cannot judge", not "memory 0" and not "safe": the poll is skipped and the failure recorded.
        let mem = match mem_available_mib() {
            Ok(m) => m,
            Err(raw) => {
                println!("{P} READ-FAIL /proc/meminfo MemAvailable 판독 실패(raw=[{raw}]) — 이 폴은 판정하지 않는다 {}", daemon::ts());
                w.event(
                    "watchdog_read_fail",
                    "\"source\":\"/proc/meminfo\",\"field\":\"MemAvailable\"",
                );
                daemon::sleep_secs(w.cfg.interval_s as f64);
                continue;
            }
        };
        let rate = smoothed_rate(&mut hist, mem, w.params.rate_window_s, interval);
        min_since_hb = min_since_hb.min(mem);
        let now = clock::epoch_secs() as i64;
        if w.cfg.hb_sec > 0 && now - last_hb >= w.cfg.hb_sec {
            println!(
                "{P} HB[{}] MemAvailable={mem}MiB min={min_since_hb}MiB rate={rate}MiB/s streak={streak} decl={}/{}MiB {}",
                w.cfg.mode(),
                w.decl_state,
                w.ceiling,
                daemon::ts()
            );
            last_hb = now;
            min_since_hb = mem;
        }
        let p = &w.params;
        // The dual rule holds a trip the plain rule would have fired; that hold is recorded once per episode.
        let held_band = p.abs_band_mib.filter(|band| {
            p.max_rate_mib_s > 0 && rate >= p.max_rate_mib_s && mem > *band && mem > p.hard_floor_mib
        });
        if let Some(band) = held_band {
            if !highrate_ep {
                highrate_ep = true;
                println!(
                    "{P} HIGHRATE-HOLD mem={mem}MiB rate={rate}MiB/s ≥ 상한 {} — 밴드({}MiB) 위라 보류. 옛 규칙이었으면 트립했다. {}",
                    p.max_rate_mib_s,
                    band,
                    daemon::ts()
                );
                w.event(
                    "watchdog_highrate_hold",
                    &format!(
                        "\"mem_avail_mib\":{mem},\"rate_mib_s\":{rate},\"max_rate_mib_s\":{},\"abs_band_mib\":{},\"legacy_rule_would_trip\":true",
                        p.max_rate_mib_s, band
                    ),
                );
            }
        } else if highrate_ep && rate < p.max_rate_mib_s {
            highrate_ep = false;
        }
        let (trip, rule) = trip_now(&w.params, w.ceiling, mem, rate);
        if trip {
            streak += 1;
            if streak == 1 {
                println!(
                    "{P} TRIP-ARM[{}] mem={mem}MiB rate={rate}MiB/s rule={rule} (디바운스 1/{}) {}",
                    w.cfg.mode(),
                    w.params.debounce_n,
                    daemon::ts()
                );
            }
            if streak >= w.params.debounce_n {
                let rows = daemon::targets(&w.cfg.docker, &w.cfg.filter);
                let docker = w.cfg.docker.clone();
                // Measured only when the rule consults it (not for one target or the hard floor).
                let mut measured = None;
                let decision = w.decide(rule, &rows, clock::epoch_secs() as i64, &mut |t| {
                    measured
                        .get_or_insert_with(|| att::measure_usage(&docker, &rows))
                        .remove(&t.id)
                        .unwrap_or_else(|| Err("판독 안 됨".into()))
                });
                match w.fire(mem, rate, rule, streak, &decision, &mut |t| {
                    daemon::docker_kill(&docker, t)
                }) {
                    0 => {
                        streak = 0;
                        hist.clear();
                    }
                    1 => streak = 0,
                    _ => {
                        daemon::sleep_secs(5.0);
                        hist.clear();
                    }
                }
            }
        } else {
            if streak > 0 {
                println!("{P} TRIP-DISARM[{}] mem={mem}MiB rate={rate}MiB/s (지속 실패 — 급락 후 정지) {}", w.cfg.mode(), daemon::ts());
            }
            streak = 0;
        }
        daemon::sleep_secs(w.cfg.interval_s as f64);
    }
}

/// Builds the configuration from the command line (`[--dry-run] [name_filter|@vllm] [interval_sec]`) and the environment.
pub fn config(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> Result<Cfg, String> {
    let mut rest: Vec<&String> = args.iter().collect();
    let mut dry = matches!(
        env("BB_DRY_RUN").as_deref(),
        Some("1" | "true" | "TRUE" | "yes")
    );
    if rest.first().map(|s| s.as_str()) == Some("--dry-run") {
        dry = true;
        rest.remove(0);
    }
    let filter = rest
        .first()
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(target::DEFAULT_FILTER)
        .to_string();
    let interval_s = match rest.get(1) {
        None => 1,
        Some(s) => s
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("interval_sec 는 양의 정수여야 한다(got=[{s}])"))?,
    };
    let events = env("BB_EVENTS").unwrap_or_default();
    let decl_path = env("BB_DECL").filter(|v| !v.is_empty()).unwrap_or_else(|| {
        if events.is_empty() {
            "/run/easy-vllm/serve_budget.env".to_string()
        } else {
            // `<node_dir>/events/<file>.jsonl` → `<node_dir>/serve_budget.env`
            let node_dir = Path::new(&events)
                .parent()
                .and_then(|d| d.parent())
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            format!("{node_dir}/serve_budget.env")
        }
    });
    Ok(Cfg {
        filter,
        interval_s,
        dry_run: dry,
        hb_sec: env("MEMWATCH_HEARTBEAT_SEC")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(15),
        params_path: env("BB_PARAMS")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/etc/easy-vllm/eta_params.env".into()),
        events,
        decl_path,
        docker: "docker".into(),
    })
}

/// The deterministic self-check (no host, no container): the kill-target table and the verdict's anchor cases.
pub fn self_test() -> i32 {
    let mut fails = 0;
    let mut chk = |label: &str, ok: bool| {
        println!("  [{}] {label}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            fails += 1;
        }
    };
    let mut p = Params::fallback();
    p.decl_margin_mib = Some(8192);
    p.decl_min_ceiling_mib = Some(16384);
    chk("최후 바닥 밑 → TRIP", trip_now(&p, NO_CEILING, 4000, 0).0);
    chk(
        "바닥 위·정지 → 무트립",
        !trip_now(&p, NO_CEILING, 6000, 0).0,
    );
    chk(
        "7/22 오발 지점(10186@44) → 무트립",
        !trip_now(&p, NO_CEILING, 10186, 44).0,
    );
    chk(
        "급락 6.2GiB/s·잔량 37GiB → TRIP",
        trip_now(&p, NO_CEILING, 37000, 6241).0,
    );
    let feed = |w: i64, xs: &[i64]| {
        let mut h = Vec::new();
        xs.iter().map(|m| smoothed_rate(&mut h, *m, w, 1)).collect::<Vec<_>>()
    };
    chk(
        "창 1 = 1 폴 차분(현행 동일)",
        feed(1, &[1000, 900, 950]) == vec![0, 100, -50],
    );
    chk(
        "창 3 · 단조 하강 → 3 s 평균 하강률",
        feed(3, &[1000, 940, 880, 700]) == vec![0, 0, 0, 100],
    );
    chk(
        "창 3 · 창 안 반등 → 0",
        feed(3, &[1000, 500, 600, 400]) == vec![0, 0, 0, 0],
    );
    let (mut q, _) = Params::load(
        &[
            ("BB_ABS_BAND_MIB".into(), "6144".into()),
            ("BB_MAX_RATE_MIB_S".into(), "12460".into()),
            ("BB_RATE_WINDOW_S".into(), "3".into()),
            ("BB_HOLD_RATE_MIB_S".into(), "4000".into()),
        ],
        &|_| None,
    );
    chk(
        "hold 설정이 파생 상한을 덮어쓴다(4000) · 창 3",
        q.max_rate_mib_s == 4000 && q.rate_window_s == 3,
    );
    q.max_rate_mib_s = 4000;
    chk(
        "hold 4000 · 4500 MiB/s · 밴드 위 → 무트립(abs_band)",
        !trip_now(&q, NO_CEILING, 20000, 4500).0,
    );
    let (off, _) = Params::load(
        &[
            ("BB_ABS_BAND_MIB".into(), "6144".into()),
            ("BB_HOLD_RATE_MIB_S".into(), "4000".into()),
        ],
        &|_| None,
    );
    chk("파생 상한 없음(이중규칙 OFF)이면 hold 가 켜지 못한다", off.max_rate_mib_s == 0);
    for (label, image, names, want) in target::TARGET_CASES {
        chk(label, target::bb_target_match(image, names) == want);
    }
    println!("self-test: {}", if fails == 0 { "PASS" } else { "FAIL" });
    if fails == 0 {
        0
    } else {
        2
    }
}

/// `blackbox_watchdog mem …` (arguments after the sub-command).
pub fn main_with(args: Vec<String>) -> i32 {
    let env = |k: &str| std::env::var(k).ok();
    if args.first().map(|s| s.as_str()) == Some("--self-test") {
        return self_test();
    }
    let cfg = match config(&args, &env) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{P} FAIL: {e}");
            return 1;
        }
    };
    if let Some(pidfile) = env("MEMWATCH_PIDFILE").filter(|v| !v.is_empty()) {
        if let Err(e) = std::fs::write(&pidfile, format!("{}\n", std::process::id())) {
            eprintln!("{P} WARN PID 파일 기록 실패 {pidfile}: {e}");
        }
    }
    let (settings, params_src) = match daemon::read_settings(&cfg.params_path) {
        Some(s) => (s, cfg.params_path.clone()),
        None => (
            Vec::new(),
            format!("(내장 기본값 — {} 부재)", cfg.params_path),
        ),
    };
    let (params, bad) = Params::load(&settings, &env);
    daemon::install_stop_handlers();
    let mut w = Watch {
        cfg,
        params,
        params_src,
        ceiling: NO_CEILING,
        decl_state: String::new(),
    };
    for k in &bad {
        println!(
            "{P} PARAMS-INVALID {k} 는 숫자가 아니다 — 보수 기본값을 쓴다 {}",
            daemon::ts()
        );
    }
    let p = &w.params;
    let dual = if let (true, Some(band)) = (p.max_rate_mib_s > 0, p.abs_band_mib) {
        format!(
            "이중규칙 ON(상한={}MiB/s 위는 밴드 {band}MiB 판정)",
            p.max_rate_mib_s
        )
    } else if p.abs_band_mib.is_none() {
        println!(
            "{P} BAND-ABSENT BB_ABS_BAND_MIB 부재({}) — 이중규칙 OFF(상한 위도 옛 규칙=무조건 트립). 숫자로 채우지 않는다: blackbox_eta --emit-params --set abs_band_mib=<manifest host_safety.mem_floor_mib> 로 재생성 {}",
            w.params_src,
            daemon::ts()
        );
        "이중규칙 OFF(절대밴드 부재 — 상한 위도 옛 규칙=무조건 트립)".to_string()
    } else {
        "이중규칙 OFF(mem_total 미상 — 상한 위도 옛 규칙=무조건 트립)".to_string()
    };
    if w.cfg.dry_run {
        println!("{P} ★★ DRY-RUN — 판정만 하고 docker kill 을 하지 않는다(관측 전용). 이 인스턴스는 호스트를 지키지 않는다.");
    }
    println!(
        "{P} start mode={} filter='{}' interval={}s params={} floor={}MiB runway={}ms debounce={} rate_window_s={} hold_rate_mib_s={} {dual} decl={} pid={} {}",
        w.cfg.mode(),
        w.cfg.filter,
        w.cfg.interval_s,
        w.params_src,
        p.hard_floor_mib,
        p.runway_ms,
        p.debounce_n,
        p.rate_window_s,
        p.max_rate_mib_s,
        w.cfg.decl_path,
        std::process::id(),
        daemon::ts()
    );
    w.event(
        "watchdog_start",
        &format!(
            "\"filter\":\"{}\",\"runway_ms\":{},\"debounce\":{},\"rate_window_s\":{},\"hard_floor_mib\":{},\"max_rate_mib_s\":{},\"abs_band_mib\":{},\"decl_path\":\"{}\",\"decl_margin_mib\":{},\"attribution_rule\":\"{}\",\"attribution_rule_text\":\"{}\"",
            daemon::json_escape(&w.cfg.filter),
            w.params.runway_ms,
            w.params.debounce_n,
            w.params.rate_window_s,
            w.params.hard_floor_mib,
            w.params.max_rate_mib_s,
            w.params
                .abs_band_mib
                .map_or_else(|| "null".to_string(), |band| band.to_string()),
            daemon::json_escape(&w.cfg.decl_path),
            w.params.decl_margin_mib.unwrap_or(0),
            att::MEMORY_RULE_ID,
            daemon::json_escape(att::MEMORY_RULE)
        ),
    );
    let rc = run_loop(&mut w);
    let sig = daemon::stop_requested().map(|(_, n)| n).unwrap_or("EXIT");
    w.event(
        "watchdog_stop",
        &format!("\"rc\":{rc},\"signal\":\"{sig}\""),
    );
    rc
}
