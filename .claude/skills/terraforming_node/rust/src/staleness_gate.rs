//! Port of `staleness_gate.py` without its attestation age axis — the deterministic trigger of the terraforming
//! conditional preflight on two axes: manifest · Flag presence and HW drift. Exit codes 0 FRESH · 4 preflight required ·
//! 2 usage/observed invalid; JSON output `sort_keys=True, indent=2`.

use crate::argp::{self, flag, store, Outcome, Spec, HELP};
use crate::bb::{self, repr as repr_str, JsonRef, OpenJson};
use agent_runtime_support::encoding;
use agent_runtime_support::serde_json::{json, Value};
use agent_runtime_support::yaml;

pub const EXIT_OK: i32 = 0;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_PREFLIGHT_REQUIRED: i32 = 4;

pub const REASON_MANIFEST_ABSENT: &str = "MANIFEST_ABSENT";
pub const REASON_FLAG_ABSENT: &str = "FLAG_ABSENT";
pub const REASON_HW_DRIFT: &str = "HW_DRIFT";
pub const REASON_MANIFEST_INVALID: &str = "MANIFEST_INVALID";
pub const REASON_OBSERVED_INVALID: &str = "OBSERVED_INVALID";
pub const REASON_FRESH: &str = "FRESH";

const HW_FIELDS: [&str; 6] = [
    "topology",
    "cpu_arch",
    "cuda_version",
    "gpus_per_node",
    "gpu_model",
    "driver_version",
];
const INTERCONNECT_FIELDS: [&str; 6] = [
    "type",
    "hca_devices",
    "gid_index",
    "socket_iface",
    "bandwidth_gbps",
    "platform_preset",
];
const NODE_FIELDS: [&str; 2] = ["role", "host"];
const NODE_COMPARE_FIELDS: [&str; 3] = ["role", "host", "driver_version"];
const IC_NOTE: &str =
    "single-node: interconnect 6필드는 HW 비교 대상 제외(분산서빙 미사용 · scan_node.evaluate_gate 와 동일 의미론)";

fn as_str(v: Option<JsonRef<'_>>) -> Option<std::borrow::Cow<'_, str>> {
    v.and_then(JsonRef::text)
}
fn plain_int(v: Option<JsonRef<'_>>) -> Option<i128> {
    match v?.number()? {
        bb::ScalarNumber::Integer(n) => Some(n),
        bb::ScalarNumber::Wide(n) => Some(n.parse().unwrap_or(if n.starts_with('-') {
            i128::MIN
        } else {
            i128::MAX
        })),
        bb::ScalarNumber::Float(_) => None,
    }
}
fn is_none(v: Option<JsonRef<'_>>) -> bool {
    v.is_none_or(JsonRef::is_null)
}
fn nonblank(v: Option<JsonRef<'_>>) -> bool {
    as_str(v).is_some_and(|s| !crate::py::strip(&s).is_empty())
}
fn ascii_all(s: &str, ok: impl Fn(char) -> bool) -> bool {
    !s.is_empty() && s.chars().all(ok)
}
fn token_ok(s: &str) -> bool {
    ascii_all(s, |c| c.is_ascii_alphanumeric() || "_.:-".contains(c))
}
fn cuda_ok(s: &str) -> bool {
    (2..=4).contains(&s.chars().count()) && s.chars().all(|c| c.is_ascii_digit())
}
fn preset_ok(s: &str) -> bool {
    let mut it = s.chars();
    matches!(it.next(), Some(c) if c.is_ascii_alphanumeric())
        && it.all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}
fn label_ok(s: &str) -> bool {
    let c: Vec<char> = s.chars().collect();
    let an = |x: char| x.is_ascii_alphanumeric();
    match c.len() {
        0 => false,
        1 => an(c[0]),
        n if n <= 63 => an(c[0]) && an(c[n - 1]) && c[1..n - 1].iter().all(|&x| an(x) || x == '-'),
        _ => false,
    }
}

fn ip_ok(s: &str) -> bool {
    if s.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let (addr, scope) = match s.split_once('%') {
        Some((a, z)) => (a, Some(z)),
        None => (s, None),
    };
    if scope.is_some_and(|z| z.is_empty() || z.contains('%')) {
        return false;
    }
    addr.parse::<std::net::Ipv6Addr>().is_ok()
}

fn valid_host(s: &str) -> bool {
    if s.is_empty() || s.chars().count() > 253 {
        return false;
    }
    if ip_ok(s) {
        return true;
    }
    let body = s.strip_suffix('.').unwrap_or(s);
    body.split('.').all(label_ok)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
    }
}

