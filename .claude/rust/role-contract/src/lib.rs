//! Shared native policy for the topology-axis node contract. Verdicts keep the
//! original decision codes, provenance and field order.

use agent_runtime_support::repr_text::exact::{repr_str, repr_value as repr};
use agent_runtime_support::serde_json::{json, Number, Value};
use std::path::{Path, PathBuf};

pub mod build_method;
pub mod campaign;
pub mod env_file_mode;
pub mod env_secret;
pub mod identity;
pub mod load;
pub mod manifest_gate;
pub mod manifest_gate_cli;
pub mod manifest_self_test;
pub mod native_install;
pub mod pyprofile;
pub mod scan_node;
pub mod scan_node_files;
pub mod scan_node_fixture;
pub mod scan_node_manifest;
pub mod scan_node_probe;
pub mod scan_node_selftest;
pub mod self_test;
pub mod source_identity;
pub mod sub_assembly;
pub mod topology;
pub mod topology_cli;
pub mod turn_budget;
#[rustfmt::skip]
pub mod topology_doc;

pub const EXIT_OK: i32 = 0;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_CONTRACT_VIOLATION: i32 = 5;

pub const TOPOLOGIES: [&str; 2] = ["single", "multi"];
pub const SUB_MODES: [&str; 2] = ["a2a-agent", "ray-worker"];
pub const MAIN_ROLE: &str = "main";
pub const SUB_ROLE: &str = "sub";
pub const HINT_PUBLISHER_SKILL: &str = "hint-publisher";
pub const WIKI_DESK_SKILL: &str = "wiki-desk";
pub const FIELDS: [&str; 6] = [
    "sub_mode",
    "rank",
    "identity_authority",
    "delivery_plane",
    "tool_plane",
    "topology",
];
const DELIVERY_PLANE_SUB_MODES: [&str; 1] = ["ray-worker"];
/// The `evaluate --field` that reads the manifest pair of the two topologies instead of one manifest (plan_26112012 #2b).
pub const SUB_WORKSPACE_SHARED: &str = "sub_workspace_shared";
/// The source of every [`sub_workspace_shared`] verdict.
pub const SUB_WORKSPACE_SHARED_SOURCE: &str = "measured:manifest-pair";
/// The `--field` choices of `evaluate`: the one-manifest [`FIELDS`] of the source, then the manifest-pair field.
pub const EVALUATE_FIELDS: [&str; 7] = [
    FIELDS[0],
    FIELDS[1],
    FIELDS[2],
    FIELDS[3],
    FIELDS[4],
    FIELDS[5],
    SUB_WORKSPACE_SHARED,
];

fn sub_mode_by_topology(topology: &str) -> &'static str {
    match topology {
        "single" => "a2a-agent",
        _ => "ray-worker",
    }
}

fn identity_authority_by_topology(topology: &str) -> &'static str {
    match topology {
        "single" => "ssh-endpoint-auth-and-manifest-role",
        _ => "manifest-rank-and-role",
    }
}

fn tool_plane_by_sub_mode(sub_mode: &str) -> &'static [&'static str] {
    match sub_mode {
        "a2a-agent" => &[
            "vllm-recipe-explorer",
            "adversarial-benchmark",
            "upstream-version-watch",
            HINT_PUBLISHER_SKILL,
            WIKI_DESK_SKILL,
        ],
        _ => &[WIKI_DESK_SKILL],
    }
}

// Match the established truthiness of manifest fields and overrides.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

fn is_str_in(value: &Value, vocabulary: &[&str]) -> bool {
    value
        .as_str()
        .is_some_and(|text| vocabulary.contains(&text))
}

fn list_repr(items: &[&str]) -> String {
    repr(&json!(items))
}

