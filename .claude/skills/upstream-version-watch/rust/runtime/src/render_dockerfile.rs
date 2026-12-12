//! `render_dockerfile.py`, unit A: the manifest-driven env files (`--nccl-envfile`, `--cluster-envfile`), the delivery-lane materializers
//! (`--materialize-configs`, `--materialize-env`) and the env-key tier judgement (`env_tier`, exposed here as the new `--env-tier KEY`;
//! the original has no such command line option — it is an in-process function for `slave_forward`).
//!
//! Unit B (`--canonical-kind`, `--template`/`--resolved`: the template render with the source-build guard, the build-ledger stanza and the
//! Flag gate) lives in `render_template`. `--self-test` is `render_template::selftest`.
//! An exception the original leaves uncaught (a Python traceback, status 1) is reported as `<Class>: <message>` on stderr with status 1;
//! the traceback frames are not reproduced.

use crate::gate_cli::{self, Values};
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::yaml;
use recipe_runtime::cliparse::{Kind, Opt, Spec};
use recipe_runtime::error::ErrorKind;
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub const PROGRAM: &str = "render_dockerfile.sh";
pub const RUNNER_SCRIPTS: [&str; 3] = ["serve_runner.sh", "debug-init.sh", "arm_patch.sh"];

type Env = BTreeMap<String, String>;

