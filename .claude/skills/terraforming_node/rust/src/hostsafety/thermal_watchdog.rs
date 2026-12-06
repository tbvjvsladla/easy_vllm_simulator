//! `blackbox_watchdog thermal` — the thermal/power envelope watchdog of the node blackbox. Two independent axes, each a
//! leaky bucket (`+1` per poll at or over the threshold, `-decay` otherwise, capped; it trips when the bucket reaches
//! the sustain time) plus an immediate tier on the SoC temperature:
//!
//! * GPU power (from the collector's CSV tail, `<node_dir>/samples/<UTC date>.csv`): a stale tail freezes the bucket,
//!   it neither adds nor drains; an absent reading is not 0 W.
//! * SoC temperature (the hottest plausible `thermal_zone*/temp`), and `soc_hard_c` for `soc_hard_polls` polls in a row.
//!
//! The judgement itself is [`crate::blackbox_thermal::step`] (the same function the rule's replay uses); this module
//! reads the signals, keeps the state, records the events and kills. `--dry-run` (or `BB_TP_DRY_RUN=1`) judges and records
//! but kills nothing. Targets: [`super::target::bb_target_match`]. Stop with `kill <pid>`.
use super::{clock, daemon, target};
use crate::blackbox_thermal::{self as bt, Pv, State, ABSENT, P as Params};
use std::path::Path;

const P: &str = "[tp-watchdog]";
const SRC: &str = "thermal_watchdog";

#[derive(Clone, Debug)]
pub struct Cfg {
    pub filter: String,
    pub interval_s: u64,
    pub dry_run: bool,
    pub hb_sec: i64,
    pub params_path: String,
    pub events: String,
    pub node_dir: String,
    pub thermal_root: String,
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

/// The settings of the parameter file: the parameters of [`bt::DEFAULTS`] (`BB_TP_<KEY>`), whether the GPU power axis is
/// armed (`BB_TP_GPU_AXIS`, armed unless 0) and the uncalibrated-parameter note.
pub struct Loaded {
    pub p: Params,
    pub gpu_axis: bool,
    pub uncalibrated: String,
}

pub fn load_params(settings: &[(String, String)]) -> Loaded {
    let overrides: Vec<(String, i64)> = bt::DEFAULTS
        .iter()
        .filter_map(|(k, _)| {
            daemon::setting(settings, &format!("BB_TP_{}", k.to_uppercase()))
                .and_then(daemon::whole_part)
                .map(|n| (k.to_string(), n))
        })
        .collect();
    let pairs: Vec<(&str, Pv)> = overrides
        .iter()
        .map(|(k, n)| (k.as_str(), Pv::I(*n)))
        .collect();
    Loaded {
        p: bt::effective(&pairs),
        gpu_axis: daemon::setting(settings, "BB_TP_GPU_AXIS").is_none_or(|v| v.trim() != "0"),
        uncalibrated: daemon::setting(settings, "BB_TP_UNCALIBRATED")
            .unwrap_or("")
            .to_string(),
    }
}

/// The hottest plausible SoC zone under `root`: (°C, zone index). A zone that cannot be read, is not a number or lies
/// outside the plausibility band is ignored; none left is `None` (absent is not 0 °C).
pub fn read_soc(root: &str) -> Option<(i64, String)> {
    let Ok(rd) = std::fs::read_dir(root) else {
        return None;
    };
    let mut zones: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("thermal_zone"))
        .collect();
    zones.sort();
    let mut best: Option<(i64, String)> = None;
    for z in zones {
        let Ok(text) = std::fs::read_to_string(Path::new(root).join(&z).join("temp")) else {
            continue;
        };
        let Ok(v) = text.lines().next().unwrap_or("").trim().parse::<i64>() else {
            continue;
        };
        let c = v / 1000;
        if c < bt::SOC_PLAUSIBLE_C.0 || c > bt::SOC_PLAUSIBLE_C.1 {
            continue;
        }
        if best.as_ref().is_none_or(|(b, _)| c > *b) {
            best = Some((c, z.trim_start_matches("thermal_zone").to_string()));
        }
    }
    best
}