/// A `ContractViolation(code, message, field)`; `args == (message,)`.
#[derive(Clone, Debug, PartialEq)]
pub struct ContractViolation {
    pub code: &'static str,
    pub message: String,
    pub field: Option<&'static str>,
    /// The owner's own call chain to the `raise`, outermost first: each entry is a function of `node_role_contract.py` and the line it was
    /// executing (the call to the next entry, or the `raise` for the last). Source-mapping data of the original, not a native stack.
    pub trace: Vec<Site>,
}

/// A function of the original owner file and the line of it that was executing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Site {
    pub function: &'static str,
    pub line: u32,
}

/// Where a logical frame's file lives: the owner file itself, the `yaml` package, or a frozen standard-library module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameRoot {
    Owner,
    Yaml,
    Frozen,
}

/// One entry of the logical source-compatibility traceback: `file` is relative to its root (`node_role_contract.py`, `yaml/parser.py`,
/// `<frozen posixpath>`), `line` the line that frame was executing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFrame {
    pub root: FrameRoot,
    pub file: &'static str,
    pub line: u32,
    pub function: &'static str,
}

/// The file of the owner module the logical frames name.
pub const OWNER_FILE: &str = "node_role_contract.py";

fn owner_frames(trace: &[Site]) -> Vec<SourceFrame> {
    trace
        .iter()
        .map(|site| SourceFrame {
            root: FrameRoot::Owner,
            file: OWNER_FILE,
            line: site.line,
            function: site.function,
        })
        .collect()
}

impl ContractViolation {
    fn new(
        code: &'static str,
        message: String,
        field: Option<&'static str>,
        raised_at: Site,
    ) -> ContractViolation {
        ContractViolation {
            code,
            message,
            field,
            trace: vec![raised_at],
        }
    }

    /// The violation propagating out of a call made at `line` of `function`.
    fn called_from(mut self, function: &'static str, line: u32) -> ContractViolation {
        self.trace.insert(0, Site { function, line });
        self
    }

    /// The logical traceback of the owner's frames this violation passed through.
    pub fn frames(&self) -> Vec<SourceFrame> {
        owner_frames(&self.trace)
    }

    /// `as_dict()`: `{"code", "message", "field"}`.
    pub fn as_dict(&self) -> Value {
        json!({"code": self.code, "message": self.message, "field": self.field})
    }
}

/// A `{"value": ..., "source": ...}` verdict.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub value: Value,
    pub source: String,
}