fn env_of(pairs: &[(&str, &str)]) -> Env {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn nccl_presets() -> Vec<(&'static str, Env)> {
    vec![
        (
            "dgx-spark-gb10",
            env_of(&[
                ("NCCL_IB_MERGE_NICS", "1"),
                ("NCCL_IB_QPS_PER_CONNECTION", "4"),
                ("NCCL_IB_SPLIT_DATA_ON_QPS", "0"),
                ("NCCL_NET_GDR_LEVEL", "LOC"),
                ("NCCL_NET_GDR_C2C", "0"),
                ("NCCL_NET_GDR_READ", "0"),
                ("NCCL_DMABUF_ENABLE", "0"),
                ("NCCL_CROSS_NIC", "1"),
            ]),
        ),
        ("generic", Env::new()),
    ]
}

fn nccl_invariants() -> Env {
    env_of(&[
        ("NCCL_DEBUG", "INFO"),
        ("NCCL_DEBUG_SUBSYS", "INIT,NET,GRAPH,ENV"),
    ])
}

fn nccl_transports() -> Vec<(&'static str, Env)> {
    vec![
        (
            "socket",
            env_of(&[("NCCL_IB_DISABLE", "1"), ("NCCL_NET", "Socket")]),
        ),
        (
            "rdma",
            env_of(&[("NCCL_IB_DISABLE", "0"), ("NCCL_NET", "IB")]),
        ),
    ]
}

pub(crate) const IFACE_ENV_KEYS: [&str; 5] = [
    "NCCL_SOCKET_IFNAME",
    "GLOO_SOCKET_IFNAME",
    "TP_SOCKET_IFNAME",
    "UCX_NET_DEVICES",
    "OMPI_MCA_btl_tcp_if_include",
];

fn cluster_presets() -> Vec<(&'static str, Env)> {
    vec![
        (
            "dgx-spark-gb10",
            env_of(&[
                ("RAY_memory_usage_threshold", "0.99"),
                ("RAY_memory_monitor_refresh_ms", "0"),
                ("PYTORCH_CUDA_ALLOC_CONF", "expandable_segments:True"),
                ("RAY_OBJECT_STORE_MEMORY", "2000000000"),
                ("MAX_JOBS", "4"),
            ]),
        ),
        ("generic", Env::new()),
    ]
}

fn cluster_invariants() -> Env {
    env_of(&[("RAY_PORT", "6379")])
}

// ── a manifest value, with Python's `str()` and truthiness ────────────────────────────────────────

#[derive(Clone, Debug)]
pub enum V {
    None,
    Bool(bool),
    Int(String),
    Float(f64),
    Str(String),
    List(Vec<V>),
    Dict(Vec<(String, V)>),
}

impl V {
    /// Back to JSON, for the shared role-contract readers (the registered spaces ledger).
    pub(crate) fn to_json(&self) -> Value {
        match self {
            V::None => Value::Null,
            V::Bool(b) => Value::Bool(*b),
            V::Int(t) => t.parse::<i64>().map(Value::from).unwrap_or_else(|_| Value::String(t.clone())),
            V::Float(f) => Value::from(*f),
            V::Str(t) => Value::String(t.clone()),
            V::List(items) => Value::Array(items.iter().map(V::to_json).collect()),
            V::Dict(pairs) => Value::Object(pairs.iter().map(|(k, v)| (k.clone(), v.to_json())).collect()),
        }
    }

    pub(crate) fn from_json(value: Value) -> V {
        match value {
            Value::Null => V::None,
            Value::Bool(flag) => V::Bool(flag),
            Value::Number(number) if number.is_f64() => {
                V::Float(number.as_f64().expect("a JSON float"))
            }
            Value::Number(number) => V::Int(number.to_string()),
            Value::String(text) => V::Str(text),
            Value::Array(items) => V::List(items.into_iter().map(V::from_json).collect()),
            Value::Object(fields) => V::Dict(
                fields
                    .into_iter()
                    .map(|(key, value)| (key, V::from_json(value)))
                    .collect(),
            ),
        }
    }

    pub(crate) fn from_wire(value: agent_runtime_support::json::wire::Record) -> V {
        use agent_runtime_support::json::wire::Record;

        match value {
            Record::Null => V::None,
            Record::Bool(flag) => V::Bool(flag),
            Record::Integer(digits) => V::Int(digits),
            Record::Float(number) => V::Float(number),
            Record::String(text) => V::Str(text.to_string()),
            Record::Array(items) => V::List(items.into_iter().map(V::from_wire).collect()),
            Record::Object(fields) => V::Dict(
                fields
                    .into_iter()
                    .map(|(key, value)| {
                        (
                            key.as_str().unwrap_or_default().to_owned(),
                            V::from_wire(value),
                        )
                    })
                    .collect(),
            ),
        }
    }

    pub(crate) fn truthy(&self) -> bool {
        match self {
            V::None => false,
            V::Bool(b) => *b,
            V::Int(n) => n != "0",
            V::Float(f) => *f != 0.0,
            V::Str(s) => !s.is_empty(),
            V::List(l) => !l.is_empty(),
            V::Dict(d) => !d.is_empty(),
        }
    }

    /// Python `str(value)`.
    pub(crate) fn py_str(&self) -> String {
        match self {
            V::None => "None".into(),
            V::Bool(true) => "True".into(),
            V::Bool(false) => "False".into(),
            V::Int(n) => n.clone(),
            V::Float(f) => format!("{f:?}"),
            V::Str(s) => s.clone(),
            V::List(l) => format!(
                "[{}]",
                l.iter().map(V::py_repr).collect::<Vec<_>>().join(", ")
            ),
            V::Dict(d) => format!(
                "{{{}}}",
                d.iter()
                    .map(|(k, v)| format!("{}: {}", py_repr_str(k), v.py_repr()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    pub(crate) fn py_repr(&self) -> String {
        match self {
            V::Str(s) => py_repr_str(s),
            other => other.py_str(),
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&V> {
        match self {
            V::Dict(d) => d.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

pub(crate) fn py_repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

fn py_repr_list(items: &[&str]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|s| py_repr_str(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// An uncaught Python exception of the original: class and message.
pub struct Raised {
    pub kind: ErrorKind,
    pub message: String,
}

pub(crate) fn value_error<T>(message: String) -> Result<T, Raised> {
    Err(Raised {
        kind: ErrorKind::Value,
        message,
    })
}

pub(crate) fn key_error<T>(message: String) -> Result<T, Raised> {
    // `str(KeyError(msg))` is `repr(msg)`
    Err(Raised {
        kind: ErrorKind::MissingKey,
        message: py_repr_str(&message),
    })
}

/// `manifest.get(key, default)` then `str(...)`.
fn get_str(manifest: &V, key: &str, default: &str) -> String {
    manifest
        .get(key)
        .map_or_else(|| default.to_string(), V::py_str)
}

fn py_strip(s: &str) -> &str {
    s.trim()
}

fn load_manifest(path: &Path) -> Result<V, Raised> {
    let bytes = std::fs::read(path).map_err(|e| Raised {
        kind: if e.kind() == std::io::ErrorKind::NotFound {
            ErrorKind::FileNotFound
        } else {
            ErrorKind::Io
        },
        message: if e.kind() == std::io::ErrorKind::NotFound {
            format!(
                "[Errno 2] No such file or directory: {}",
                crate::py_errors::path_repr(path)
            )
        } else {
            e.to_string()
        },
    })?;
    match yaml::from_slice(&bytes) {
        Ok(value) => Ok(V::from_json(
            role_contract::manifest_gate::manifest_or_empty(value),
        )),
        Err(error) => Err(Raised {
            kind: ErrorKind::Yaml,
            message: error.to_string(),
        }),
    }
}

// ── env builders ───────────────────────────────────────────────────────────────────────────────────

fn lookup<'a>(table: &'a [(&'static str, Env)], key: &str) -> Option<&'a Env> {
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
}

fn sorted_names(table: &[(&'static str, Env)]) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = table.iter().map(|(k, _)| *k).collect();
    names.sort_unstable();
    names
}

pub fn build_nccl_env(manifest: &V) -> Result<Env, Raised> {
    let ic = match manifest.get("interconnect") {
        Some(v) if v.truthy() => v,
        _ => {
            return value_error(
                "manifest.interconnect 부재 — NCCL 렌더 불가(fail-loud, 무증거 진행 금지)".into(),
            )
        }
    };
    let hca = ic.get("hca_devices");
    let gid = ic.get("gid_index");
    let iface = ic.get("socket_iface");
    for (name, v) in [
        ("hca_devices", hca),
        ("gid_index", gid),
        ("socket_iface", iface),
    ] {
        let missing = match v {
            None | Some(V::None) => true,
            Some(V::Str(s)) => s.is_empty(),
            Some(V::List(l)) => l.is_empty(),
            _ => false,
        };
        if missing {
            return value_error(format!("manifest.interconnect.{name} 결손 — fail-loud"));
        }
    }
    let hca_list: Vec<String> = match hca {
        Some(V::Str(s)) => s
            .split(',')
            .map(|h| py_strip(h).to_string())
            .filter(|h| !h.is_empty())
            .collect(),
        Some(V::List(l)) => l.iter().map(V::py_str).collect(),
        Some(other) => {
            return Err(Raised {
                kind: ErrorKind::Attribute,
                message: format!("'{}' object has no attribute 'split'", type_name(other)),
            })
        }
        None => Vec::new(),
    };
    let gid = gid.map(V::py_str).unwrap_or_default();
    let iface = iface.map(V::py_str).unwrap_or_default();

    let mut env = Env::new();
    env.insert("NCCL_IB_HCA".into(), format!("={}", hca_list.join(",")));
    env.insert("NCCL_IB_GID_INDEX".into(), gid);
    for k in IFACE_ENV_KEYS {
        env.insert(k.into(), iface.clone());
    }
    let presets = nccl_presets();
    let preset_key = ic.get("platform_preset").map(V::py_str);
    // `None` is never a key of the table
    let preset = match &preset_key {
        Some(k) if !matches!(ic.get("platform_preset"), Some(V::None)) => lookup(&presets, k),
        _ => None,
    };
    let Some(preset) = preset else {
        let shown = match ic.get("platform_preset") {
            None => "None".to_string(),
            Some(v) => v.py_str(),
        };
        return key_error(format!(
            "platform_preset '{shown}' 미정의 — 알려진 {} (fail-loud·오타 방지; 미검증 플랫폼은 'generic'(튜닝 0)으로 일단 기동→comms 스모크 중재, 검증 후 전용 프리셋으로 승격)",
            py_repr_list(&sorted_names(&presets))
        ));
    };
    env.extend(preset.clone());
    env.extend(nccl_invariants());
    let transport = match ic.get("nccl_transport") {
        Some(v) if v.truthy() => v.py_str(),
        _ => "socket".to_string(),
    };
    let transports = nccl_transports();
    let Some(t) = lookup(&transports, &transport) else {
        return value_error(format!(
            "manifest.interconnect.nccl_transport '{transport}' 미정의 — 알려진 {} (fail-loud · 오타가 조용히 socket 으로 가면 RDMA 를 쟀다고 믿게 된다)",
            py_repr_list(&sorted_names(&transports))
        ));
    };
    env.extend(t.clone());
    Ok(env)
}

pub(crate) fn type_name(v: &V) -> &'static str {
    match v {
        V::None => "NoneType",
        V::Bool(_) => "bool",
        V::Int(_) => "int",
        V::Float(_) => "float",
        V::Str(_) => "str",
        V::List(_) => "list",
        V::Dict(_) => "dict",
    }
}

fn body_lines(env: &Env) -> String {
    env.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn assemble(header: Vec<String>, env: &Env) -> String {
    let mut lines = header;
    let body = body_lines(env);
    let mut out = lines.drain(..).collect::<Vec<_>>().join("\n");
    if !body.is_empty() {
        out.push('\n');
        out.push_str(&body);
    }
    out.push('\n');
    out
}

pub fn render_nccl_envfile(manifest: &V) -> Result<String, Raised> {
    let env = build_nccl_env(manifest)?;
    let preset_key = manifest
        .get("interconnect")
        .and_then(|ic| ic.get("platform_preset"))
        .map_or("None".to_string(), V::py_str);
    let header = vec![
        "# .env.interconnect — manifest-driven NCCL/RDMA env (render_dockerfile.sh 생성·비추적).".to_string(),
        format!("# 원천: manifest.interconnect(①환경값) + NCCL_PRESETS[{preset_key}](②프리셋) + NCCL_INVARIANTS(③불변)."),
        "# 회귀 oracle: fixtures/nccl_env_dgx-spark-gb10.golden (집합 동치). 손수정 금지 — manifest/preset 을 고칠 것.".to_string(),
        String::new(),
    ];
    Ok(assemble(header, &env))
}

pub fn build_cluster_env(manifest: &V) -> Result<Env, Raised> {
    let nodes = match manifest.get("nodes") {
        Some(V::List(l)) if !l.is_empty() => l,
        _ => {
            return value_error(
                "manifest.nodes[] 부재 — .env.cluster 렌더 불가(fail-loud, 무증거 진행 금지)"
                    .into(),
            )
        }
    };
    let mut by_role: BTreeMap<String, &V> = BTreeMap::new();
    for n in nodes {
        let r = n.get("role").map_or(String::new(), V::py_str);
        let r = py_strip(&r).to_string();
        if !r.is_empty() {
            by_role.insert(r, n);
        }
    }
    let (main, sub) = (by_role.get("main").copied(), by_role.get("sub").copied());
    let (Some(main), Some(sub)) = (main.filter(|n| n.truthy()), sub.filter(|n| n.truthy())) else {
        let roles: Vec<&str> = by_role.keys().map(String::as_str).collect();
        return value_error(format!(
            "manifest.nodes[] 에 role=main·sub 둘 다 필요(멀티 분산) — got roles={}",
            py_repr_list(&roles)
        ));
    };
    let master_ip = py_strip(&get_str(main, "host", "")).to_string();
    let slave_ip = py_strip(&get_str(sub, "host", "")).to_string();
    let main_user = main
        .get("ssh_user")
        .cloned()
        .unwrap_or(V::Str(String::new()));
    let ssh_user = if main_user.truthy() {
        main_user.py_str()
    } else {
        get_str(sub, "ssh_user", "")
    };
    let ssh_user = py_strip(&ssh_user).to_string();
    if master_ip.is_empty() || slave_ip.is_empty() || ssh_user.is_empty() {
        return value_error(format!(
            "nodes[] host/ssh_user 결손 — master={} slave={} ssh_user={}",
            py_repr_str(&master_ip),
            py_repr_str(&slave_ip),
            py_repr_str(&ssh_user)
        ));
    }
    let mut env = Env::new();
    env.insert("MASTER_HOST_IP".into(), master_ip);
    env.insert("SLAVE_HOST_IP".into(), slave_ip);
    env.insert("SSH_USER".into(), ssh_user);
    let presets = cluster_presets();
    let platform = manifest
        .get("interconnect")
        .filter(|v| v.truthy())
        .and_then(|ic| ic.get("platform_preset"));
    let preset = match platform {
        Some(V::None) | None => None,
        Some(v) => lookup(&presets, &v.py_str()),
    };
    let Some(preset) = preset else {
        let shown = platform.map_or("None".to_string(), V::py_str);
        return key_error(format!(
            "platform_preset '{shown}' 미정의 — 알려진 {} (fail-loud·오타 방지; 미검증 플랫폼은 'generic'(튜닝 0)으로 일단 기동→스모크 중재, 검증 후 전용 프리셋으로 승격)",
            py_repr_list(&sorted_names(&presets))
        ));
    };
    env.extend(preset.clone());
    env.extend(cluster_invariants());
    Ok(env)
}

pub fn render_cluster_envfile(manifest: &V) -> Result<String, Raised> {
    let env = build_cluster_env(manifest)?;
    let preset_key = manifest
        .get("interconnect")
        .filter(|v| v.truthy())
        .and_then(|ic| ic.get("platform_preset"))
        .map_or("None".to_string(), V::py_str);
    let header = vec![
        "# .env.cluster — manifest-driven Ray 클러스터-배포 env (render_dockerfile.sh --cluster-envfile 생성·비추적).".to_string(),
        format!("# 원천: manifest.nodes[](①환경값) + CLUSTER_PRESETS[{preset_key}](②프리셋) + CLUSTER_INVARIANTS(③불변)."),
        "# Band2(토폴로지-keyed, 서브 전파). 손수정 금지 — manifest.nodes/preset 을 고칠 것.".to_string(),
        String::new(),
    ];
    Ok(assemble(header, &env))
}

// ── env_tier ───────────────────────────────────────────────────────────────────────────────────────

const ENV_TIER_PROBES: [(&str, &str); 7] = [
    ("__probe_hca__", "interconnect.hca_devices"),
    ("__probe_gid__", "interconnect.gid_index"),
    ("__probe_iface__", "interconnect.socket_iface"),
    ("__probe_main_host__", "nodes[main].host"),
    ("__probe_sub_host__", "nodes[sub].host"),
    ("__probe_main_ssh__", "nodes[main].ssh_user"),
    ("__probe_sub_ssh__", "nodes[sub].ssh_user"),
];

fn s(text: &str) -> V {
    V::Str(text.to_string())
}

fn dict(items: Vec<(&str, V)>) -> V {
    V::Dict(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn probe_env() -> Result<Env, Raised> {
    let nccl = nccl_presets();
    let cluster = cluster_presets();
    let mut common: Vec<&str> = nccl
        .iter()
        .map(|(k, _)| *k)
        .filter(|k| lookup(&cluster, k).is_some())
        .collect();
    common.sort_unstable();
    let Some(first) = common.first() else {
        return key_error(
            "NCCL_PRESETS 와 CLUSTER_PRESETS 에 공통 프리셋이 없다 — env_tier 탐침 불가(fail-loud)"
                .into(),
        );
    };
    let probe = dict(vec![
        (
            "interconnect",
            dict(vec![
                ("hca_devices", V::List(vec![s("__probe_hca__")])),
                ("gid_index", s("__probe_gid__")),
                ("socket_iface", s("__probe_iface__")),
                ("platform_preset", s(first)),
            ]),
        ),
        (
            "nodes",
            V::List(vec![
                dict(vec![
                    ("role", s("main")),
                    ("host", s("__probe_main_host__")),
                    ("ssh_user", s("__probe_main_ssh__")),
                ]),
                dict(vec![
                    ("role", s("sub")),
                    ("host", s("__probe_sub_host__")),
                    ("ssh_user", s("__probe_sub_ssh__")),
                ]),
            ]),
        ),
    ]);
    let mut env = build_nccl_env(&probe)?;
    env.extend(build_cluster_env(&probe)?);
    Ok(env)
}

/// `env_tier(key)` → `(tier, detail)`; an unknown key is `("unknown", None)`.
pub fn env_tier(key: &str) -> Result<(&'static str, Option<String>), Raised> {
    if nccl_invariants().contains_key(key) || cluster_invariants().contains_key(key) {
        return Ok(("invariant", None));
    }
    if nccl_transports()
        .iter()
        .any(|(_, keys)| keys.contains_key(key))
    {
        return Ok(("env", Some("interconnect.nccl_transport".into())));
    }
    let mut names = BTreeSet::new();
    for table in [nccl_presets(), cluster_presets()] {
        for (name, keys) in &table {
            if keys.contains_key(key) {
                names.insert(*name);
            }
        }
    }
    if !names.is_empty() {
        return Ok((
            "preset",
            Some(names.into_iter().collect::<Vec<_>>().join(",")),
        ));
    }
    if let Some(value) = probe_env()?.get(key) {
        for (sentinel, field) in ENV_TIER_PROBES {
            if value.contains(sentinel) {
                return Ok(("env", Some(field.to_string())));
            }
        }
    }
    Ok(("unknown", None))
}

pub(crate) fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04x}", unit));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ── materializers ──────────────────────────────────────────────────────────────────────────────────

pub(crate) fn os_error(prefix: &str, error: &std::io::Error, path: &Path) -> Raised {
    let (kind, errno) = match error.kind() {
        std::io::ErrorKind::NotFound => (ErrorKind::FileNotFound, 2),
        std::io::ErrorKind::PermissionDenied => (ErrorKind::PermissionDenied, 13),
        std::io::ErrorKind::AlreadyExists => (ErrorKind::FileExists, 17),
        _ => (ErrorKind::Io, error.raw_os_error().unwrap_or(5)),
    };
    let _ = prefix;
    Raised {
        kind,
        message: format!(
            "[Errno {errno}] {}: {}",
            error
                .to_string()
                .split(" (os error")
                .next()
                .unwrap_or_default(),
            py_repr_str(&path.to_string_lossy())
        ),
    }
}

pub(crate) fn materialize_configs(
    skill_root: &Path,
    repo: &Path,
    topology: &str,
) -> Result<Vec<PathBuf>, Raised> {
    let src_dir = skill_root.join("assets").join("configs");
    let dst_dir = repo.join("output").join(topology).join("configs");
    std::fs::create_dir_all(&dst_dir).map_err(|e| os_error("makedirs", &e, &dst_dir))?;
    let mut copied = Vec::new();
    for name in RUNNER_SCRIPTS {
        let src = src_dir.join(name);
        if !src.is_file() {
            return Err(Raised {
                kind: ErrorKind::FileNotFound,
                message: format!("shared runner source missing: {}", src.display()),
            });
        }
        let dst = dst_dir.join(name);
        std::fs::copy(&src, &dst).map_err(|e| os_error("copy", &e, &dst))?;
        std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| os_error("chmod", &e, &dst))?;
        copied.push(dst);
    }
    Ok(copied)
}

fn materialize_env(repo: &Path, topology: &str, manifest: &V) -> Result<PathBuf, Raised> {
    let (body, quant_fallback) = env_body(repo, topology, manifest)?;
    if let Some(nas) = quant_fallback {
        gate_cli::write_err(&format!(
            "[render] WARN: manifest.quant_model_path 부재 — QUANT_MODEL_PATH 를 nas_model_path({nas}) 로 폴백한다.\n[render]   양자화 모델(/app/quant_models/...)을 쓰면 이 노드에서 경로가 해소되지 않는다. manifest 를 채울 것.\n"
        ));
    }
    let dst_dir = repo.join("output").join(topology);
    std::fs::create_dir_all(&dst_dir).map_err(|e| os_error("makedirs", &e, &dst_dir))?;
    let dst = dst_dir.join(".env");
    std::fs::write(&dst, body).map_err(|e| os_error("open", &e, &dst))?;
    Ok(dst)
}

/// The `KEY=VALUE` lines compose reads from `output/<topology>/.env` (comments dropped), in file order.
fn env_assignments(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && l.contains('='))
        .map(str::to_string)
        .collect()
}

/// `--materialize-env --check`: is the existing `.env` what this manifest derives? The derivation (fallbacks, empty-is-absent)
/// has one owner, this renderer; a serve gate that re-parses the manifest itself disagrees with it on values like `''`.
fn check_env(repo: &Path, topology: &str, manifest: &V) -> Result<i32, Raised> {
    let (body, _) = env_body(repo, topology, manifest)?;
    let dst = repo.join("output").join(topology).join(".env");
    let have = std::fs::read_to_string(&dst).unwrap_or_default();
    let (want, have) = (env_assignments(&body), env_assignments(&have));
    if want == have {
        return Ok(0);
    }
    for line in want.iter().filter(|l| !have.contains(l)) {
        gate_cli::write_err(&format!("[render] env drift: manifest derives {line}\n"));
    }
    for line in have.iter().filter(|l| !want.contains(l)) {
        gate_cli::write_err(&format!("[render] env drift: {} has {line}\n", dst.display()));
    }
    Ok(1)
}

/// The `.env` body this manifest derives, and the nas path when QUANT_MODEL_PATH fell back to it.
fn env_body(repo: &Path, topology: &str, manifest: &V) -> Result<(String, Option<String>), Raised> {
    // plan_26121209 F1: in CUSTOM mode the /app/models mount source is the node's one registered model-root space.
    // plan_26121214: the ledger is the common-layer file of the repo, not a manifest field.
    let mut seen = manifest.to_json();
    if let Err(e) = role_contract::space_ledger::overlay_common(&mut seen, repo) {
        return value_error(format!("등록 외부 공간 공통층 원장 판독 불가 — output/{topology}/.env materialize 불가: {e}"));
    }
    let (nas, nas_source) = match role_contract::space_ledger::model_mount_root(&seen) {
        Ok(found) => found,
        Err(e) => {
            return value_error(format!(
                "CUSTOM 모델 루트 미해소 — output/{topology}/.env materialize 불가: {e}. space_ledger.sh --register --purpose model-root 로 노드의 model-root 공간 1개를 등록할 것."
            ))
        }
    };
    if nas.is_empty() {
        return value_error(format!(
            "manifest.nas_model_path 부재 — output/{topology}/.env materialize 불가. serve 가 compose 기본값 /mnt/models 를 마운트해 모델을 못 찾는다. manifest 를 채울 것."
        ));
    }
    let or_str = |key: &str| -> String {
        match manifest.get(key) {
            Some(v) if v.truthy() => py_strip(&v.py_str()).to_string(),
            _ => String::new(),
        }
    };
    let tiktoken = {
        let t = or_str("tiktoken_host_path");
        if t.is_empty() {
            gate_cli::display_path(&repo.join("tiktoken_cache"))
        } else {
            t
        }
    };
    let declared = or_str("quant_model_path");
    let (quant, quant_source) = if declared.is_empty() {
        (nas.clone(), "FALLBACK:nas_model_path")
    } else {
        (declared.clone(), "manifest.quant_model_path")
    };
    let ple_mmap = or_str("ple_mmap_host_path");
    let mut body = format!(
        "# 프로젝트-레벨 env (compose 변수치환) — render_dockerfile.sh --materialize-env 가 manifest 에서 생성.\n\
# docker compose 가 docker-compose.yaml 의 ${{NAS_MODEL_PATH}}·${{QUANT_MODEL_PATH}}·${{TIKTOKEN_HOST_PATH}} 치환에 사용.\n\
# gitignored(output/* — PII). 손수정 금지 — manifest(nas_model_path·quant_model_path·tiktoken_host_path·ple_mmap_host_path)를 고칠 것.\n\
# NAS_MODEL_PATH 출처(결정론 규율 — 값 옆에 출처): {nas_source}\n\
NAS_MODEL_PATH={nas}\n\
# QUANT_MODEL_PATH 출처(결정론 규율 — 값 옆에 출처): {quant_source}\n\
QUANT_MODEL_PATH={quant}\n\
TIKTOKEN_HOST_PATH={tiktoken}\n"
    );
    if !ple_mmap.is_empty() {
        body.push_str(&format!(
            "# PLE_MMAP_HOST_PATH 출처(결정론 규율 — 값 옆에 출처): manifest.ple_mmap_host_path\nPLE_MMAP_HOST_PATH={ple_mmap}\n"
        ));
    }
    Ok((body, declared.is_empty().then_some(nas)))
}

// ── command line ───────────────────────────────────────────────────────────────────────────────────

fn opt(flags: &'static [&'static str], dest: &'static str, kind: Kind) -> Opt {
    Opt {
        flags,
        dest,
        kind,
        help: None,
        required: false,
        group: None,
    }
}

pub fn spec() -> Spec {
    Spec {
        prog: PROGRAM,
        description: "render_dockerfile.sh — G2 결정론 렌더러",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help),
            opt(&["--self-test"], "self_test", Kind::Flag),
            opt(&["--nccl-envfile"], "nccl_envfile", Kind::Flag),
            opt(&["--cluster-envfile"], "cluster_envfile", Kind::Flag),
            opt(
                &["--materialize-configs"],
                "materialize_configs",
                Kind::Flag,
            ),
            opt(&["--materialize-env"], "materialize_env", Kind::Flag),
            opt(&["--check"], "check", Kind::Flag),
            opt(
                &["--topology"],
                "topology",
                Kind::Choice(&["single", "multi"]),
            ),
            opt(&["--repo"], "repo", Kind::Text),
            opt(&["--template"], "template", Kind::Text),
            opt(
                &["--canonical-kind"],
                "canonical_kind",
                Kind::Choice(&["dockerfile", "source-build", "compose"]),
            ),
            opt(&["--manifest"], "manifest", Kind::Text),
            opt(&["--resolved"], "resolved", Kind::Text),
            opt(&["-o", "--out"], "out", Kind::Text),
            opt(&["--allow-unvalidated"], "allow_unvalidated", Kind::Flag),
            // new in the port (the original exposes `env_tier` only as a function): the tier of one env key as a JSON line
            opt(&["--env-tier"], "env_tier", Kind::Utf8),
        ],
        group_required: false,
        positional: None,
    }
}

pub(crate) fn report(raised: Raised) -> i32 {
    if let ErrorKind::Exit(status) = raised.kind {
        // `raise SystemExit("text")`: the text alone on stderr, status 1
        gate_cli::write_err(&format!("{}\n", raised.message));
        return status;
    }
    gate_cli::write_err(&format!("{}: {}\n", raised.kind.class(), raised.message));
    1
}

fn write_envfile(values: &Values, label: &str, text: &str) -> i32 {
    match gate_cli::path(values, "out") {
        Some(out) => {
            if let Err(e) = std::fs::write(&out, text) {
                return report(os_error("open", &e, &out));
            }
            let keys: BTreeSet<&str> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(|l| l.split_once('=').map_or(l, |(k, _)| k).trim())
                .collect();
            gate_cli::write_err(&format!(
                "[render] {label} → {} ({} keys)\n",
                gate_cli::display_path(&out),
                keys.len()
            ));
        }
        None => gate_cli::write_out(text),
    }
    0
}

pub fn run(script: Option<&std::ffi::OsStr>, args: &[std::ffi::OsString]) -> i32 {
    let values: Values = match gate_cli::parse_args(&spec(), args) {
        Ok(v) => v,
        Err(status) => return status,
    };
    if gate_cli::flag(&values, "allow_unvalidated") {
        gate_cli::write_err("[render] --allow-unvalidated: source-build 가드 WARN 강등(HITL 시도-빌드 — testlog 기록 의무)\n");
    }
    let manifest_path =
        gate_cli::path(&values, "manifest").unwrap_or_else(|| "manifest.yaml".into());
    let topology = gate_cli::text(&values, "topology");
    let scripts = gate_cli::scripts_dir(script, "render_dockerfile");
    let result: Result<i32, Raised> = (|| {
        if let Some(key) = gate_cli::text(&values, "env_tier") {
            let (tier, detail) = env_tier(&key)?;
            let detail = detail.map_or("null".to_string(), |d| json_string(&d));
            gate_cli::write_out(&format!(
                "{{\"tier\": {}, \"detail\": {detail}}}\n",
                json_string(tier)
            ));
            return Ok(0);
        }
        if gate_cli::flag(&values, "self_test") {
            return Ok(crate::render_template::selftest::self_test(&scripts));
        }
        if gate_cli::flag(&values, "nccl_envfile") {
            let text = render_nccl_envfile(&load_manifest(&manifest_path)?)?;
            return Ok(write_envfile(&values, "NCCL envfile", &text));
        }
        if gate_cli::flag(&values, "cluster_envfile") {
            let text = render_cluster_envfile(&load_manifest(&manifest_path)?)?;
            return Ok(write_envfile(&values, "cluster envfile", &text));
        }
        let repo = || {
            gate_cli::path(&values, "repo").unwrap_or_else(|| {
                scripts
                    .ancestors()
                    .nth(4)
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| scripts.clone())
            })
        };
        if gate_cli::flag(&values, "materialize_configs") {
            let Some(topology) = topology.as_deref() else {
                gate_cli::write_err(
                    "[render] FAIL: --materialize-configs 에는 --topology {single|multi} 필요\n",
                );
                return Ok(2);
            };
            let skill_root = scripts
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| scripts.clone());
            for c in materialize_configs(&skill_root, &repo(), topology)? {
                gate_cli::write_err(&format!("[render] materialize → {}\n", c.display()));
            }
            return Ok(0);
        }
        if gate_cli::flag(&values, "materialize_env") {
            let Some(topology) = topology.as_deref() else {
                gate_cli::write_err(
                    "[render] FAIL: --materialize-env 에는 --topology {single|multi} 필요\n",
                );
                return Ok(2);
            };
            let manifest = load_manifest(&manifest_path)?;
            if gate_cli::flag(&values, "check") {
                return check_env(&repo(), topology, &manifest);
            }
            let env_path = materialize_env(&repo(), topology, &manifest)?;
            gate_cli::write_err(&format!(
                "[render] materialize env → {}\n",
                env_path.display()
            ));
            return Ok(0);
        }
        if let Some(status) = crate::render_template::run_render(
            &values,
            &scripts,
            &manifest_path,
            gate_cli::flag(&values, "allow_unvalidated"),
        )? {
            return Ok(status);
        }
        Ok(crate::render_template::selftest::self_test(&scripts))
    })();
    match result {
        Ok(status) => status,
        Err(raised) => report(raised),
    }
}

#[cfg(test)]
mod env_check_tests {
    use super::*;

    fn manifest(dir: &Path, extra: &str) -> V {
        let path = dir.join("manifest.yaml");
        std::fs::write(&path, format!("topology: single\nnas_model_path: /nas/models\n{extra}")).unwrap();
        load_manifest(&path).ok().expect("manifest")
    }

    #[test]
    fn quoted_empty_paths_are_absent_and_the_check_agrees_with_the_written_env() {
        // camp-26120915 sub manifest: `quant_model_path: ''` and `tiktoken_host_path: ''` mean absent, so the written .env
        // carries the fallbacks; the serve gate's own re-parse read `''` as two characters and refused this very .env.
        let dir = std::env::temp_dir().join(format!("render-env-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = manifest(&dir, "quant_model_path: ''\ntiktoken_host_path: ''\n");
        assert!(materialize_env(&dir, "single", &m).is_ok());
        let text = std::fs::read_to_string(dir.join("output/single/.env")).unwrap();
        assert!(text.contains("QUANT_MODEL_PATH=/nas/models\n"));
        assert_eq!(check_env(&dir, "single", &m).ok(), Some(0));
        let moved = manifest(&dir, "quant_model_path: ''\ntiktoken_host_path: /elsewhere\n");
        assert_eq!(check_env(&dir, "single", &moved).ok(), Some(1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_custom_node_mounts_its_one_model_root_space() {
        // plan_26121209 F1: CUSTOM paths were never mounted (only nas_model_path was read).
        let dir = std::env::temp_dir().join(format!("render-env-custom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let base = "model_source: custom\nself_role: main\ncustom_model_paths: {m1: /data/models/m1}\n";
        let unregistered = manifest(&dir, base);
        assert!(env_body(&dir, "single", &unregistered).is_err());
        // A copy inside the manifest is not the ledger (plan_26121214): only the common file registers the root.
        let stale = manifest(&dir, &format!("{base}registered_external_spaces:\n  main:\n    - {{path: /data/models, level: insert, purpose: model-root, source: user, reason: r}}\n"));
        assert!(env_body(&dir, "single", &stale).is_err());
        std::fs::create_dir_all(dir.join("output")).unwrap();
        std::fs::write(dir.join(role_contract::space_ledger::COMMON_FILE), "registered_external_spaces:\n  main:\n    - {path: /data/models, level: insert, purpose: model-root, source: user, reason: r}\n").unwrap();
        let m = manifest(&dir, base);
        let (body, _) = env_body(&dir, "single", &m).ok().expect("custom env");
        assert!(body.contains("NAS_MODEL_PATH=/data/models\n") && body.contains("registered_external_spaces model-root"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_assignments_are_compared() {
        assert_eq!(env_assignments("# c\nA=1\n\nB=2  \n"), vec!["A=1".to_string(), "B=2".to_string()]);
    }
}