/// The numeric prefix of a field the way `awk` reads it (`90.33` → 90.33, `abc` → 0).
fn awk_number(s: &str) -> f64 {
    let t = s.trim_start();
    let mut end = 0;
    let b = t.as_bytes();
    let mut seen_dot = false;
    let mut seen_exp = false;
    while end < b.len() {
        let c = b[end];
        let ok = c.is_ascii_digit()
            || (c == b'.' && !seen_dot && !seen_exp)
            || ((c == b'+' || c == b'-') && (end == 0 || matches!(b[end - 1], b'e' | b'E')))
            || ((c == b'e' || c == b'E') && !seen_exp && end > 0);
        if !ok {
            break;
        }
        seen_dot |= c == b'.';
        seen_exp |= c == b'e' || c == b'E';
        end += 1;
    }
    t[..end].parse::<f64>().unwrap_or(0.0)
}

/// The last data row of the last 8 KiB of the collector's CSV: (its time stamp, GPU power in deci-watts). A missing
/// file, a tail without a data row or an empty power column is `(0, ABSENT)`; the time stamp of such a tail is 0.
pub fn read_gpu(csv: &str) -> (i64, i64) {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(csv) else {
        return (0, ABSENT);
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if f.seek(SeekFrom::Start(len.saturating_sub(8192))).is_err() {
        return (0, ABSENT);
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return (0, ABSENT);
    }
    let text = String::from_utf8_lossy(&buf);
    let mut last: Option<(String, String)> = None;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(',').collect();
        if fields.len() >= 5
            && !fields[0].is_empty()
            && fields[0].bytes().all(|b| b.is_ascii_digit())
        {
            last = Some((fields[0].to_string(), fields[4].to_string()));
        }
    }
    let Some((t, w)) = last else {
        return (0, ABSENT);
    };
    let ts = t.parse::<i64>().unwrap_or(0);
    if w.is_empty() {
        return (ts, ABSENT);
    }
    (ts, (awk_number(&w) * 10.0 + 0.5) as i64)
}

pub struct Watch {
    pub cfg: Cfg,
    pub loaded: Loaded,
    pub state: State,
}

impl Watch {
    fn event(&self, kind: &str, fragment: &str) {
        daemon::emit_event(&self.cfg.events, SRC, self.cfg.mode(), kind, fragment);
    }

    /// One poll of the buckets. A disarmed GPU axis behaves as a frozen one: nothing is added or drained.
    pub fn step(&mut self, gpu_pwr_dw: i64, soc_c: i64, stale: bool) -> bt::Verdict {
        let frozen = stale || !self.loaded.gpu_axis;
        bt::step(&mut self.state, gpu_pwr_dw, soc_c, &self.loaded.p, frozen)
    }

