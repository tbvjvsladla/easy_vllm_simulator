//! Which model a watchdog trip kills when N models share a node (plan_26120919 B1).
//!
//! The ETA and thermal watchdogs used to kill every `@vllm` container on a trip. With several models on one node that
//! punishes the innocent ones, so a trip is first **attributed** to the model that caused it, with a deterministic rule
//! over the per-model shares (`crate::serve_shares`, `<node_dir>/serve_shares/<label>.env`) and the measured usage:
//!
//! * **memory** ([`MEMORY_RULE_ID`]): kill every target whose measured usage exceeds its declared `share_mib`
//!   (`weights + kv + host_side`). Usage = the container's cgroup `memory.stat` `anon + shmem` (page cache is not usage:
//!   reading the weights would charge them a second time) + the `nvidia-smi` compute-app `used_memory` of its pids.
//! * **thermal** ([`THERMAL_RULE_ID`]): heat has no per-container meter, so the rule is: among the models under load
//!   (`vllm:num_requests_running > 0` on the serving's own `/metrics`, port from its share), kill the one with the
//!   largest declared `share_mib`. A tie is not broken by name.
//!
//! **When the rule cannot decide, every target is killed and that is said** (`attribution=unresolved` + the reason, the
//! fail-loud fallback): one target only (`single_target` — nothing to choose), an unmapped or ambiguous container, an
//! expired or unreadable share, an unreadable usage or load, no model above its share, no model under load, a tie. The
//! ETA `hard_floor` rule (the last absolute floor) does not attribute at all (`not_applied`): at that point the node is
//! saved first. Every decision carries its rule id, its reason and the per-target rows with the source of each number
//! (`measured:…` from the readers here, `injected` from a replay).
use super::daemon::{self, Target};
use crate::serve_shares::Share;
use std::collections::BTreeMap;

pub const MEMORY_RULE_ID: &str = "mem_share_overage.v1";
pub const THERMAL_RULE_ID: &str = "thermal_loaded_max_share.v1";
/// The written form of the two rules (recorded once in the watchdog start event and in the docs).
pub const MEMORY_RULE: &str = "kill every target whose measured usage (cgroup anon+shmem + nvidia-smi used_memory of its pids) exceeds its declared share_mib (weights+kv+host_side); otherwise all targets (unresolved)";
pub const THERMAL_RULE: &str = "among targets under load (vllm:num_requests_running>0 on the share's port) kill the one with the largest declared share_mib; otherwise all targets (unresolved)";
pub const USAGE_SOURCE: &str = "measured:cgroup.memory.stat(anon+shmem)+nvidia-smi(used_memory)";
pub const LOAD_SOURCE: &str = "measured:vllm-metrics(num_requests_running)";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attribution {
    /// One target: the rule has nothing to choose.
    SingleTarget,
    /// The rule chose.
    Resolved,
    /// The rule could not decide: all targets (fail-loud).
    Unresolved,
    /// The rule was not consulted (the ETA hard floor): all targets.
    NotApplied,
}

impl Attribution {
    pub fn as_str(self) -> &'static str {
        match self {
            Attribution::SingleTarget => "single_target",
            Attribution::Resolved => "resolved",
            Attribution::Unresolved => "unresolved",
            Attribution::NotApplied => "not_applied",
        }
    }
}

/// One measured (or injected) number and where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading<T> {
    pub value: T,
    pub source: String,
}

/// One target as the rule saw it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub label: Option<String>,
    pub share_mib: Option<i64>,
    /// Memory: the usage in MiB · thermal: the running-request count.
    pub measured: Option<String>,
    pub source: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    pub attribution: Attribution,
    pub rule_id: &'static str,
    /// The short ids to kill (never empty when there is a target).
    pub kill: Vec<String>,
    /// The labels of the killed models that are known (empty when unmapped).
    pub models: Vec<String>,
    pub reason: String,
    pub rows: Vec<Row>,
}

impl Decision {
    /// Every target, with the given attribution and reason.
    pub fn all(
        targets: &[Target],
        attribution: Attribution,
        rule_id: &'static str,
        reason: String,
        rows: Vec<Row>,
        shares: &[Share],
    ) -> Decision {
        let models = targets
            .iter()
            .filter_map(|t| mapped(t, shares).ok().flatten().map(|s| s.label.clone()))
            .collect();
        Decision {
            attribution,
            rule_id,
            kill: targets.iter().map(|t| t.id.clone()).collect(),
            models,
            reason,
            rows,
        }
    }