impl Verdict {
    fn text(value: &str, source: &str) -> Verdict {
        Verdict {
            value: Value::from(value),
            source: source.into(),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({"value": self.value, "source": self.source})
    }

    /// The text of `value` when it is a string.
    pub fn value_text(&self) -> Option<&str> {
        self.value.as_str()
    }
}

type Outcome<T> = Result<T, ContractViolation>;

fn topology_text(topology: &Value) -> &'static str {
    // only called after `assert_topology` accepted the value, so it is one of the two vocabulary words
    if topology.as_str() == Some("single") {
        "single"
    } else {
        "multi"
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// the ten functions

/// `assert_topology(topology)`: the caller's own object comes back (the service names it as an alias of the argument).
pub fn assert_topology(topology: &Value) -> Outcome<()> {
    if is_str_in(topology, &TOPOLOGIES) {
        return Ok(());
    }
    Err(ContractViolation::new(
        "TOPOLOGY_UNKNOWN",
        format!(
            "topology={} 는 선언 어휘 {} 밖이다 — 토폴로지는 인터뷰로만 확정된다(브랜치 추론 ✗ · SKILL.md §0.5.3).",
            repr(topology),
            list_repr(&TOPOLOGIES)
        ),
        Some("topology"),
        Site {
            function: "assert_topology",
            line: 118,
        },
    ))
}

/// `resolve_sub_mode(topology, declared=None)`.
pub fn resolve_sub_mode(topology: &Value, declared: &Value) -> Outcome<Verdict> {
    assert_topology(topology).map_err(|e| e.called_from("resolve_sub_mode", 128))?;
    let derived = sub_mode_by_topology(topology_text(topology));
    let strip = |c: char| c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}');
    let unset = declared.is_null()
        || declared
            .as_str()
            .is_some_and(|text| text.trim_matches(strip).is_empty());
    if unset {
        return Ok(Verdict::text(derived, "derived-from-topology"));
    }
    let Some(text) = declared.as_str() else {
        return Err(ContractViolation::new(
            "SUB_MODE_UNKNOWN",
            format!(
                "nodes[sub].sub_mode 는 문자열이어야 한다(got {}).",
                repr(declared)
            ),
            Some("nodes[sub].sub_mode"),
            Site {
                function: "resolve_sub_mode",
                line: 133,
            },
        ));
    };
    let stripped = text.trim_matches(strip);
    if !SUB_MODES.contains(&stripped) {
        return Err(ContractViolation::new(
            "SUB_MODE_UNKNOWN",
            format!(
                "nodes[sub].sub_mode={} 는 어휘 {} 밖이다.",
                repr_str(stripped),
                list_repr(&SUB_MODES)
            ),
            Some("nodes[sub].sub_mode"),
            Site {
                function: "resolve_sub_mode",
                line: 139,
            },
        ));
    }
    if stripped != derived {
        return Err(ContractViolation::new(
            "SUB_MODE_TOPOLOGY_CONFLICT",
            format!(
                "topology={} 는 sub_mode={} 를 함의하는데 선언은 {} 이다 — 불변식 A 위반(한 스킴의 role:sub 로 두 정체성을 덮지 않는다).",
                topology_text(topology),
                derived,
                repr_str(stripped)
            ),
            Some("nodes[sub].sub_mode"),
            Site {
                function: "resolve_sub_mode",
                line: 144,
            },
        ));
    }
    Ok(Verdict {
        value: Value::from(stripped),
        source: "declared-and-agrees".into(),
    })
}

fn node_role(node: &Value) -> Option<&Value> {
    node.as_object()
        .map(|map| map.get("role").unwrap_or(&Value::Null))
}

// Rank compares numeric roles the way the original did, including bools and
// integral floats. Convert the float to i128 only after checking it is integral.
// All native integer roles fit in i128, so a saturated float can never match.
fn role_eq(left: &Value, right: &Value) -> bool {
    let integer = |n: &Number| {
        n.as_i64()
            .map(i128::from)
            .or_else(|| n.as_u64().map(i128::from))
    };
    let int_float_eq = |i: i128, f: f64| f.fract() == 0.0 && f as i128 == i;
    let bool_number_eq = |b: bool, n: &Number| {
        let b = i128::from(b);
        integer(n).map_or_else(
            || n.as_f64().is_some_and(|f| int_float_eq(b, f)),
            |i| i == b,
        )
    };
    match (left, right) {
        (Value::Bool(b), Value::Number(n)) | (Value::Number(n), Value::Bool(b)) => {
            bool_number_eq(*b, n)
        }
        (Value::Number(a), Value::Number(b)) => match (integer(a), integer(b)) {
            (Some(a), Some(b)) => a == b,
            (Some(i), None) => b.as_f64().is_some_and(|f| int_float_eq(i, f)),
            (None, Some(i)) => a.as_f64().is_some_and(|f| int_float_eq(i, f)),
            (None, None) => a == b,
        },
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| role_eq(x, y))
        }
        _ => left == right,
    }
}

fn indexes_with_role(nodes: &[Value], role: &Value) -> Vec<usize> {
    nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node_role(node).is_some_and(|r| role_eq(r, role)))
        .map(|(index, _)| index)
        .collect()
}