fn is_stamp_date(raw: Option<JsonRef<'_>>) -> bool {
    let Some(s) = as_str(raw) else { return false };
    let chars: Vec<_> = s.chars().collect();
    let digits = |r: std::ops::Range<usize>| -> Option<i64> {
        let mut n = 0i64;
        for &c in &chars[r] {
            n = n * 10 + crate::bb::decimal_digit(c)? as i64;
        }
        Some(n)
    };
    let ymd = if chars.len() == 10 && chars[4] == '-' && chars[7] == '-' {
        (digits(0..4), digits(5..7), digits(8..10))
    } else if chars.len() == 10 {
        if !digits(8..10).is_some_and(|h| h <= 23) {
            return false;
        }
        (digits(0..4), digits(4..6), digits(6..8))
    } else {
        return false;
    };
    let (Some(y), Some(m), Some(d)) = ymd else {
        return false;
    };
    (1..=9999).contains(&y)
        && (1..=12).contains(&m)
        && d >= 1
        && d <= days_in_month(y, m as u32) as i64
}

fn validate_document(doc: JsonRef<'_>, kind: &str, expected_topology: Option<&str>) -> Vec<String> {
    if !doc.is_object() {
        return vec!["$".into()];
    }
    let mut inv: Vec<String> = vec![];
    let tkey = if kind == "manifest" {
        "topology"
    } else {
        "topology_declared"
    };
    let topology = doc.get(tkey).or_else(|| doc.get("topology"));
    let topo = as_str(topology);
    if !matches!(topo.as_deref(), Some("single") | Some("multi")) {
        inv.push(tkey.into());
    }
    if kind == "manifest" {
        if let Some(e) = expected_topology {
            if topo.as_deref() != Some(e) {
                inv.push("topology".into());
            }
        }
    }
    for f in ["cpu_arch", "cuda_version", "gpu_model"] {
        if !nonblank(doc.get(f)) {
            inv.push(f.into());
        }
    }
    if let Some(a) = as_str(doc.get("cpu_arch")) {
        if !["aarch64", "x86_64", "amd64"].contains(&a.as_ref()) {
            inv.push("cpu_arch".into());
        }
    }
    if let Some(c) = as_str(doc.get("cuda_version")) {
        if !cuda_ok(&c) {
            inv.push("cuda_version".into());
        }
    }
    if !plain_int(doc.get("gpus_per_node")).is_some_and(|n| n >= 1) {
        inv.push("gpus_per_node".into());
    }
    if kind == "manifest" {
        match doc.get("terraforming") {
            Some(t) if t.is_object() => {
                if !is_stamp_date(t.get("scanned_at")) {
                    inv.push("terraforming.scanned_at".into());
                }
            }
            _ => inv.push("terraforming".into()),
        }
    }
    match doc.get("interconnect") {
        Some(ic) if ic.is_object() => {
            let itype = as_str(ic.get("type"));
            if !matches!(itype.as_deref(), Some("generic-ethernet") | Some("RoCE v2")) {
                inv.push("interconnect.type".into());
            }
            let hca_list = ic.get("hca_devices").and_then(JsonRef::items);
            if !hca_list.as_ref().is_some_and(|items| {
                items
                    .iter()
                    .all(|item| item.text().is_some_and(|s| token_ok(&s)))
            }) {
                inv.push("interconnect.hca_devices".into());
            }
            let gid = ic.get("gid_index");
            let scalar_ok = is_none(gid) || plain_int(gid).is_some_and(|n| n >= 0);
            let list_ok = match gid.and_then(JsonRef::items) {
                Some(l) if l.len() >= 2 => {
                    let ints: Option<Vec<i128>> = l
                        .into_iter()
                        .map(|x| plain_int(Some(x)).filter(|n| *n >= 0))
                        .collect();
                    ints.is_some_and(|v| v.windows(2).all(|w| w[0] < w[1]))
                }
                _ => false,
            };
            if gid.is_none() || !(scalar_ok || list_ok) {
                inv.push("interconnect.gid_index".into());
            }
            let sock = ic.get("socket_iface");
            if sock.is_none() || (!is_none(sock) && !as_str(sock).is_some_and(|s| token_ok(&s))) {
                inv.push("interconnect.socket_iface".into());
            }
            let bw = ic.get("bandwidth_gbps");
            let bw_ok = match bw.and_then(JsonRef::number) {
                Some(bb::ScalarNumber::Float(x)) => x.is_finite() && x >= 0.0,
                _ => is_none(bw) || plain_int(bw).is_some_and(|n| n >= 0),
            };
            if bw.is_none() || !bw_ok {
                inv.push("interconnect.bandwidth_gbps".into());
            }
            let preset = ic.get("platform_preset");
            if preset.is_none()
                || (!is_none(preset) && !as_str(preset).is_some_and(|s| preset_ok(&s)))
            {
                inv.push("interconnect.platform_preset".into());
            }
            if itype.as_deref() == Some("RoCE v2") {
                if !hca_list.is_some_and(|l| !l.is_empty()) {
                    inv.push("interconnect.hca_devices".into());
                }
                if is_none(gid) {
                    inv.push("interconnect.gid_index".into());
                }
                if is_none(sock) {
                    inv.push("interconnect.socket_iface".into());
                }
            }
        }
        _ => inv.push("interconnect".into()),
    }
    let nodes = doc.get("nodes").and_then(JsonRef::items);
    if doc.get("nodes").is_some() {
        match &nodes {
            Some(nodes) => {
                for (i, node) in nodes.iter().enumerate() {
                    if !node.is_object() {
                        inv.push(format!("nodes[{i}]"));
                        continue;
                    }
                    for f in NODE_FIELDS {
                        if !nonblank(node.get(f)) {
                            inv.push(format!("nodes[{i}].{f}"));
                        }
                    }
                    if let Some(r) = as_str(node.get("role")) {
                        if r != "main" && r != "sub" {
                            inv.push(format!("nodes[{i}].role"));
                        }
                    }
                    if let Some(h) = as_str(node.get("host")) {
                        if !valid_host(&h) {
                            inv.push(format!("nodes[{i}].host"));
                        }
                    }
                }
            }
            _ => inv.push("nodes".into()),
        }
    }
    let count = |role: &str| {
        nodes
            .iter()
            .flatten()
            .filter(|node| as_str(node.get("role")).as_deref() == Some(role))
            .count()
    };
    let top = as_str(doc.get("topology"));
    if kind == "manifest" && top.as_deref() == Some("single") {
        if let Some(n) = &nodes {
            if !n.is_empty() && count("main") != 1 {
                inv.push("nodes.roster".into());
            }
        }
    }
    if kind == "manifest"
        && top.as_deref() == Some("multi")
        && (count("main") != 1 || count("sub") < 1)
    {
        inv.push("nodes.roster".into());
    }
    inv.sort();
    inv.dedup();
    inv
}

