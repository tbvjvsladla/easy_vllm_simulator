//! What one relay hand-off carries and what its returned report must prove (plan_26120919 D 갈래 · S0 identity 의 relay 쪽).
//!
//! - **Dispatch binding** — every hand-off carries `task_digest` (sha256 of the task as handed); a cell context also carries
//!   the cell identity `(attempt, dispatch)` that `campaign_init --identity <cell> --identity-op dispatch` (the single writer)
//!   issued for it. The relay never counts dispatches itself; its per-context call count stays an observation.
//! - **Report acceptance** — the sub echoes `task_digest_echo` and `cell_identity`; a missing or different echo is a
//!   `stale_report`, recorded through `campaign_init --identity-op report` and excluded from completion and reuse.
//! - **Write receipt** — the sub returns `write_receipt{paths_written, liveness}`; the main compares it with what the sub git
//!   observation device shows (head before/after, changed paths) and with the declared write roots. A difference is an event
//!   in the task report, not a verdict.
//! - **Rotation guard** — a runner rotates only after the previous runner process's exit was observed (waitpid, or the
//!   recorded pid with its /proc start ticks gone) and no in-flight reservation is open. Anything else goes to the human.
//! - **Heartbeat digest** — the progress digest per active cell that `--supervise-step` hands to campaign_init.

use super::pv::{self, g, is, items, obj, py_str, s, set, truthy, V};

/// The ledger keys the relay writes for this module.
pub const BINDING_KEY: &str = "dispatch_binding";
pub const ACCEPTANCE_KEY: &str = "report_acceptance";
pub const WRITE_EVENTS_KEY: &str = "write_receipt_events";
pub const RUNNER_PROCESS_KEY: &str = "runner_process";
pub const RUNNER_EXIT_KEY: &str = "runner_exit";
pub const ACCEPTED: &str = "accepted";
pub const STALE: &str = "stale_report";
/// The alert word campaign_init writes for two consecutive unchanged progress digests.
pub const HANG_ALERT: &str = "hang_suspected";

/// A `campaign_init.sh` call: argv after the launcher → stdout, or (code, message).
pub type CampaignInit<'a> = &'a dyn Fn(&[String]) -> Result<String, (i32, String)>;

/// The cell of a cell context (`--context-kind cell --cell <id>`), else `None`.
pub fn cell_of(doc: &V) -> Option<String> {
    if !is(g(doc, "campaign_context_kind"), "cell") {
        return None;
    }
    pv::st(g(doc, "campaign_cell")).filter(|c| !c.is_empty())
}

/// The kind of this hand-off for the identity ledger: the first one, a runner rotation, or an approved continuation.
pub fn dispatch_kind(doc: &V, runner: &V) -> &'static str {
    let atts = items(g(doc, "attempts"));
    let Some(last) = atts.last() else {
        return "initial";
    };
    let prev = g(g(last, "runner"), "name");
    if is(g(last, "end_reason"), "runner_unavailable") && truthy(prev) && !pv::eq(prev, g(runner, "name")) {
        "rotation"
    } else {
        "approval"
    }
}

/// `attempt=N dispatch=M` out of the dispatch line of `campaign_init`.
pub fn parse_dispatch_line(out: &str) -> Option<(i64, i64)> {
    let line = out.lines().find(|l| l.contains(" identity ") && l.contains(" dispatch="))?;
    let num = |key: &str| -> Option<i64> {
        let at = line.find(key)? + key.len();
        line[at..].split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
    };
    Some((num("attempt=")?, num("dispatch=")?))
}