/// `resolve_rank(topology, nodes, role)`: the index of the one node with that role (multi only).
pub fn resolve_rank(topology: &Value, nodes: &Value, role: &Value) -> Outcome<Verdict> {
    assert_topology(topology).map_err(|e| e.called_from("resolve_rank", 162))?;
    if topology_text(topology) == "single" {
        return Ok(Verdict {
            value: Value::Null,
            source: "not-applicable:single-a2a-agent".into(),
        });
    }
    let Some(items) = nodes.as_array().filter(|items| !items.is_empty()) else {
        return Err(ContractViolation::new(
            "RANK_UNRESOLVED",
            "topology=multi 인데 nodes[] 가 비었다 — rank 를 해소할 수 없다.".to_string(),
            Some("nodes"),
            Site {
                function: "resolve_rank",
                line: 167,
            },
        ));
    };
    let hits = indexes_with_role(items, role);
    if hits.is_empty() {
        return Err(ContractViolation::new(
            "RANK_UNRESOLVED",
            format!(
                "nodes[] 에 role={} 항목이 없다 — rank 를 해소할 수 없다.",
                repr(role)
            ),
            Some("nodes"),
            Site {
                function: "resolve_rank",
                line: 174,
            },
        ));
    }
    if hits.len() > 1 {
        return Err(ContractViolation::new(
            "RANK_AMBIGUOUS_ROLE",
            format!(
                "nodes[] 에 role={} 이 {}개다 — rank·node_id 가 겹친다. N>2 는 유일 슬러그가 필요하며 어휘 확장은 node_role_contract·scan_node·node_identity 세 곳이 함께 바뀐다.",
                repr(role),
                hits.len()
            ),
            Some("nodes"),
            Site {
                function: "resolve_rank",
                line: 183,
            },
        ));
    }
    Ok(Verdict {
        value: Value::from(hits[0]),
        source: "manifest-nodes-index".into(),
    })
}

/// `identity_authority(topology)`.
pub fn identity_authority(topology: &Value) -> Outcome<Verdict> {
    assert_topology(topology).map_err(|e| e.called_from("identity_authority", 196))?;
    Ok(Verdict::text(
        identity_authority_by_topology(topology_text(topology)),
        "constitution-invariant-A",
    ))
}

fn unknown_sub_mode(sub_mode: &Value, raised_at: Site) -> ContractViolation {
    ContractViolation::new(
        "SUB_MODE_UNKNOWN",
        format!(
            "sub_mode={} 는 어휘 {} 밖이다.",
            repr(sub_mode),
            list_repr(&SUB_MODES)
        ),
        Some("nodes[sub].sub_mode"),
        raised_at,
    )
}

/// `delivery_plane(topology, sub_mode)`.
pub fn delivery_plane(topology: &Value, sub_mode: &Value) -> Outcome<Verdict> {
    assert_topology(topology).map_err(|e| e.called_from("delivery_plane", 208))?;
    if !is_str_in(sub_mode, &SUB_MODES) {
        return Err(unknown_sub_mode(
            sub_mode,
            Site {
                function: "delivery_plane",
                line: 210,
            },
        ));
    }
    let mode = sub_mode.as_str().unwrap_or_default();
    let active = DELIVERY_PLANE_SUB_MODES.contains(&mode);
    Ok(Verdict::text(
        if active { "active" } else { "dormant" },
        &format!("sub-mode:{mode}"),
    ))
}

/// `tool_plane(topology, sub_mode)`: the runtime skills the sub receives.
pub fn tool_plane(topology: &Value, sub_mode: &Value) -> Outcome<Verdict> {
    assert_topology(topology).map_err(|e| e.called_from("tool_plane", 251))?;
    if !is_str_in(sub_mode, &SUB_MODES) {
        return Err(unknown_sub_mode(
            sub_mode,
            Site {
                function: "tool_plane",
                line: 253,
            },
        ));
    }
    let mode = sub_mode.as_str().unwrap_or_default();
    Ok(Verdict {
        value: Value::Array(
            tool_plane_by_sub_mode(mode)
                .iter()
                .map(|skill| Value::from(*skill))
                .collect(),
        ),
        source: format!("sub-mode:{mode}"),
    })
}