    /// The JSON fragment the trip/kill events carry (`,"attribution":…`).
    pub fn fragment(&self) -> String {
        let q = |s: &str| format!("\"{}\"", daemon::json_escape(s));
        let opt = |s: &Option<String>| s.as_deref().map_or("null".to_string(), q);
        let rows: Vec<String> = self
            .rows
            .iter()
            .map(|r| {
                format!(
                    "{{\"id\":{},\"label\":{},\"share_mib\":{},\"measured\":{},\"source\":{}}}",
                    q(&r.id),
                    opt(&r.label),
                    r.share_mib.map_or("null".to_string(), |n| n.to_string()),
                    opt(&r.measured),
                    opt(&r.source)
                )
            })
            .collect();
        let models: Vec<String> = self.models.iter().map(|m| q(m)).collect();
        format!(
            ",\"attribution\":\"{}\",\"attribution_rule\":\"{}\",\"attribution_reason\":{},\"models\":[{}],\"attribution_rows\":[{}]",
            self.attribution.as_str(),
            self.rule_id,
            q(&self.reason),
            models.join(","),
            rows.join(",")
        )
    }
}

/// The share whose `container` is one of the target's names: `Ok(None)` unmapped, `Err` two shares claim it.
pub fn mapped<'a>(t: &Target, shares: &'a [Share]) -> Result<Option<&'a Share>, String> {
    let names: Vec<&str> = t.names.split(',').map(str::trim).collect();
    let hits: Vec<&Share> = shares
        .iter()
        .filter(|s| names.contains(&s.container.as_str()))
        .collect();
    match hits.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one)),
        many => Err(format!(
            "{} 를 몫 {} 개가 주장한다({})",
            t.names,
            many.len(),
            many.iter()
                .map(|s| s.label.as_str())
                .collect::<Vec<_>>()
                .join(",")
        )),
    }
}

fn problems_note(problems: &[String]) -> String {
    if problems.is_empty() {
        String::new()
    } else {
        format!(" · 무시된 몫 파일: {}", problems.join("; "))
    }
}