    /// What a trip does. Returns 0 killed · 1 dry-run · 2 no target matched.
    pub fn fire(
        &self,
        rule: &str,
        human: &str,
        ev: &str,
        ids: &[String],
        kill: &mut dyn FnMut(&[String]) -> (i32, String),
    ) -> i32 {
        let list = ids.join(" ");
        if self.cfg.dry_run {
            let shown = if list.is_empty() {
                "<매칭 0>".to_string()
            } else {
                list.clone()
            };
            println!(
                "{P} TRIP-DRYRUN rule={rule} {human} → 실무장이었으면 docker kill {shown} {}",
                daemon::ts()
            );
            self.event("thermal_trip_dryrun", &format!("\"rule\":\"{rule}\",{ev},\"would_kill_targets\":\"{list}\",\"action\":\"none\""));
            return 1;
        }
        if ids.is_empty() {
            println!(
                "{P} TRIP-nomatch rule={rule} {human} (filter='{}' 매칭 0) {}",
                self.cfg.filter,
                daemon::ts()
            );
            self.event("thermal_trip_nomatch", &format!("\"rule\":\"{rule}\",{ev}"));
            return 2;
        }
        println!(
            "{P} TRIP rule={rule} {human} → docker kill {list} {}",
            daemon::ts()
        );
        self.event(
            "thermal_trip",
            &format!("\"rule\":\"{rule}\",{ev},\"targets\":\"{list}\",\"action\":\"docker_kill\""),
        );
        let (rc, out) = kill(ids);
        for l in out.trim_end_matches('\n').split('\n') {
            println!("{P} {l}");
        }
        if rc == 0 {
            self.event("thermal_kill_ack", &format!("\"targets\":\"{list}\""));
        } else {
            println!(
                "{P} KILL-FAILED rc={rc} targets={list} — 열 방어가 성립하지 않았다 {}",
                daemon::ts()
            );
            self.event(
                "thermal_kill_failed",
                &format!("\"targets\":\"{list}\",\"rc\":{rc}"),
            );
        }
        0
    }
}

fn run_loop(w: &mut Watch) -> i32 {
    let stale_after = w.loaded.p.i("stale_after_s");
    let sustain_gpu = w.loaded.p.i("gpu_sustain_s");
    let sustain_soc = w.loaded.p.i("soc_sustain_s");
    let mut stale_ep = false;
    let mut last_hb: i64 = 0;
    let (mut peak_gpu, mut peak_soc) = (0i64, 0i64);
    loop {
        if let Some((code, _)) = daemon::stop_requested() {
            return code;
        }
        let now = clock::epoch_secs();
        let (y, mo, d, ..) = clock::civil(now);
        let day = format!("{y:04}-{mo:02}-{d:02}");
        let now = now as i64;
        let soc = read_soc(&w.cfg.thermal_root);
        let soc_c = soc.as_ref().map_or(ABSENT, |s| s.0);
        let (gpu_ts, gpu_dw) = read_gpu(&format!("{}/samples/{day}.csv", w.cfg.node_dir));
        let stale = gpu_dw != ABSENT && now - gpu_ts > stale_after;
        if stale != stale_ep {
            if stale {
                println!("{P} GPU-STALE 수집기 꼬리가 {}s 뒤짐(>{stale_after}s) — 전력 축 동결. 수집기 확인: systemctl status easy-vllm-blackbox-collect {}", now - gpu_ts, daemon::ts());
                w.event(
                    "thermal_gpu_stale",
                    &format!(
                        "\"lag_s\":{},\"gpu_bucket\":{},\"axis\":\"frozen\"",
                        now - gpu_ts,
                        w.state.gpu_bucket
                    ),
                );
            } else {
                println!("{P} GPU-STALE 해제 — 전력 축 재개 {}", daemon::ts());
                w.event(
                    "thermal_gpu_stale_clear",
                    &format!("\"gpu_bucket\":{}", w.state.gpu_bucket),
                );
            }
            stale_ep = stale;
        }
        let v = w.step(gpu_dw, soc_c, stale);
        peak_gpu = peak_gpu.max(w.state.gpu_bucket);
        peak_soc = peak_soc.max(w.state.soc_bucket);
        let (gpu_txt, soc_txt) = (
            if gpu_dw == ABSENT {
                "na".to_string()
            } else {
                (gpu_dw / 10).to_string()
            },
            if soc_c == ABSENT {
                "na".to_string()
            } else {
                soc_c.to_string()
            },
        );
        if w.cfg.hb_sec > 0 && now - last_hb >= w.cfg.hb_sec {
            println!(
                "{P} HB[{}] gpu={}W{} bucket={}/{sustain_gpu} peak={peak_gpu} | soc={}C bucket={}/{sustain_soc} peak={peak_soc} | stale={} {}",
                w.cfg.mode(),
                if gpu_dw == ABSENT { 0 } else { gpu_dw / 10 },
                if gpu_dw == ABSENT { "(na)" } else { "" },
                w.state.gpu_bucket,
                soc_c,
                w.state.soc_bucket,
                i32::from(stale),
                daemon::ts()
            );
            last_hb = now;
            peak_gpu = w.state.gpu_bucket;
            peak_soc = w.state.soc_bucket;
        }
        if v.trip {
            let human = format!(
                "gpu={gpu_txt}W soc={soc_txt}C buckets={}/{} streak={}",
                w.state.gpu_bucket, w.state.soc_bucket, w.state.soc_hard_streak
            );
            let ev = format!(
                "\"gpu_pwr_w\":{},\"soc_temp_c\":{},\"gpu_bucket\":{},\"soc_bucket\":{},\"soc_hard_streak\":{}",
                if gpu_dw == ABSENT { "null".to_string() } else { (gpu_dw / 10).to_string() },
                if soc_c == ABSENT { "null".to_string() } else { soc_c.to_string() },
                w.state.gpu_bucket,
                w.state.soc_bucket,
                w.state.soc_hard_streak
            );
            let ids = daemon::targets(&w.cfg.docker, &w.cfg.filter);
            let docker = w.cfg.docker.clone();
            let code = w.fire(v.rule, &human, &ev, &ids, &mut |t| {
                daemon::docker_kill(&docker, t)
            });
            if code == 2 {
                daemon::sleep_secs(5.0);
            }
            // Killed, dry-run or nothing to kill: the accumulation restarts (a dry-run that did not reset would trip, and
            // log, on every poll).
            w.state = State::default();
        }
        daemon::sleep_secs(w.cfg.interval_s as f64);
    }
}