/// `sub_workspace_shared(single, multi)` over the two loaded topology manifests (`None` = absent or unreadable), plan_26112012 #2b:
/// `shared` when each registers exactly one `role: sub` node and their `node_id` and `work_dir` are both equal (one sub workspace, so
/// one `envs/.env` for both topologies), `distinct` when either differs, `unknown` when a manifest is missing or its sub, `node_id`
/// or `work_dir` is missing, empty, not a string or not one. The host is not compared (single reaches the sub by its management
/// hostname, multi by its RoCE address). The verdict carries no value of the manifests (no path, no name).
pub fn sub_workspace_shared(single: Option<&Value>, multi: Option<&Value>) -> Verdict {
    fn sub_identity(doc: Option<&Value>) -> Option<(&str, &str)> {
        let nodes = doc?.get("nodes")?.as_array()?;
        let mut subs = nodes
            .iter()
            .filter(|node| node_role(node).and_then(Value::as_str) == Some(SUB_ROLE));
        let (Some(sub), None) = (subs.next(), subs.next()) else {
            return None;
        };
        let text = |key| sub.get(key)?.as_str().filter(|value| !value.is_empty());
        Some((text("node_id")?, text("work_dir")?))
    }
    let value = match (sub_identity(single), sub_identity(multi)) {
        (Some(one), Some(other)) if one == other => "shared",
        (Some(_), Some(_)) => "distinct",
        _ => "unknown",
    };
    Verdict::text(value, SUB_WORKSPACE_SHARED_SOURCE)
}

/// `sub_self_publishes(topology, sub_mode=None)`: `hint-publisher` is in the tool plane.
pub fn sub_self_publishes(topology: &Value, sub_mode: &Value) -> Outcome<Verdict> {
    assert_topology(topology).map_err(|e| e.called_from("sub_self_publishes", 267))?;
    let derived;
    let mode = if sub_mode.is_null() {
        derived = Value::from(sub_mode_by_topology(topology_text(topology)));
        &derived
    } else {
        sub_mode
    };
    let plane = tool_plane(topology, mode).map_err(|e| e.called_from("sub_self_publishes", 269))?;
    let publishes = plane.value.as_array().is_some_and(|items| {
        items
            .iter()
            .any(|item| item.as_str() == Some(HINT_PUBLISHER_SKILL))
    });
    Ok(Verdict {
        value: Value::Bool(publishes),
        source: format!(
            "derived:tool_plane({},{})",
            topology_text(topology),
            mode.as_str().unwrap_or_default()
        ),
    })
}

/// The verdicts of [`evaluate_manifest`]; every field is the one the source's result dictionary holds.
#[derive(Clone, Debug)]
pub struct Evaluation {
    topology: Value,
    sub_present: bool,
    sub_mode: Option<Verdict>,
    rank: Option<Verdict>,
    identity_authority: Option<Verdict>,
    delivery_plane: Verdict,
    tool_plane: Verdict,
    notes: Vec<String>,
    violations: Vec<ContractViolation>,
}

impl Evaluation {
    pub fn topology(&self) -> &Value {
        &self.topology
    }
    pub fn sub_present(&self) -> bool {
        self.sub_present
    }
    pub fn sub_mode(&self) -> Option<&Verdict> {
        self.sub_mode.as_ref()
    }
    pub fn rank(&self) -> Option<&Verdict> {
        self.rank.as_ref()
    }
    pub fn identity_authority(&self) -> Option<&Verdict> {
        self.identity_authority.as_ref()
    }
    pub fn delivery_plane(&self) -> &Verdict {
        &self.delivery_plane
    }
    pub fn tool_plane(&self) -> &Verdict {
        &self.tool_plane
    }
    pub fn notes(&self) -> &[String] {
        &self.notes
    }
    pub fn violations(&self) -> &[ContractViolation] {
        &self.violations
    }