/// Maps every target to its share or says why it cannot (the first reason wins, in target order).
fn map_all<'a>(
    targets: &[Target],
    shares: &'a [Share],
    problems: &[String],
) -> Result<Vec<&'a Share>, String> {
    let mut out = Vec::new();
    for t in targets {
        match mapped(t, shares) {
            Ok(Some(s)) => out.push(s),
            Ok(None) => {
                return Err(format!(
                    "컨테이너 {}({}) 에 선언된 몫이 없다{}",
                    t.names,
                    t.id,
                    problems_note(problems)
                ))
            }
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}

fn single(targets: &[Target], shares: &[Share], rule_id: &'static str) -> Option<Decision> {
    (targets.len() == 1).then(|| {
        Decision::all(
            targets,
            Attribution::SingleTarget,
            rule_id,
            "표적이 하나뿐이다".into(),
            Vec::new(),
            shares,
        )
    })
}

/// The memory rule ([`MEMORY_RULE`]). `usage` reads one target (the daemon passes [`measure_usage`], a replay injects).
pub fn attribute_memory(
    targets: &[Target],
    shares: &[Share],
    problems: &[String],
    usage: &mut dyn FnMut(&Target) -> Result<Reading<i64>, String>,
) -> Decision {
    if let Some(d) = single(targets, shares, MEMORY_RULE_ID) {
        return d;
    }
    let unresolved = |reason: String, rows: Vec<Row>| {
        Decision::all(
            targets,
            Attribution::Unresolved,
            MEMORY_RULE_ID,
            reason,
            rows,
            shares,
        )
    };
    let mapped = match map_all(targets, shares, problems) {
        Ok(m) => m,
        Err(e) => return unresolved(e, Vec::new()),
    };
    let mut rows = Vec::new();
    let mut culprits: Vec<(&Target, &Share)> = Vec::new();
    for (t, s) in targets.iter().zip(mapped) {
        let r = match usage(t) {
            Ok(r) => r,
            Err(e) => {
                return unresolved(format!("{}({}) 사용량 판독 불가: {e}", s.label, t.id), rows)
            }
        };
        rows.push(Row {
            id: t.id.clone(),
            label: Some(s.label.clone()),
            share_mib: Some(s.share_mib()),
            measured: Some(r.value.to_string()),
            source: Some(r.source.clone()),
        });
        if r.value > s.share_mib() {
            culprits.push((t, s));
        }
    }
    if culprits.is_empty() {
        return unresolved("자기 몫을 넘은 모델이 없다 — 노드 전체 압력".into(), rows);
    }
    Decision {
        attribution: Attribution::Resolved,
        rule_id: MEMORY_RULE_ID,
        kill: culprits.iter().map(|(t, _)| t.id.clone()).collect(),
        models: culprits.iter().map(|(_, s)| s.label.clone()).collect(),
        reason: format!(
            "몫 초과: {}",
            culprits
                .iter()
                .map(|(_, s)| s.label.as_str())
                .collect::<Vec<_>>()
                .join(",")
        ),
        rows,
    }
}

/// The thermal rule ([`THERMAL_RULE`]). `load` reads whether one model is under load (requests running).
pub fn attribute_thermal(
    targets: &[Target],
    shares: &[Share],
    problems: &[String],
    load: &mut dyn FnMut(&Share) -> Result<Reading<i64>, String>,
) -> Decision {
    if let Some(d) = single(targets, shares, THERMAL_RULE_ID) {
        return d;
    }
    let unresolved = |reason: String, rows: Vec<Row>| {
        Decision::all(
            targets,
            Attribution::Unresolved,
            THERMAL_RULE_ID,
            reason,
            rows,
            shares,
        )
    };
    let mapped = match map_all(targets, shares, problems) {
        Ok(m) => m,
        Err(e) => return unresolved(e, Vec::new()),
    };
    let mut rows = Vec::new();
    let mut loaded: Vec<(&Target, &Share)> = Vec::new();
    for (t, s) in targets.iter().zip(mapped) {
        let r = match load(s) {
            Ok(r) => r,
            Err(e) => {
                return unresolved(format!("{}({}) 부하 판독 불가: {e}", s.label, t.id), rows)
            }
        };
        rows.push(Row {
            id: t.id.clone(),
            label: Some(s.label.clone()),
            share_mib: Some(s.share_mib()),
            measured: Some(r.value.to_string()),
            source: Some(r.source.clone()),
        });
        if r.value > 0 {
            loaded.push((t, s));
        }
    }
    let Some(max) = loaded.iter().map(|(_, s)| s.share_mib()).max() else {
        return unresolved("부하 중인 모델이 없다".into(), rows);
    };
    let top: Vec<&(&Target, &Share)> = loaded
        .iter()
        .filter(|(_, s)| s.share_mib() == max)
        .collect();
    if top.len() > 1 {
        return unresolved(
            format!(
                "부하 중 최대 몫 동률({max} MiB): {}",
                top.iter()
                    .map(|(_, s)| s.label.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            rows,
        );
    }
    let (t, s) = top[0];
    Decision {
        attribution: Attribution::Resolved,
        rule_id: THERMAL_RULE_ID,
        kill: vec![t.id.clone()],
        models: vec![s.label.clone()],
        reason: format!("부하 중 최대 몫 {} ({max} MiB)", s.label),
        rows,
    }
}

// ── the readers (the only host reads of the attribution) ─────────────────────────────────────────────────────

/// `anon + shmem` of a cgroup v2 `memory.stat` (bytes → MiB, rounded down). Missing keys are an error.
pub fn parse_memory_stat(text: &str) -> Result<i64, String> {
    let get = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix(' ')))
            .and_then(|v| v.trim().parse::<i64>().ok())
            .ok_or_else(|| format!("memory.stat 에 {k} 가 없다"))
    };
    Ok((get("anon")? + get("shmem")?) / (1024 * 1024))
}

fn cgroup_mib(full_id: &str) -> Result<i64, String> {
    // systemd cgroup driver first, cgroupfs second.
    let candidates = [
        format!("/sys/fs/cgroup/system.slice/docker-{full_id}.scope/memory.stat"),
        format!("/sys/fs/cgroup/docker/{full_id}/memory.stat"),
    ];
    for c in &candidates {
        if let Ok(t) = std::fs::read_to_string(c) {
            return parse_memory_stat(&t);
        }
    }
    Err(format!(
        "cgroup memory.stat 없음({})",
        candidates.join(" | ")
    ))
}