/// The binding of one hand-off. A cell context asks campaign_init for its identity; a refusal of the writer (an unassigned
/// cell, a harness-deficit block, a suspended campaign) stops the hand-off. An empty answer is the writer's `_bootstrap`
/// no-op: the binding then says so (`cell_identity_source`) instead of inventing numbers.
pub fn bind_dispatch(
    doc: &V,
    runner: &V,
    task: &str,
    campaign_id: Option<&str>,
    utc: &str,
    call: CampaignInit<'_>,
) -> Result<V, String> {
    let mut binding = obj(vec![
        ("task_digest", s(&pv::sha256_hex(task.as_bytes()))),
        ("task_digest_source", s("relay:sha256(task as handed)")),
        ("cell_identity", V::Null),
    ]);
    let Some(cell) = cell_of(doc) else {
        set(&mut binding, "cell_identity_source", s("not-a-cell-context"));
        return Ok(binding);
    };
    let kind = dispatch_kind(doc, runner);
    let mut args: Vec<String> = ["--identity", &cell, "--identity-op", "dispatch", "--dispatch-kind", kind, "--utc", utc]
        .iter()
        .map(|x| x.to_string())
        .collect();
    if let Some(c) = campaign_id.filter(|c| !c.is_empty()) {
        args.extend(["--campaign-id".to_string(), c.to_string()]);
    }
    let out = call(&args).map_err(|(code, msg)| {
        format!("campaign_init 이 셀 {cell} 의 dispatch 식별자 발급을 거절했다(rc={code}) — {}", msg.trim())
    })?;
    match parse_dispatch_line(&out) {
        Some((attempt, dispatch)) => {
            set(
                &mut binding,
                "cell_identity",
                obj(vec![
                    ("cell", s(&cell)),
                    ("attempt", pv::i(attempt)),
                    ("dispatch", pv::i(dispatch)),
                    ("dispatch_kind", s(kind)),
                    ("campaign_id", pv::opt_s(campaign_id)),
                ]),
            );
            set(&mut binding, "cell_identity_source", s("campaign_init --identity-op dispatch"));
        }
        None if out.trim().is_empty() => {
            set(&mut binding, "cell_identity_source", s("campaign_init no-op (ACTIVE=_bootstrap)"));
        }
        None => return Err(format!("campaign_init dispatch 출력을 읽지 못했다 — {}", out.trim())),
    }
    Ok(binding)
}

/// The block appended to the handed task: what the sub must echo in its task report.
pub fn binding_block(binding: &V) -> String {
    let mut out = format!(
        "\n\n[relay dispatch binding] task-report 에 다음을 그대로 돌려라 — `task_digest_echo`: \"{}\"",
        py_str(g(binding, "task_digest"))
    );
    let ci = g(binding, "cell_identity");
    if truthy(ci) {
        out += &format!(
            " · `cell_identity`: {{\"cell\": \"{}\", \"attempt\": {}, \"dispatch\": {}}}",
            py_str(g(ci, "cell")),
            py_str(g(ci, "attempt")),
            py_str(g(ci, "dispatch"))
        );
    }
    // A non-cell context (build · lifecycle control · canary) has no dispatch number to point at. "위 값" there made the
    // sub fill in its context id, which the report schema refuses (liveness.dispatch is integer|null) — S7 2026-12-10.
    let (attempt, dispatch) = if truthy(ci) {
        ("위 cell_identity 의 attempt 정수", "위 cell_identity 의 dispatch 정수")
    } else {
        ("위임 헤더의 attempt 정수", "null(셀 context 가 아니라 dispatch 번호가 없다)")
    };
    out += &format!(
        " · `write_receipt`: {{\"paths_written\": [작업공간 상대 경로], \"liveness\": {{\"pid\": 실행 프로세스 pid, \"start_ticks\": /proc/<pid>/stat 22번째 값, \"head_before\": 시작 시 git HEAD, \"head_after\": 끝낼 때 git HEAD, \"attempt\": {attempt}, \"dispatch\": {dispatch}}}}}. 다른 dispatch 의 값을 돌려주면 그 리포트는 stale_report 로 제외된다."
    );
    out
}