struct Out {
    preflight_required: bool,
    reasons: Vec<String>,
    manifest_path: String,
    hw_check: String,
    drift_fields: Vec<String>,
    invalid_fields: Option<Vec<String>>,
    notes: Vec<String>,
}

impl Out {
    fn value(&self) -> Value {
        let mut d = agent_runtime_support::serde_json::Map::new();
        d.insert("drift_fields".into(), json!(self.drift_fields));
        d.insert("hw_check".into(), json!(self.hw_check));
        if let Some(i) = &self.invalid_fields {
            d.insert("invalid_fields".into(), json!(i));
        }
        d.insert("manifest_path".into(), json!(self.manifest_path));
        d.insert("notes".into(), json!(self.notes));
        d.insert("preflight_required".into(), json!(self.preflight_required));
        d.insert("reasons".into(), json!(self.reasons));
        Value::Object(d)
    }
    fn has_reason(&self, r: &str) -> bool {
        self.reasons.iter().any(|x| x == r)
    }
}

fn invalid_result(reason: &str, mut fields: Vec<String>, path: &str) -> Out {
    fields.sort();
    Out {
        preflight_required: true,
        reasons: vec![reason.into()],
        manifest_path: path.into(),
        hw_check: "blocked:invalid-input".into(),
        drift_fields: vec![],
        invalid_fields: Some(fields),
        notes: vec![],
    }
}

#[derive(PartialEq, Eq)]
enum Canon {
    S(String),
    L(Vec<String>),
    GidSequence(Vec<String>),
}

fn scalar(v: Option<JsonRef<'_>>) -> String {
    match v {
        Some(value) if value.type_name() == "bool" => value.boolean().unwrap().to_string(),
        Some(value) if !value.is_null() => crate::py::strip(&value.display()).to_owned(),
        _ => String::new(),
    }
}