/// The `nvidia-smi` compute-app memory of each target's pids. A target without any compute-app row is an error (a
/// serving with no CUDA context is not "0 MiB", it is unknown), as is an unreadable answer (e.g. `[N/A]`).
fn device_mib(docker: &str, targets: &[Target]) -> BTreeMap<String, Result<i64, String>> {
    let apps = daemon::nvidia_smi_query(
        "nvidia-smi",
        "--query-compute-apps=pid,gpu_uuid,used_memory",
    )
    .and_then(|t| super::vram_watchdog::parse_apps(&t));
    targets
        .iter()
        .map(|t| {
            let r = apps.as_ref().map_err(Clone::clone).and_then(|apps| {
                let pids = daemon::container_pids(docker, &t.id)?;
                let rows: Vec<u64> = apps
                    .iter()
                    .filter(|a| pids.contains(&a.pid))
                    .map(|a| a.used_mib)
                    .collect();
                if rows.is_empty() {
                    return Err("compute-app 행 없음".into());
                }
                i64::try_from(rows.iter().sum::<u64>()).map_err(|e| e.to_string())
            });
            (t.id.clone(), r)
        })
        .collect()
}

/// The production usage reader of the memory rule: one `nvidia-smi` query for all targets, then per target cgroup +
/// device. Returns a closure-friendly map.
pub fn measure_usage(
    docker: &str,
    targets: &[Target],
) -> BTreeMap<String, Result<Reading<i64>, String>> {
    let dev = device_mib(docker, targets);
    targets
        .iter()
        .map(|t| {
            let r = cgroup_mib(&t.full_id).and_then(|host| {
                let d = dev
                    .get(&t.id)
                    .cloned()
                    .unwrap_or_else(|| Err("판독 안 됨".into()))?;
                Ok(Reading {
                    value: host + d,
                    source: format!("{USAGE_SOURCE}={host}+{d}"),
                })
            });
            (t.id.clone(), r)
        })
        .collect()
}

/// `vllm:num_requests_running` summed over its series in a Prometheus text body. No such series is an error.
pub fn parse_running(body: &str) -> Result<i64, String> {
    let mut seen = false;
    let mut sum = 0f64;
    for l in body.lines() {
        let l = l.trim();
        if l.starts_with('#') {
            continue;
        }
        let Some(rest) = l.strip_prefix("vllm:num_requests_running") else {
            continue;
        };
        if !(rest.starts_with('{') || rest.starts_with(' ')) {
            continue;
        }
        let v = rest
            .rsplit(' ')
            .next()
            .and_then(|v| v.parse::<f64>().ok())
            .ok_or_else(|| format!("값 판독 불가: {l}"))?;
        seen = true;
        sum += v;
    }
    if !seen {
        return Err("vllm:num_requests_running 계열이 없다".into());
    }
    Ok(sum.round() as i64)
}

/// GETs `http://127.0.0.1:<port>/metrics` (HTTP/1.0, one short exchange; the timeouts bound a measurement, they judge
/// nothing) and reads the running-request count.
pub fn measure_load(share: &Share) -> Result<Reading<i64>, String> {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;
    // The bound of one measurement exchange (local to this reader; the trip has already been decided).
    const EXCHANGE: Duration = Duration::from_secs(2);
    let port = share
        .port
        .ok_or_else(|| format!("{} 의 몫에 port 가 없다", share.label))?;
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, EXCHANGE).map_err(|e| format!("{addr}: {e}"))?;
    s.set_read_timeout(Some(EXCHANGE))
        .map_err(|e| e.to_string())?;
    s.set_write_timeout(Some(EXCHANGE))
        .map_err(|e| e.to_string())?;
    s.write_all(b"GET /metrics HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n")
        .map_err(|e| format!("{addr}: {e}"))?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf)
        .map_err(|e| format!("{addr}: {e}"))?;
    let text = String::from_utf8_lossy(&buf);
    let (head, body) = text.split_once("\r\n\r\n").ok_or("HTTP 응답 형식 아님")?;
    if !head
        .lines()
        .next()
        .is_some_and(|l| l.split(' ').nth(1) == Some("200"))
    {
        return Err(format!("{addr}: {}", head.lines().next().unwrap_or("")));
    }
    Ok(Reading {
        value: parse_running(body)?,
        source: format!("{LOAD_SOURCE}:{port}"),
    })
}