/// Whether a returned report belongs to this hand-off.
pub fn judge_report(binding: &V, report: &V) -> V {
    let mut reasons: Vec<V> = vec![];
    if !truthy(report) {
        return obj(vec![("status", V::Null), ("reasons", pv::list(vec![s("no_report")]))]);
    }
    let want = g(binding, "task_digest");
    match g(report, "task_digest_echo") {
        V::Null => reasons.push(s("task_digest_echo_missing")),
        echo if !pv::eq(echo, want) => reasons.push(s("task_digest_mismatch")),
        _ => {}
    }
    let ci = g(binding, "cell_identity");
    if truthy(ci) {
        let echo = g(report, "cell_identity");
        if !truthy(echo) {
            reasons.push(s("cell_identity_echo_missing"));
        } else if !pv::eq(g(echo, "attempt"), g(ci, "attempt"))
            || !pv::eq(g(echo, "dispatch"), g(ci, "dispatch"))
            || (truthy(g(echo, "cell")) && !pv::eq(g(echo, "cell"), g(ci, "cell")))
        {
            reasons.push(s("cell_identity_mismatch"));
        }
    }
    let status = if reasons.is_empty() { ACCEPTED } else { STALE };
    obj(vec![("status", s(status)), ("reasons", pv::list(reasons))])
}

/// Record the report through the single writer. The identity numbers are the report's own echo (a missing echo is `(0,0)`,
/// which no dispatch ever is, so the writer records it stale); the relay's own judgement can only make it stricter.
pub fn record_report(
    binding: &V,
    report: &V,
    judged: &mut V,
    report_path: &str,
    utc: &str,
    campaign_id: Option<&str>,
    call: CampaignInit<'_>,
) {
    let ci = g(binding, "cell_identity");
    if !truthy(ci) || !truthy(report) {
        return;
    }
    let echo = g(report, "cell_identity");
    let num = |k: &str| pv::int(g(echo, k)).filter(|n| *n >= 0).unwrap_or(0).to_string();
    let mut args: Vec<String> = vec![
        "--identity".into(),
        py_str(g(ci, "cell")),
        "--identity-op".into(),
        "report".into(),
        "--attempt".into(),
        num("attempt"),
        "--dispatch".into(),
        num("dispatch"),
        "--path".into(),
        report_path.into(),
        "--utc".into(),
        utc.into(),
    ];
    if let Some(c) = campaign_id.filter(|c| !c.is_empty()) {
        args.extend(["--campaign-id".to_string(), c.to_string()]);
    }
    match call(&args) {
        Ok(out) => {
            let writer_status = out
                .split_whitespace()
                .find_map(|w| w.strip_prefix("report_status="))
                .map(str::to_string);
            if writer_status.as_deref() == Some(STALE) && is(g(judged, "status"), ACCEPTED) {
                set(judged, "status", s(STALE));
                if let Some(V::Array(r)) = pv::get_mut(judged, "reasons") {
                    r.push(s("identity_ledger_stale"));
                }
            }
            set(judged, "identity_record", pv::opt_s(writer_status.as_deref()));
        }
        Err((code, msg)) => {
            // Unrecorded is not accepted: the report stays excluded until the writer records it.
            set(judged, "status", s(STALE));
            if let Some(V::Array(r)) = pv::get_mut(judged, "reasons") {
                r.push(s("identity_record_failed"));
            }
            set(judged, "identity_record", s(&format!("refused rc={code}: {}", msg.trim())));
        }
    }
}

// ── write receipt ──────────────────────────────────────────────────────────────────────────

/// What the main's own observation of the sub git shows for one attempt.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Observed {
    pub head_before: Option<String>,
    pub head_after: Option<String>,
    pub changed: Vec<String>,
    pub source: String,
}

fn under(path: &str, root: &crate::sub_write_roots::Root) -> bool {
    if root.dir {
        path == root.path || path.starts_with(&format!("{}/", root.path))
    } else {
        path == root.path
    }
}