struct Facts {
    top: Vec<(String, String)>,
    ic: Vec<(&'static str, Canon)>,
    nodes_present: bool,
    nodes: Vec<Vec<String>>,
}

impl Facts {
    fn get(&self, f: &str) -> &str {
        &self.top.iter().find(|(k, _)| k == f).unwrap().1
    }
}

fn hw_facts(doc: JsonRef<'_>) -> Facts {
    let mut top = vec![];
    for f in HW_FIELDS {
        let mut v = doc.get(f);
        if f == "topology" && (is_none(v) || as_str(v).is_some_and(|s| s.is_empty())) {
            v = doc.get("topology_declared");
        }
        top.push((f.to_string(), scalar(v)));
    }
    let ic_doc = doc.get("interconnect").filter(|x| x.truthy());
    let mut ic = vec![];
    for f in INTERCONNECT_FIELDS {
        let v = ic_doc.and_then(|d| d.get(f));
        let c = if f == "hca_devices" {
            let mut items: Vec<String> = v
                .and_then(JsonRef::items)
                .into_iter()
                .flatten()
                .map(|x| scalar(Some(x)))
                .collect();
            items.sort();
            Canon::L(items)
        } else if let (true, Some(items)) = (f == "gid_index", v.and_then(JsonRef::items)) {
            // Validation admits only plain integers here. Their decimal text keeps the full range.
            Canon::GidSequence(
                items
                    .into_iter()
                    .map(|item| item.integer_text().expect("validated GID integer"))
                    .collect(),
            )
        } else {
            Canon::S(scalar(v))
        };
        ic.push((f, c));
    }
    let nodes = doc.get("nodes");
    let roster = nodes
        .and_then(JsonRef::items)
        .into_iter()
        .flatten()
        .map(|n| {
            NODE_COMPARE_FIELDS
                .iter()
                .map(|f| scalar(n.get(f)))
                .collect()
        })
        .collect();
    Facts {
        top,
        ic,
        nodes_present: nodes.is_some(),
        nodes: roster,
    }
}

fn interconnect_compared(a: &Facts, o: &Facts) -> bool {
    !(a.get("topology") == "single" && o.get("topology") == "single")
}

fn diff_fields(a: &Facts, o: &Facts) -> Vec<String> {
    let mut out = vec![];
    for f in HW_FIELDS {
        if a.get(f) != o.get(f) {
            out.push(f.to_string());
        }
    }
    if interconnect_compared(a, o) {
        for (i, f) in INTERCONNECT_FIELDS.iter().enumerate() {
            if a.ic[i].1 != o.ic[i].1 {
                out.push(format!("interconnect.{f}"));
            }
        }
    }
    if a.nodes_present && o.nodes_present {
        if a.nodes.len() != o.nodes.len() {
            out.push("nodes.count".into());
        } else {
            for (idx, (an, on)) in a.nodes.iter().zip(&o.nodes).enumerate() {
                for (j, f) in NODE_COMPARE_FIELDS.iter().enumerate() {
                    if an[j] != on[j] {
                        out.push(format!("nodes[{idx}].{f}"));
                    }
                }
            }
        }
    }
    out.sort();
    out
}

fn evaluate(
    manifest: Option<JsonRef<'_>>,
    observed: Option<JsonRef<'_>>,
    manifest_path: &str,
    expected_topology: Option<&str>,
) -> Out {
    if let Some(m) = manifest {
        let inv = validate_document(m, "manifest", expected_topology);
        if !inv.is_empty() {
            return invalid_result(REASON_MANIFEST_INVALID, inv, manifest_path);
        }
    }
    if let Some(o) = observed {
        let inv = validate_document(o, "observed", None);
        if !inv.is_empty() {
            return invalid_result(REASON_OBSERVED_INVALID, inv, manifest_path);
        }
    }
    let mut reasons: Vec<String> = vec![];
    let mut notes: Vec<String> = vec![];
    let mut drift = vec![];
    let mut hw_check = "skipped:no-manifest".to_string();
    match manifest {
        None => reasons.push(REASON_MANIFEST_ABSENT.into()),
        Some(m) => {
            let t = m.get("terraforming");
            let is_true =
                |k: &str| t.and_then(|t| t.get(k)).and_then(JsonRef::boolean) == Some(true);
            if !is_true("complete") || !is_true("branch_verified") {
                reasons.push(REASON_FLAG_ABSENT.into());
            }
            match observed {
                None => hw_check = "skipped:no-observed".into(),
                Some(o) => {
                    let (af, of) = (hw_facts(m), hw_facts(o));
                    drift = diff_fields(&af, &of);
                    hw_check = "evaluated".into();
                    if !interconnect_compared(&af, &of) {
                        notes.push(IC_NOTE.into());
                    }
                    if !drift.is_empty() {
                        reasons.push(REASON_HW_DRIFT.into());
                    }
                }
            }
        }
    }
    if reasons.is_empty() {
        reasons.push(REASON_FRESH.into());
    }
    Out {
        preflight_required: reasons != [REASON_FRESH],
        reasons,
        manifest_path: manifest_path.into(),
        hw_check,
        drift_fields: drift,
        invalid_fields: None,
        notes,
    }
}

fn j(t: &str) -> Value {
    agent_runtime_support::serde_json::from_str(t).expect("fixture json")
}
fn with(base: &Value, pairs: &[(&str, Value)]) -> Value {
    let mut updated = base.clone();
    for (k, v) in pairs {
        updated[*k] = v.clone();
    }
    updated
}
fn without(base: &Value, key: &str) -> Value {
    let mut updated = base.clone();
    updated
        .as_object_mut()
        .expect("fixture object")
        .shift_remove(key);
    updated
}
fn plist(v: &[String]) -> String {
    format!(
        "[{}]",
        v.iter().map(|s| repr_str(s)).collect::<Vec<_>>().join(", ")
    )
}
fn ev(m: Option<&Value>, o: Option<&Value>) -> Out {
    evaluate(m.map(JsonRef::Native), o.map(JsonRef::Native), "", None)
}
fn json_sorted(o: &Out) -> String {
    agent_runtime_support::json::python_default(&o.value())
}

fn self_test() -> i32 {
    let mut cases: Vec<(String, bool, String)> = vec![];
    let mut chk = |n: &str, ok: bool, d: String| cases.push((n.to_string(), ok, d));
    let base = j(
        r#"{"topology": "single", "cpu_arch": "aarch64", "cuda_version": "132", "gpus_per_node": 1,
        "gpu_model": "NVIDIA GB10", "interconnect": {"type": "generic-ethernet", "hca_devices": [], "gid_index": null,
        "socket_iface": null, "bandwidth_gbps": null, "platform_preset": null}, "nodes": [],
        "terraforming": {"complete": true, "branch_verified": true, "scanned_at": "2026072000"}}"#,
    );
    let mut observed = json!({});
    for k in [
        "topology",
        "cpu_arch",
        "cuda_version",
        "gpus_per_node",
        "gpu_model",
        "interconnect",
        "nodes",
    ] {
        observed[k] = base[k].clone();
    }
    let fresh = ev(Some(&base), Some(&observed));
    chk(
        "fresh → preflight 불요",
        fresh.reasons == [REASON_FRESH] && !fresh.preflight_required,
        plist(&fresh.reasons),
    );
    chk(
        "manifest 부재 → MANIFEST_ABSENT",
        ev(None, Some(&observed)).reasons == [REASON_MANIFEST_ABSENT],
        String::new(),
    );
    let no_flag = with(
        &base,
        &[(
            "terraforming",
            j(r#"{"complete": false, "branch_verified": true, "scanned_at": "2026072000"}"#),
        )],
    );
    chk(
        "Flag 미발급 → FLAG_ABSENT",
        ev(Some(&no_flag), Some(&observed)).has_reason(REASON_FLAG_ABSENT),
        String::new(),
    );
    let drifted = ev(
        Some(&base),
        Some(&with(&observed, &[("gpus_per_node", Value::from(2))])),
    );
    chk(
        "HW 드리프트 → HW_DRIFT + 필드명 보고",
        drifted.has_reason(REASON_HW_DRIFT) && drifted.drift_fields == ["gpus_per_node"],
        plist(&drifted.drift_fields),
    );
    let roce = j(
        r#"{"type": "RoCE v2", "hca_devices": ["roceP2p1s0f1", "rocep1s0f1"], "gid_index": 3,
        "socket_iface": "enp1s0f1np1", "bandwidth_gbps": null, "platform_preset": null}"#,
    );
    let single_ic = ev(
        Some(&base),
        Some(&with(&observed, &[("interconnect", roce.clone())])),
    );
    chk(
        "single + interconnect 발산(미사용 선언 ↔ 실측 RoCE) → HW_DRIFT 미발생",
        single_ic.reasons == [REASON_FRESH]
            && single_ic.drift_fields.is_empty()
            && single_ic.hw_check == "evaluated"
            && single_ic.notes.iter().any(|n| n.contains("interconnect")),
        format!(
            "{} drift={} notes={}",
            plist(&single_ic.reasons),
            plist(&single_ic.drift_fields),
            plist(&single_ic.notes)
        ),
    );
    let plus = ev(
        Some(&base),
        Some(&with(
            &observed,
            &[
                ("interconnect", roce.clone()),
                ("gpus_per_node", Value::from(2)),
            ],
        )),
    );
    chk(
        "single interconnect 제외가 다른 HW 축을 가리지 않음",
        plus.has_reason(REASON_HW_DRIFT) && plus.drift_fields == ["gpus_per_node"],
        plist(&plus.drift_fields),
    );
    let m = ev(Some(&base), Some(&observed));
    chk(
        "single + interconnect 일치 → 제외 note 는 그대로 표기(침묵 아님)",
        m.notes.iter().any(|n| n.contains("interconnect")),
        plist(&m.notes),
    );
    let sk = ev(Some(&base), None);
    chk(
        "축 생략은 음성정직 표기",
        sk.hw_check == "skipped:no-observed",
        String::new(),
    );
    let unk = ev(
        Some(&with(
            &base,
            &[(
                "terraforming",
                j(r#"{"complete": true, "branch_verified": true, "scanned_at": "언젠가"}"#),
            )],
        )),
        Some(&observed),
    );
    chk(
        "불명 scanned_at 은 fail-closed",
        unk.reasons == [REASON_MANIFEST_INVALID]
            && unk.preflight_required
            && unk
                .invalid_fields
                .as_ref()
                .is_some_and(|f| f.iter().any(|x| x == "terraforming.scanned_at")),
        String::new(),
    );
    let roster =
        j(r#"[{"role": "main", "host": "192.0.2.10"}, {"role": "sub", "host": "192.0.2.11"}]"#);
    let obs_nn = without(&observed, "nodes");
    let inv_of = |o: &Out| o.invalid_fields.clone().unwrap_or_default();
    let inv_disp = |o: &Out| {
        o.invalid_fields
            .as_ref()
            .map_or("None".to_string(), |f| plist(f))
    };
    let active = ev(
        Some(&with(&base, &[("nodes", roster.clone())])),
        Some(&obs_nn),
    );
    chk(
        "single + sub-control 로스터 → 유효(HW 축 도달)",
        active.reasons == [REASON_FRESH] && active.hw_check == "evaluated",
        format!("{} hw={}", plist(&active.reasons), active.hw_check),
    );
    chk(
        "single dormant(nodes:[]) → 여전히 유효",
        ev(Some(&base), Some(&observed)).reasons == [REASON_FRESH],
        String::new(),
    );
    let main_only = ev(
        Some(&with(
            &base,
            &[("nodes", j(r#"[{"role": "main", "host": "192.0.2.10"}]"#))],
        )),
        Some(&obs_nn),
    );
    chk(
        "★single main 단독 로스터(서브 미등록) → 유효 · HW 축 도달",
        main_only.reasons == [REASON_FRESH] && main_only.hw_check == "evaluated",
        format!(
            "{} hw={} inv={}",
            plist(&main_only.reasons),
            main_only.hw_check,
            inv_disp(&main_only)
        ),
    );
    let no_main = ev(
        Some(&with(
            &base,
            &[("nodes", j(r#"[{"role": "sub", "host": "192.0.2.11"}]"#))],
        )),
        Some(&obs_nn),
    );
    chk(
        "single 로스터에 main 부재 → nodes.roster fail-closed",
        no_main.reasons == [REASON_MANIFEST_INVALID]
            && inv_of(&no_main).iter().any(|x| x == "nodes.roster"),
        inv_disp(&no_main),
    );
    let two = ev(
        Some(&with(
            &base,
            &[(
                "nodes",
                j(
                    r#"[{"role": "main", "host": "192.0.2.10"}, {"role": "main", "host": "192.0.2.11"}]"#,
                ),
            )],
        )),
        Some(&obs_nn),
    );
    chk(
        "single 로스터 main 중복 → nodes.roster fail-closed",
        inv_of(&two).iter().any(|x| x == "nodes.roster"),
        inv_disp(&two),
    );
    let multi_ok = ev(
        Some(&with(
            &base,
            &[
                ("topology", Value::from("multi")),
                ("nodes", roster.clone()),
            ],
        )),
        None,
    );
    chk(
        "multi 정상 로스터 → 유효(규칙 불변)",
        multi_ok.reasons == [REASON_FRESH],
        plist(&multi_ok.reasons),
    );
    let multi_no_sub = ev(
        Some(&with(
            &base,
            &[
                ("topology", Value::from("multi")),
                ("nodes", j(r#"[{"role": "main", "host": "192.0.2.10"}]"#)),
            ],
        )),
        None,
    );
    chk(
        "multi 로스터에 sub 부재 → fail-closed(완화되지 않음)",
        inv_of(&multi_no_sub).iter().any(|x| x == "nodes.roster"),
        inv_disp(&multi_no_sub),
    );
    let ma = with(
        &base,
        &[
            ("topology", Value::from("multi")),
            ("nodes", roster.clone()),
        ],
    );
    let mo = with(&obs_nn, &[("topology", Value::from("multi"))]);
    let mic = ev(
        Some(&ma),
        Some(&with(&mo, &[("interconnect", roce.clone())])),
    );
    let mut want = vec![
        "interconnect.gid_index",
        "interconnect.hca_devices",
        "interconnect.socket_iface",
        "interconnect.type",
    ];
    want.sort();
    let mut got: Vec<&str> = mic.drift_fields.iter().map(|s| s.as_str()).collect();
    got.sort();
    got.dedup();
    chk(
        "multi + interconnect 발산 → 여전히 HW_DRIFT(4필드 보고)",
        mic.has_reason(REASON_HW_DRIFT)
            && got == want
            && !mic.notes.iter().any(|n| n.contains("interconnect")),
        format!("{} notes={}", plist(&mic.drift_fields), plist(&mic.notes)),
    );
    chk(
        "multi + interconnect 일치 → FRESH",
        ev(Some(&ma), Some(&mo)).reasons == [REASON_FRESH],
        String::new(),
    );
    let mixed = ev(
        Some(&base),
        Some(&with(
            &observed,
            &[
                ("topology", Value::from("multi")),
                ("interconnect", roce.clone()),
            ],
        )),
    );
    chk(
        "topology 갈림(single 선언 ↔ multi 관측) → 제외 미적용·fail-closed",
        mixed.has_reason(REASON_HW_DRIFT)
            && mixed.drift_fields.iter().any(|x| x == "topology")
            && mixed.drift_fields.iter().any(|x| x == "interconnect.type"),
        plist(&mixed.drift_fields),
    );
    let drv_att = with(&base, &[("driver_version", Value::from("580.159.03"))]);
    let drv_top = ev(
        Some(&drv_att),
        Some(&with(
            &observed,
            &[("driver_version", Value::from("580.173.02"))],
        )),
    );
    chk(
        "top-level driver bump → HW_DRIFT + 필드명 보고",
        drv_top.has_reason(REASON_HW_DRIFT) && drv_top.drift_fields == ["driver_version"],
        plist(&drv_top.drift_fields),
    );
    let drv_same = ev(
        Some(&drv_att),
        Some(&with(
            &observed,
            &[("driver_version", Value::from("580.159.03"))],
        )),
    );
    chk(
        "driver 일치 → 드리프트 아님(비교가 실제로 물린다의 음성 대조)",
        drv_same.reasons == [REASON_FRESH],
        plist(&drv_same.reasons),
    );
    let rdrv = j(
        r#"[{"role": "main", "host": "192.0.2.10", "driver_version": "580.159.03"},
        {"role": "sub", "host": "192.0.2.11", "driver_version": "580.159.03"}]"#,
    );
    let rbump = j(
        r#"[{"role": "main", "host": "192.0.2.10", "driver_version": "580.159.03"},
        {"role": "sub", "host": "192.0.2.11", "driver_version": "580.173.02"}]"#,
    );
    let nd = ev(
        Some(&with(&base, &[("nodes", rdrv.clone())])),
        Some(&with(&observed, &[("nodes", rbump)])),
    );
    chk(
        "서브 driver bump → nodes[1].driver_version HW_DRIFT",
        nd.has_reason(REASON_HW_DRIFT) && nd.drift_fields == ["nodes[1].driver_version"],
        plist(&nd.drift_fields),
    );
    let one = ev(
        Some(&with(&base, &[("nodes", rdrv)])),
        Some(&with(&observed, &[("nodes", roster)])),
    );
    chk(
        "한쪽만 driver_version 보유 → 무드리프트가 아니라 드리프트(침묵 폴드 금지)",
        one.drift_fields == ["nodes[0].driver_version", "nodes[1].driver_version"],
        plist(&one.drift_fields),
    );
    let twice: Vec<String> = (0..2)
        .map(|_| json_sorted(&ev(Some(&base), Some(&observed))))
        .collect();
    chk(
        "결정론(동일 입력 → 동일 출력)",
        twice[0] == twice[1],
        String::new(),
    );
    let failed = cases.iter().filter(|c| !c.1).count();
    for (name, ok, detail) in &cases {
        let tail = if detail.is_empty() {
            String::new()
        } else {
            format!(" — {detail}")
        };
        println!("{} {name}{tail}", if *ok { "PASS" } else { "FAIL" });
    }
    println!("--- {}/{} PASS", cases.len() - failed, cases.len());
    if failed == 0 {
        EXIT_OK
    } else {
        1
    }
}

pub static SPEC: Spec = Spec {
    prog: "staleness_gate.sh",
    usage: include_str!("../help/staleness_gate.usage"),
    help: include_str!("../help/staleness_gate.help"),
    args: &[
        HELP,
        store(&["--topology"]).choices(&["single", "multi"]),
        store(&["--repo"]),
        store(&["--observed"]),
        flag(&["--json"]),
        flag(&["--self-test"]),
    ],
    subs: None,
};

fn pjoin(a: &str, b: &str) -> String {
    if a.is_empty() || a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

fn print_json(o: &Out) {
    println!("{}", agent_runtime_support::json::pretty(&o.value()));
}

pub fn main(args: &[String]) -> i32 {
    let a = match argp::parse(&SPEC, args) {
        Outcome::Ok(p) => p,
        Outcome::Exit(c) => return c,
    };
    if a.flag(5) {
        return self_test();
    }
    let Some(topology) = a.text(1) else {
        eprintln!(
            "usage: --topology single|multi 필요(브랜치 추론 ✗ — 토폴로지는 manifest 통로 선택자)"
        );
        return EXIT_USAGE;
    };
    let repo = a.text(2).unwrap_or(".");
    let path = pjoin(&pjoin(&pjoin(repo, "output"), topology), "manifest.yaml");
    let mut manifest = None;
    if std::path::Path::new(&path).is_file() {
        let loaded = match std::fs::read(&path) {
            Ok(b) => yaml::from_slice(&b).map_err(|e| e.to_string()),
            Err(e) => Err(crate::pathfmt::os_error(&e, &path)),
        };
        manifest = Some(match loaded {
            Ok(Value::Null) => json!([]),
            Ok(v) => v,
            Err(m) => {
                eprintln!("manifest 판독 실패: {m}");
                json!([])
            }
        });
    }
    let mut observed = None;
    if let Some(op) = a.text(3).filter(|s| !s.is_empty()) {
        if !std::path::Path::new(op).is_file() {
            let mut r = invalid_result(REASON_OBSERVED_INVALID, vec!["$".into()], &path);
            r.notes = vec![format!("observed 경로가 regular file이 아님: {op}")];
            print_json(&r);
            return EXIT_USAGE;
        }
        let loaded = match std::fs::read(op) {
            Ok(b) => encoding::decode_utf8(&b)
                .map_err(|e| e.to_string())
                .and_then(|t| {
                    OpenJson::parse(&crate::agent_control::pyhelp::file_text(t))
                        .map_err(|e| e.to_string())
                }),
            Err(e) => Err(crate::pathfmt::os_error(&e, op)),
        };
        match loaded {
            Ok(v) if v.as_ref().is_null() => observed = Some(OpenJson::Native(json!([]))),
            Ok(v) => observed = Some(v),
            Err(m) => {
                let mut r = invalid_result(REASON_OBSERVED_INVALID, vec!["$".into()], &path);
                r.notes = vec![format!("observed JSON 판독 실패: {m}")];
                print_json(&r);
                return EXIT_USAGE;
            }
        }
    }
    let r = evaluate(
        manifest.as_ref().map(JsonRef::Native),
        observed.as_ref().map(OpenJson::as_ref),
        &path,
        Some(topology),
    );
    print_json(&r);
    if r.has_reason(REASON_OBSERVED_INVALID) {
        return EXIT_USAGE;
    }
    if r.preflight_required {
        EXIT_PREFLIGHT_REQUIRED
    } else {
        EXIT_OK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> i32 {
        main(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn retired_age_options_are_usage_errors() {
        assert_eq!(
            run(&["--topology", "single", "--now", "2026-07-25"]),
            EXIT_USAGE
        );
        assert_eq!(
            run(&["--topology", "single", "--max-age-days", "30"]),
            EXIT_USAGE
        );
        assert_eq!(
            run(&["--topology", "single", "--now=2026-07-25"]),
            EXIT_USAGE
        );
    }

    #[test]
    fn self_test_passes() {
        assert_eq!(run(&["--self-test"]), EXIT_OK);
    }

    #[test]
    fn a_stamp_date_is_a_calendar_day_or_a_day_and_hour() {
        for good in [
            "2026-07-20",
            "2024-02-29",
            "2026-12-31",
            "2026072000",
            "2026072023",
        ] {
            assert!(is_stamp_date(Some(JsonRef::Native(&json!(good)))), "{good}");
        }
        for bad in [
            "2026-02-30",
            "2025-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026072024",
            "2026130100",
            "2026-7-20",
            "20260720",
        ] {
            assert!(!is_stamp_date(Some(JsonRef::Native(&json!(bad)))), "{bad}");
        }
        assert!(!is_stamp_date(None));
        assert!(!is_stamp_date(Some(JsonRef::Native(&json!(2026)))));
    }
}