pub fn config(
    args: &[String],
    env: &dyn Fn(&str) -> Option<String>,
    interval_default: u64,
) -> Result<Cfg, String> {
    let mut rest: Vec<&String> = args.iter().collect();
    let mut dry = matches!(
        env("BB_TP_DRY_RUN").as_deref(),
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
        None => interval_default,
        Some(s) => s
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("interval_sec 는 양의 정수여야 한다(got=[{s}])"))?,
    };
    let events = env("BB_TP_EVENTS").unwrap_or_default();
    let node_dir = env("BB_TP_NODE_DIR")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            if events.is_empty() {
                String::new()
            } else {
                Path::new(&events)
                    .parent()
                    .and_then(|d| d.parent())
                    .map(|d| d.to_string_lossy().into_owned())
                    .unwrap_or_default()
            }
        });
    Ok(Cfg {
        filter,
        interval_s,
        dry_run: dry,
        hb_sec: env("TW_HEARTBEAT_SEC")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(15),
        params_path: env("BB_TP_PARAMS")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/etc/easy-vllm/thermal_params.env".into()),
        events,
        node_dir,
        thermal_root: env("BB_TP_THERMAL_ROOT")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/sys/class/thermal".into()),
        docker: "docker".into(),
    })
}

/// The deterministic self-check: the kill-target table and the anchor cases of the buckets.
pub fn self_test() -> i32 {
    let mut fails = 0;
    let mut chk = |label: &str, ok: bool| {
        println!("  [{}] {label}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            fails += 1;
        }
    };
    let mut w = Watch {
        cfg: config(&[], &|_| None, 1).expect("defaults"),
        loaded: load_params(&[]),
        state: State::default(),
    };
    let sustain = w.loaded.p.i("gpu_sustain_s");
    let mut tripped = false;
    for _ in 0..sustain {
        tripped = w.step(900, ABSENT, false).trip;
    }
    chk("90.0W 지속 → 발동(gpu_pwr_sustained)", tripped);
    w.state = State::default();
    chk(
        "스테일 GPU 는 버킷을 더하지 않는다",
        !(0..600).any(|_| w.step(900, ABSENT, true).trip),
    );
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

/// `blackbox_watchdog thermal …` (arguments after the sub-command).
pub fn main_with(args: Vec<String>) -> i32 {
    let env = |k: &str| std::env::var(k).ok();
    if args.first().map(|s| s.as_str()) == Some("--self-test") {
        return self_test();
    }
    let cfg = match config(&args, &env, 0) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{P} FAIL: {e}");
            return 1;
        }
    };
    if let Some(pidfile) = env("TW_PIDFILE").filter(|v| !v.is_empty()) {
        if let Err(e) = std::fs::write(&pidfile, format!("{}\n", std::process::id())) {
            eprintln!("{P} WARN PID 파일 기록 실패 {pidfile}: {e}");
        }
    }
    if cfg.node_dir.is_empty() {
        println!(
            "{P} FAIL: 노드 디렉터리를 알 수 없다 — BB_TP_NODE_DIR 또는 BB_TP_EVENTS 를 지정하라."
        );
        println!("{P}       (GPU 전력은 수집기 CSV <node_dir>/samples/<UTC일자>.csv 에서 읽는다)");
        return 1;
    }
    let (settings, params_src) = match daemon::read_settings(&cfg.params_path) {
        Some(s) => (s, cfg.params_path.clone()),
        None => (Vec::new(), "defaults(내장)".to_string()),
    };
    let loaded = load_params(&settings);
    let mut cfg = cfg;
    if cfg.interval_s == 0 {
        cfg.interval_s = loaded.p.i("poll_interval_s").max(1) as u64;
    }
    daemon::install_stop_handlers();
    let mut w = Watch {
        cfg,
        loaded,
        state: State::default(),
    };
    if w.cfg.dry_run {
        println!("{P} ★★ DRY-RUN — 판정만 하고 docker kill 을 하지 않는다(관측 전용). 이 인스턴스는 호스트를 지키지 않는다.");
    }
    let soc = read_soc(&w.cfg.thermal_root);
    let soc_desc = match &soc {
        None => format!(
            "SoC 축 OFF(zone 부재: {}) — 전력 축만 무장",
            w.cfg.thermal_root
        ),
        Some((c, z)) => format!("SoC 축 ON(현재 {c}C @zone{z})"),
    };
    let p = &w.loaded.p;
    println!(
        "{P} start mode={} filter='{}' interval={}s params={params_src} node={}",
        w.cfg.mode(),
        w.cfg.filter,
        w.cfg.interval_s,
        w.cfg.node_dir
    );
    println!(
        "{P}   규칙: gpu>={}W {}s 지속 · soc>={}C {}s 지속 · soc>={}C {}폴 · {soc_desc}",
        p.i("gpu_pwr_w"),
        p.i("gpu_sustain_s"),
        p.i("soc_warn_c"),
        p.i("soc_sustain_s"),
        p.i("soc_hard_c"),
        p.i("soc_hard_polls")
    );
    if !w.loaded.uncalibrated.is_empty() {
        println!(
            "{P}   ⚠ 미교정(외부 보고 역산 — 이 노드 실측 분포 없음): {}",
            w.loaded.uncalibrated
        );
    }
    w.event(
        "thermal_watchdog_start",
        &format!(
            "\"filter\":\"{}\",\"gpu_pwr_dw\":{},\"gpu_sustain_s\":{},\"soc_warn_c\":{},\"soc_sustain_s\":{},\"soc_hard_c\":{},\"soc_axis\":\"{}\",\"uncalibrated\":\"{}\"",
            daemon::json_escape(&w.cfg.filter),
            w.loaded.p.i("gpu_pwr_w") * 10,
            w.loaded.p.i("gpu_sustain_s"),
            w.loaded.p.i("soc_warn_c"),
            w.loaded.p.i("soc_sustain_s"),
            w.loaded.p.i("soc_hard_c"),
            if soc.is_none() { "off" } else { "on" },
            daemon::json_escape(&w.loaded.uncalibrated)
        ),
    );
    run_loop(&mut w)
}