/// The differences between the sub's write receipt and the main's observation, as events (never a verdict).
pub fn compare_write_receipt(
    receipt: &V,
    observed: Option<&Observed>,
    roots: &[crate::sub_write_roots::Root],
    binding: &V,
) -> Vec<V> {
    let mut ev = vec![];
    let ev_of = |kind: &str, detail: V| obj(vec![("event", s(kind)), ("detail", detail)]);
    if !truthy(receipt) {
        ev.push(ev_of("write_receipt_missing", V::Null));
    }
    let claimed: Vec<String> = items(g(receipt, "paths_written")).iter().map(py_str).collect();
    let live = g(receipt, "liveness");
    let ci = g(binding, "cell_identity");
    if truthy(receipt) && truthy(ci) {
        for k in ["attempt", "dispatch"] {
            if !pv::eq(g(live, k), g(ci, k)) {
                ev.push(ev_of("liveness_mismatch", obj(vec![("field", s(k)), ("receipt", g(live, k).clone()), ("bound", g(ci, k).clone())])));
            }
        }
    }
    if truthy(receipt) && (!pv::is_int(g(live, "pid")) || !pv::is_int(g(live, "start_ticks"))) {
        ev.push(ev_of("liveness_unproven", obj(vec![("pid", g(live, "pid").clone()), ("start_ticks", g(live, "start_ticks").clone())])));
    }
    let Some(obs) = observed else {
        ev.push(ev_of("observation_unavailable", V::Null));
        return ev;
    };
    if truthy(receipt) {
        for (k, mine) in [("head_before", &obs.head_before), ("head_after", &obs.head_after)] {
            if let Some(m) = mine {
                if !is(g(live, k), m) {
                    ev.push(ev_of("head_mismatch", obj(vec![("field", s(k)), ("receipt", g(live, k).clone()), ("observed", s(m))])));
                }
            }
        }
    }
    for p in &obs.changed {
        if !claimed.contains(p) {
            ev.push(ev_of("undeclared_write", s(p)));
        }
        if !roots.iter().any(|r| under(p, r)) {
            ev.push(ev_of("boundary_violation", s(p)));
        }
    }
    for p in &claimed {
        if !obs.changed.contains(p) {
            ev.push(ev_of("unobserved_claim", s(p)));
        }
    }
    ev
}

/// The changed paths of `git diff --name-only <before> <after>` plus `git status --porcelain` (untracked and dirty).
pub fn parse_changed(diff: &str, porcelain: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut add = |p: &str| {
        let p = p.trim().trim_matches('"').to_string();
        if !p.is_empty() && !out.contains(&p) {
            out.push(p);
        }
    };
    for l in diff.lines() {
        add(l);
    }
    for l in porcelain.lines() {
        if l.len() > 3 {
            let path = &l[3..];
            add(path.rsplit(" -> ").next().unwrap_or(path));
        }
    }
    out.sort();
    out
}

// ── rotation guard ─────────────────────────────────────────────────────────────────────────

/// Field 22 (`starttime`) of `/proc/<pid>/stat`: parsed after the last `)` so a command name with spaces cannot shift it.
pub fn parse_start_ticks(stat: &str) -> Option<u64> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19)?.parse().ok()
}