    /// The result dictionary in the source's key order.
    pub fn to_value(&self) -> Value {
        json!({
            "topology": self.topology,
            "sub_present": self.sub_present,
            "sub_mode": self.sub_mode.as_ref().map(Verdict::to_value),
            "rank": self.rank.as_ref().map(Verdict::to_value),
            "identity_authority": self.identity_authority.as_ref().map(Verdict::to_value),
            "delivery_plane": self.delivery_plane.to_value(),
            "tool_plane": self.tool_plane.to_value(),
            "notes": self.notes,
            "violations": self.violations.iter().map(ContractViolation::as_dict).collect::<Vec<_>>(),
        })
    }
}

/// `evaluate_manifest(doc, topology=None, role="sub")`: never raises; violations are collected.
pub fn evaluate_manifest(doc: &Value, topology: &Value, role: &Value) -> Evaluation {
    let topo = if truthy(topology) {
        topology.clone()
    } else {
        doc.get("topology").cloned().unwrap_or(Value::Null)
    };
    let mut out = Evaluation {
        topology: topo.clone(),
        sub_present: false,
        sub_mode: None,
        rank: None,
        identity_authority: None,
        delivery_plane: Verdict::text("dormant", "fail-closed:unevaluated"),
        tool_plane: Verdict {
            value: Value::Array(Vec::new()),
            source: "fail-closed:unevaluated".into(),
        },
        notes: Vec::new(),
        violations: Vec::new(),
    };
    if let Err(violation) = assert_topology(&topo) {
        out.violations.push(violation);
        return out;
    }
    out.identity_authority = identity_authority(&topo).ok();
    let nodes = doc.get("nodes").and_then(Value::as_array);
    let sub = nodes.and_then(|items| {
        items
            .iter()
            .find(|node| node_role(node).and_then(Value::as_str) == Some(SUB_ROLE))
    });
    out.sub_present = sub.is_some();
    if let Some(nodes) = nodes {
        let main_hits = indexes_with_role(nodes, &Value::from(MAIN_ROLE));
        if main_hits.len() == 1 && main_hits[0] != 0 && topology_text(&topo) == "multi" {
            out.notes.push(format!(
                "nodes[] 의 role:main 이 인덱스 {} 다(관례상 head=rank 0). rank 는 인덱스 그대로 부여된다.",
                main_hits[0]
            ));
        }
    }
    let Some(sub) = sub else {
        out.delivery_plane = Verdict::text("dormant", "no-sub-registered");
        out.tool_plane = Verdict {
            value: Value::Array(Vec::new()),
            source: "no-sub-registered".into(),
        };
        out.rank = Some(Verdict {
            value: Value::Null,
            source: "not-applicable:no-sub-registered".into(),
        });
        return out;
    };
    let declared = sub.get("sub_mode").unwrap_or(&Value::Null);
    match resolve_sub_mode(&topo, declared) {
        Ok(verdict) => out.sub_mode = Some(verdict),
        Err(violation) => {
            out.violations.push(violation);
            return out;
        }
    }
    let mode_value = out
        .sub_mode
        .as_ref()
        .map(|v| v.value.clone())
        .unwrap_or(Value::Null);
    match resolve_rank(&topo, doc.get("nodes").unwrap_or(&Value::Null), role) {
        Ok(verdict) => out.rank = Some(verdict),
        Err(violation) => out.violations.push(violation),
    }
    match delivery_plane(&topo, &mode_value) {
        Ok(verdict) => out.delivery_plane = verdict,
        Err(violation) => out.violations.push(violation),
    }
    match tool_plane(&topo, &mode_value) {
        Ok(verdict) => out.tool_plane = verdict,
        Err(violation) => out.violations.push(violation),
    }
    out
}

/// The lexical manifest path under the requested topology.
pub fn manifest_path_for(repo: &Path, topology: impl AsRef<Path>) -> PathBuf {
    repo.join("output").join(topology).join("manifest.yaml")
}