/// The node directory the shares live in, from the declaration path of the ETA watchdog
/// (`<node_dir>/serve_budget.env`).
pub fn node_dir_of_decl(decl_path: &str) -> String {
    std::path::Path::new(decl_path)
        .parent()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, names: &str) -> Target {
        Target {
            id: id.into(),
            full_id: format!("{id}{}", "0".repeat(52)),
            image: "easy-vllm:0.35.0".into(),
            names: names.into(),
        }
    }

    fn sh(label: &str, container: &str, share: i64, port: u16) -> Share {
        Share {
            label: label.into(),
            container: container.into(),
            weights_mib: share,
            weights_source: "formula:config".into(),
            kv_mib: 0,
            host_side_mib: 0,
            host_side_source: "declared:test".into(),
            port: Some(port),
            mem_total_mib: 124_608,
            mem_floor_mib: 10_240,
            mem_floor_source: "declared:test".into(),
            expires_epoch: 2_000_000_000,
        }
    }

    fn injected<'a>(
        m: &'a BTreeMap<&'static str, i64>,
    ) -> impl FnMut(&Target) -> Result<Reading<i64>, String> + 'a {
        move |t: &Target| {
            m.get(t.id.as_str())
                .map(|v| Reading {
                    value: *v,
                    source: "injected".into(),
                })
                .ok_or_else(|| "injected: none".into())
        }
    }

    fn three() -> (Vec<Target>, Vec<Share>) {
        (
            vec![
                t("aaaaaaaaaaaa", "vllm-a"),
                t("bbbbbbbbbbbb", "vllm-b"),
                t("cccccccccccc", "vllm-c,alias"),
            ],
            vec![
                sh("a", "vllm-a", 20_000, 8001),
                sh("b", "vllm-b", 30_000, 8002),
                sh("c", "vllm-c", 40_000, 8003),
            ],
        )
    }

    #[test]
    fn memory_kills_only_the_models_above_their_share() {
        let (ts, ss) = three();
        let m = BTreeMap::from([
            ("aaaaaaaaaaaa", 19_000),
            ("bbbbbbbbbbbb", 30_001),
            ("cccccccccccc", 39_000),
        ]);
        let d = attribute_memory(&ts, &ss, &[], &mut injected(&m));
        assert_eq!(d.attribution, Attribution::Resolved);
        assert_eq!(d.kill, vec!["bbbbbbbbbbbb"]);
        assert_eq!(d.models, vec!["b"]);
        assert_eq!(d.rows.len(), 3);
        assert!(d
            .rows
            .iter()
            .all(|r| r.source.as_deref() == Some("injected")));
        // two above: both, in target order
        let m = BTreeMap::from([
            ("aaaaaaaaaaaa", 20_001),
            ("bbbbbbbbbbbb", 1),
            ("cccccccccccc", 40_001),
        ]);
        let d = attribute_memory(&ts, &ss, &[], &mut injected(&m));
        assert_eq!(d.kill, vec!["aaaaaaaaaaaa", "cccccccccccc"]);
        // exactly at the share is not above it
        let m = BTreeMap::from([
            ("aaaaaaaaaaaa", 20_000),
            ("bbbbbbbbbbbb", 30_000),
            ("cccccccccccc", 40_000),
        ]);
        let d = attribute_memory(&ts, &ss, &[], &mut injected(&m));
        assert_eq!(d.attribution, Attribution::Unresolved);
        assert_eq!(d.kill.len(), 3, "nobody above: all, said loudly");
        assert!(d.reason.contains("넘은 모델이 없다"));
    }

    #[test]
    fn memory_unresolved_paths_kill_all_and_say_why() {
        let (ts, ss) = three();
        // unreadable usage
        let m = BTreeMap::from([("aaaaaaaaaaaa", 1), ("cccccccccccc", 1)]);
        let d = attribute_memory(&ts, &ss, &[], &mut injected(&m));
        assert_eq!((d.attribution, d.kill.len()), (Attribution::Unresolved, 3));
        assert!(d.reason.contains("사용량 판독 불가"), "{}", d.reason);
        // an unmapped container (its share expired) — the ignored file is named
        let d = attribute_memory(
            &ts,
            &ss[..2],
            &["c.env: expired(expires_epoch=1)".into()],
            &mut injected(&m),
        );
        assert_eq!((d.attribution, d.kill.len()), (Attribution::Unresolved, 3));
        assert!(d.reason.contains("c.env: expired"), "{}", d.reason);
        // two shares claim one container
        let mut dup = ss.clone();
        dup.push(sh("a2", "vllm-a", 1, 9000));
        let d = attribute_memory(&ts, &dup, &[], &mut injected(&m));
        assert_eq!(d.attribution, Attribution::Unresolved);
        assert!(d.reason.contains("주장한다"));
    }

    #[test]
    fn one_target_needs_no_rule() {
        let (ts, ss) = three();
        let d = attribute_memory(&ts[..1], &ss, &[], &mut |_| panic!("not read"));
        assert_eq!(
            (d.attribution, d.kill.clone(), d.models.clone()),
            (
                Attribution::SingleTarget,
                vec!["aaaaaaaaaaaa".to_string()],
                vec!["a".to_string()]
            )
        );
        let d = attribute_thermal(&ts[..1], &[], &[], &mut |_| panic!("not read"));
        assert_eq!(
            (d.attribution, d.models.len()),
            (Attribution::SingleTarget, 0)
        );
    }

    #[test]
    fn thermal_kills_the_loaded_model_with_the_largest_share() {
        let (ts, ss) = three();
        let load = |m: BTreeMap<&'static str, i64>| {
            move |s: &Share| {
                m.get(s.label.as_str())
                    .map(|v| Reading {
                        value: *v,
                        source: "injected".into(),
                    })
                    .ok_or_else(|| "injected: none".to_string())
            }
        };
        // c has the largest share but is idle: b is chosen
        let d = attribute_thermal(
            &ts,
            &ss,
            &[],
            &mut load(BTreeMap::from([("a", 1), ("b", 2), ("c", 0)])),
        );
        assert_eq!(
            (d.attribution, d.kill.clone()),
            (Attribution::Resolved, vec!["bbbbbbbbbbbb".to_string()])
        );
        assert_eq!(d.models, vec!["b"]);
        // nobody under load
        let d = attribute_thermal(
            &ts,
            &ss,
            &[],
            &mut load(BTreeMap::from([("a", 0), ("b", 0), ("c", 0)])),
        );
        assert_eq!((d.attribution, d.kill.len()), (Attribution::Unresolved, 3));
        // a tie at the top is not broken by name
        let mut tie = ss.clone();
        tie[1].weights_mib = 40_000;
        let d = attribute_thermal(
            &ts,
            &tie,
            &[],
            &mut load(BTreeMap::from([("a", 1), ("b", 1), ("c", 1)])),
        );
        assert_eq!(d.attribution, Attribution::Unresolved);
        assert!(d.reason.contains("동률"), "{}", d.reason);
        // an unreadable load
        let d = attribute_thermal(&ts, &ss, &[], &mut load(BTreeMap::from([("a", 1)])));
        assert_eq!((d.attribution, d.kill.len()), (Attribution::Unresolved, 3));
    }

    #[test]
    fn fragment_is_one_json_object_tail() {
        let (ts, ss) = three();
        let m = BTreeMap::from([
            ("aaaaaaaaaaaa", 1),
            ("bbbbbbbbbbbb", 30_001),
            ("cccccccccccc", 1),
        ]);
        let d = attribute_memory(&ts, &ss, &[], &mut injected(&m));
        let line = format!("{{\"kind\":\"x\"{}}}", d.fragment());
        let v: agent_runtime_support::serde_json::Value =
            agent_runtime_support::serde_json::from_str(&line).expect("valid JSON");
        assert_eq!(v["attribution"], "resolved");
        assert_eq!(v["attribution_rule"], MEMORY_RULE_ID);
        assert_eq!(v["models"][0], "b");
        assert_eq!(v["attribution_rows"][1]["source"], "injected");
        assert_eq!(v["attribution_rows"][1]["share_mib"], 30_000);
    }

    #[test]
    fn readers_parse_their_inputs() {
        assert_eq!(
            parse_memory_stat("anon 2097152\nfile 99999999\nshmem 1048576\n"),
            Ok(3)
        );
        assert!(parse_memory_stat("file 1\n").is_err());
        let body = "# HELP vllm:num_requests_running x\nvllm:num_requests_running{model_name=\"m\"} 2.0\nvllm:num_requests_running_total 9\nvllm:num_requests_waiting{model_name=\"m\"} 5.0\n";
        assert_eq!(parse_running(body), Ok(2));
        assert!(parse_running("vllm:num_requests_waiting 1\n").is_err());
        assert_eq!(
            node_dir_of_decl("/x/docs/logs/main/serve_budget.env"),
            "/x/docs/logs/main"
        );
    }
}