pub fn proc_start_ticks(pid: u32) -> Option<u64> {
    parse_start_ticks(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// The runner-process record of a spawn.
pub fn runner_process(pid: u32, ticks: Option<u64>) -> V {
    obj(vec![
        ("pid", pv::i(pid as i64)),
        ("start_ticks", ticks.map_or(V::Null, |t| pv::i(t as i64))),
        ("start_ticks_source", s("/proc/<pid>/stat field 22")),
    ])
}

/// Whether the previous runner may be rotated away from. `probe(pid)` reads the current start ticks of a pid.
pub fn rotation_guard(doc: &V, probe: &dyn Fn(u32) -> Option<u64>) -> Result<String, String> {
    if truthy(g(doc, "inflight")) {
        let rp = g(g(doc, "inflight"), RUNNER_PROCESS_KEY);
        let state = match (pv::int(g(rp, "pid")), pv::int(g(rp, "start_ticks"))) {
            (Some(pid), Some(t)) if probe(pid as u32) == Some(t as u64) => "the recorded runner process is still running",
            (Some(_), Some(_)) => "the recorded runner process is gone but its in-flight reservation is open (reconcile first)",
            _ => "an in-flight reservation is open and its runner process was not recorded (exit unknown)",
        };
        return Err(format!("rotation refused — {state}"));
    }
    let Some(last) = items(g(doc, "attempts")).last() else {
        return Err("rotation refused — no previous attempt".into());
    };
    let exit = g(last, RUNNER_EXIT_KEY);
    if is(g(exit, "observed"), "waitpid") {
        return Ok(format!("previous runner exit observed (waitpid code={})", py_str(g(exit, "code"))));
    }
    let rp = g(last, RUNNER_PROCESS_KEY);
    match (pv::int(g(rp, "pid")), pv::int(g(rp, "start_ticks"))) {
        (Some(pid), Some(t)) => match probe(pid as u32) {
            Some(now) if now == t as u64 => Err(format!("rotation refused — runner pid {pid} is still running")),
            _ => Ok(format!("previous runner pid {pid} with start ticks {t} is gone")),
        },
        _ => Err("rotation refused — the previous runner's exit is unknown (no waitpid, no pid/start ticks)".into()),
    }
}

// ── heartbeat digest ───────────────────────────────────────────────────────────────────────

/// The progress digest of a cell: what would change if the cell progressed (identity counters, its reports and stops, the
/// brief's last event, the relay's attempt count and last end reason). Wall-clock values are not part of it.
pub fn progress_digest(identity_show: &V, brief_last: &V, attempts: &[V]) -> String {
    let last = attempts.last().cloned().unwrap_or(V::Null);
    let material = obj(vec![
        ("attempt", g(identity_show, "attempt").clone()),
        ("dispatch", g(identity_show, "dispatch").clone()),
        ("receipts", pv::i(items(g(identity_show, "receipts")).len() as i64)),
        ("accepted_reports", pv::i(items(g(identity_show, "accepted_reports")).len() as i64)),
        ("stale_reports", pv::i(items(g(identity_show, "stale_reports")).len() as i64)),
        ("checkpoint", g(identity_show, "checkpoint").clone()),
        ("brief_last", brief_last.clone()),
        ("relay_attempts", pv::i(attempts.len() as i64)),
        ("relay_last_end_reason", g(&last, "end_reason").clone()),
        ("relay_last_status", g(&last, "status").clone()),
    ]);
    format!("hb1:{}", pv::sha256_hex(pv::dumps_sorted_a(&material).as_bytes()))
}

/// The brief without its time stamps (a re-written brief with the same content is not progress).
pub fn brief_material(brief: &V) -> V {
    match brief {
        V::Object(m) => V::Object(
            m.iter()
                .filter(|(k, _)| !k.contains("utc") && !k.contains("time") && !k.ends_with("_at"))
                .map(|(k, v)| (k.clone(), brief_material(v)))
                .collect(),
        ),
        V::Array(a) => V::Array(a.iter().map(brief_material).collect()),
        other => other.clone(),
    }
}

/// One heartbeat of `--supervise-step` for a cell context: the digest of what would change if the cell progressed, handed
/// to campaign_init (the single writer decides the period, the unchanged run and the alert). Returns the writer's line.
pub fn heartbeat(
    doc: &V,
    brief: &V,
    campaign_id: &str,
    utc: &str,
    call: CampaignInit<'_>,
) -> Option<Result<String, String>> {
    let cell = cell_of(doc)?;
    let show = call(&[
        "--identity".into(),
        cell.clone(),
        "--identity-op".into(),
        "show".into(),
        "--campaign-id".into(),
        campaign_id.into(),
    ]);
    let identity = match show {
        Ok(out) => pv::loads(out.trim()).unwrap_or(V::Null),
        Err((code, msg)) => return Some(Err(format!("identity show 거절(rc={code}) — {}", msg.trim()))),
    };
    let digest = progress_digest(&identity, &brief_material(brief), items(g(doc, "attempts")));
    Some(
        call(&[
            "--identity".into(),
            cell,
            "--identity-op".into(),
            "heartbeat".into(),
            "--digest".into(),
            digest,
            "--utc".into(),
            utc.into(),
            "--campaign-id".into(),
            campaign_id.into(),
        ])
        .map_err(|(code, msg)| format!("heartbeat 거절(rc={code}) — {}", msg.trim())),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sub_write_roots::Root;

    fn j(t: &str) -> V {
        agent_runtime_support::serde_json::from_str(t).unwrap()
    }

    #[test]
    fn a_cell_context_takes_its_identity_from_the_single_writer() {
        let doc = j(r#"{"campaign_context_kind": "cell", "campaign_cell": "c1", "attempts": []}"#);
        let seen = std::cell::RefCell::new(vec![]);
        let call = |a: &[String]| -> Result<String, (i32, String)> {
            seen.borrow_mut().push(a.to_vec());
            Ok("[campaign_init] identity c1 attempt=2 dispatch=5 (initial) → campaigns/x/cells/c1/identity.jsonl\n".into())
        };
        let b = bind_dispatch(&doc, &j(r#"{"name": "r1"}"#), "do it", Some("camp"), "2026-12-09T00:00:00Z", &call).unwrap();
        assert_eq!(g(g(&b, "cell_identity"), "attempt"), &pv::i(2));
        assert_eq!(g(g(&b, "cell_identity"), "dispatch"), &pv::i(5));
        let argv = &seen.borrow()[0];
        assert!(argv.windows(2).any(|w| w[0] == "--dispatch-kind" && w[1] == "initial"));
        assert!(argv.windows(2).any(|w| w[0] == "--campaign-id" && w[1] == "camp"));
        assert!(binding_block(&b).contains("\"dispatch\": 5"));
    }

    #[test]
    fn a_writer_refusal_stops_the_hand_off_and_a_build_context_has_no_cell_identity() {
        let doc = j(r#"{"campaign_context_kind": "cell", "campaign_cell": "c1"}"#);
        let refuse = |_: &[String]| -> Result<String, (i32, String)> { Err((1, "하네스 결함 하류".into())) };
        assert!(bind_dispatch(&doc, &V::Null, "t", None, "u", &refuse).unwrap_err().contains("하네스 결함"));
        let build = j(r#"{"campaign_context_kind": "build"}"#);
        let never = |_: &[String]| -> Result<String, (i32, String)> { panic!("no call for a build context") };
        let b = bind_dispatch(&build, &V::Null, "t", None, "u", &never).unwrap();
        assert!(!truthy(g(&b, "cell_identity")));
        assert_eq!(g(&b, "task_digest"), &s(&pv::sha256_hex(b"t")));
        // No dispatch number exists outside a cell: the block asks for null, never for a value "above" that is not there.
        let block = binding_block(&b);
        assert!(block.contains("\"dispatch\": null") && !block.contains("위 값"), "{block}");
    }

    #[test]
    fn dispatch_kinds_follow_the_ledger() {
        let r2 = j(r#"{"name": "r2"}"#);
        assert_eq!(dispatch_kind(&j(r#"{"attempts": []}"#), &r2), "initial");
        let rotated = j(r#"{"attempts": [{"end_reason": "runner_unavailable", "runner": {"name": "r1"}}]}"#);
        assert_eq!(dispatch_kind(&rotated, &r2), "rotation");
        let cont = j(r#"{"attempts": [{"end_reason": "budget_exhausted", "runner": {"name": "r2"}}]}"#);
        assert_eq!(dispatch_kind(&cont, &r2), "approval");
    }

    #[test]
    fn a_report_of_another_dispatch_is_stale() {
        let b = j(r#"{"task_digest": "d1", "cell_identity": {"cell": "c1", "attempt": 1, "dispatch": 3}}"#);
        let ok = j(r#"{"task_digest_echo": "d1", "cell_identity": {"cell": "c1", "attempt": 1, "dispatch": 3}}"#);
        assert_eq!(g(&judge_report(&b, &ok), "status"), &s(ACCEPTED));
        let old = j(r#"{"task_digest_echo": "d1", "cell_identity": {"cell": "c1", "attempt": 1, "dispatch": 2}}"#);
        assert_eq!(g(&judge_report(&b, &old), "status"), &s(STALE));
        let replay = j(r#"{"task_digest_echo": "d0", "cell_identity": {"cell": "c1", "attempt": 1, "dispatch": 3}}"#);
        assert!(pv::contains_str(g(&judge_report(&b, &replay), "reasons"), "task_digest_mismatch"));
        let silent = j(r#"{"status": "completed"}"#);
        let r = judge_report(&b, &silent);
        assert!(pv::contains_str(g(&r, "reasons"), "task_digest_echo_missing"));
        assert!(pv::contains_str(g(&r, "reasons"), "cell_identity_echo_missing"));
    }

    #[test]
    fn the_writer_can_only_make_a_report_stricter() {
        let b = j(r#"{"task_digest": "d1", "cell_identity": {"cell": "c1", "attempt": 1, "dispatch": 3}}"#);
        let rep = j(r#"{"task_digest_echo": "d1", "cell_identity": {"attempt": 1, "dispatch": 3}}"#);
        let mut judged = judge_report(&b, &rep);
        let stale = |_: &[String]| -> Result<String, (i32, String)> {
            Ok("[campaign_init] identity c1 report_status=stale_report report=(1,3) current=(1,4) → x".into())
        };
        record_report(&b, &rep, &mut judged, "r.json", "u", None, &stale);
        assert_eq!(g(&judged, "status"), &s(STALE));
        let mut judged2 = judge_report(&b, &rep);
        let fail = |_: &[String]| -> Result<String, (i32, String)> { Err((1, "x".into())) };
        record_report(&b, &rep, &mut judged2, "r.json", "u", None, &fail);
        assert_eq!(g(&judged2, "status"), &s(STALE), "unrecorded is not accepted");
    }

    fn roots() -> Vec<Root> {
        vec![Root { path: "configs".into(), dir: true }, Root { path: "output/single/envs".into(), dir: true }]
    }

    #[test]
    fn write_receipt_differences_become_events() {
        let b = j(r#"{"cell_identity": {"attempt": 1, "dispatch": 2}}"#);
        let rec = j(r#"{"paths_written": ["configs/a.yaml", "configs/ghost.yaml"],
            "liveness": {"pid": 10, "start_ticks": 99, "head_before": "h0", "head_after": "h1", "attempt": 1, "dispatch": 2}}"#);
        let obs = Observed {
            head_before: Some("h0".into()),
            head_after: Some("h2".into()),
            changed: vec!["configs/a.yaml".into(), ".claude/x.md".into()],
            source: "test".into(),
        };
        let ev = compare_write_receipt(&rec, Some(&obs), &roots(), &b);
        let kinds: Vec<String> = ev.iter().map(|e| py_str(g(e, "event"))).collect();
        assert!(kinds.contains(&"head_mismatch".to_string()));
        assert!(kinds.contains(&"undeclared_write".to_string()));
        assert!(kinds.contains(&"boundary_violation".to_string()));
        assert!(kinds.contains(&"unobserved_claim".to_string()));
        for e in &ev {
            assert!(!pv::has(e, "verdict") && !pv::has(e, "status"), "an event, not a verdict");
        }
        let clean = j(r#"{"paths_written": ["configs/a.yaml"],
            "liveness": {"pid": 10, "start_ticks": 99, "head_before": "h0", "head_after": "h1", "attempt": 1, "dispatch": 2}}"#);
        let obs2 = Observed { head_before: Some("h0".into()), head_after: Some("h1".into()), changed: vec!["configs/a.yaml".into()], source: "t".into() };
        assert!(compare_write_receipt(&clean, Some(&obs2), &roots(), &b).is_empty());
        let stale_live = j(r#"{"paths_written": [], "liveness": {"pid": 1, "start_ticks": 2, "attempt": 1, "dispatch": 1}}"#);
        assert!(compare_write_receipt(&stale_live, None, &roots(), &b).iter().any(|e| is(g(e, "event"), "liveness_mismatch")));
        assert!(compare_write_receipt(&V::Null, None, &roots(), &b).iter().any(|e| is(g(e, "event"), "write_receipt_missing")));
    }

    #[test]
    fn changed_paths_join_diff_and_status() {
        let c = parse_changed("configs/a.yaml\n", " M envs/b.env\n?? docs/plan/p.md\nR  old -> configs/new.yaml\n");
        assert_eq!(c, vec!["configs/a.yaml", "configs/new.yaml", "docs/plan/p.md", "envs/b.env"]);
    }

    #[test]
    fn start_ticks_survive_a_command_name_with_spaces_and_parens() {
        let stat = "4242 (a b) c) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10";
        assert_eq!(parse_start_ticks(stat), Some(987654));
        assert!(proc_start_ticks(std::process::id()).is_some(), "the live /proc of this test process");
    }

    #[test]
    fn rotation_waits_for_an_observed_exit() {
        let probe_alive = |_: u32| Some(77u64);
        let probe_gone = |_: u32| None;
        let running = j(r#"{"inflight": {"runner_process": {"pid": 5, "start_ticks": 77}}, "attempts": []}"#);
        assert!(rotation_guard(&running, &probe_alive).unwrap_err().contains("still running"));
        let open = j(r#"{"inflight": {"dispatch_id": "x"}, "attempts": []}"#);
        assert!(rotation_guard(&open, &probe_gone).unwrap_err().contains("exit unknown"));
        let exited = j(r#"{"attempts": [{"runner_exit": {"observed": "waitpid", "code": 0}}]}"#);
        assert!(rotation_guard(&exited, &probe_alive).is_ok());
        let recorded = j(r#"{"attempts": [{"runner_process": {"pid": 5, "start_ticks": 77}}]}"#);
        assert!(rotation_guard(&recorded, &probe_alive).is_err(), "same pid, same start ticks = still that process");
        assert!(rotation_guard(&recorded, &|_| Some(78)).is_ok(), "pid reused by another process = ours is gone");
        let unknown = j(r#"{"attempts": [{"end_reason": "runner_unavailable"}]}"#);
        assert!(rotation_guard(&unknown, &probe_gone).unwrap_err().contains("unknown"));
    }

    #[test]
    fn the_progress_digest_ignores_time_and_moves_with_progress() {
        let id = j(r#"{"attempt": 1, "dispatch": 2, "receipts": [], "accepted_reports": [], "stale_reports": []}"#);
        let a = progress_digest(&id, &s("phase=x"), &[j(r#"{"end_reason": "sub_failed", "ended_utc": "t1"}"#)]);
        let b = progress_digest(&id, &s("phase=x"), &[j(r#"{"end_reason": "sub_failed", "ended_utc": "t2"}"#)]);
        assert_eq!(a, b);
        let id2 = j(r#"{"attempt": 1, "dispatch": 3, "receipts": [], "accepted_reports": [], "stale_reports": []}"#);
        assert_ne!(a, progress_digest(&id2, &s("phase=x"), &[]));
    }
}
