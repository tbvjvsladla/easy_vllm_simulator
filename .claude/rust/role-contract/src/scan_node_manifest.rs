//! P1 manifest assembly of `scan_node.py`: `build_sub_manifest` (the sub node's manifest from facts the main node measured) and
//! `emit_manifest_block` (the YAML block of a verified scan). Both read the local clock hour only through [`Clock`], and only when the
//! original reads it (`scanned_at or datetime.now()...`; `emit_manifest_block` always).

use crate::scan_node::{
    as_str, attribute_error, dict_get, dict_get_or, dict_of, equals_text, is_none, or,
    platform_preset, raise, scalar_text, shown, subscript, text, yaml_text, Failure, Res,
    ScanTopology,
};
use crate::scan_node_fixture::{FixtureFields, FixtureValue};
use agent_runtime_support::decimal::is_decimal;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::repr_text::exact::float_repr;
use agent_runtime_support::serde_json::{Map, Value};

/// The local wall-clock hour as `%Y%m%d%H`: the second boundary of P1 (the first is the file reads). The pure functions never see it.
pub trait Clock {
    fn local_hour(&self) -> String;
}

/// `re.search(r"(\d+)\.(\d+)", text)` as the two digit runs joined (`f"{major}{minor}"`), or `None`.
fn cuda_digits(text: &Text<'_>) -> Option<String> {
    let shown = text.as_str().map_or_else(
        || {
            std::borrow::Cow::Owned(
                text.code_points()
                    .map(|point| {
                        // Lone surrogates cannot belong to a digit run.
                        char::from_u32(point).unwrap_or(char::REPLACEMENT_CHARACTER)
                    })
                    .collect::<String>(),
            )
        },
        std::borrow::Cow::Borrowed,
    );
    shown.match_indices('.').find_map(|(dot, _)| {
        let (before, after) = (&shown[..dot], &shown[dot + 1..]);
        let start = before
            .char_indices()
            .rev()
            .find(|&(_, c)| !is_decimal(c))
            .map_or(0, |(index, c)| index + c.len_utf8());
        let end = after.find(|c| !is_decimal(c)).unwrap_or(after.len());
        (start < dot && end > 0).then(|| format!("{}{}", &before[start..], &after[..end]))
    })
}

/// `dict(value)` of a value the original copies: a dict is copied, a sequence of pairs is paired up, anything else raises as CPython does.
fn dict_copy(value: &FixtureValue) -> Res<FixtureValue> {
    match value.resolved() {
        FixtureValue::Object(map) => Ok(FixtureValue::Object(map.clone())),
        FixtureValue::Null
        | FixtureValue::Bool(_)
        | FixtureValue::Integer(_)
        | FixtureValue::Float(_) => Err(raise(
            "TypeError",
            &format!("'{}' object is not iterable", value.type_name()),
        )),
        FixtureValue::List(items) | FixtureValue::Tuple(items) => {
            let mut out = FixtureFields::default();
            for (index, item) in items.iter().enumerate() {
                let pair = match item.resolved() {
                    FixtureValue::List(inner) | FixtureValue::Tuple(inner) => inner.clone(),
                    FixtureValue::Text(own) if own.code_points().count() == 2 => own
                        .code_points()
                        .map(|point| FixtureValue::Text(Text::from_code_points(vec![point])))
                        .collect(),
                    FixtureValue::Object(_) | FixtureValue::Text(_) | FixtureValue::Bytes(_) => item.elements()?,
                    _ => {
                        return Err(raise(
                            "TypeError",
                            &format!(
                                "cannot convert dictionary update sequence element #{index} to a sequence"
                            ),
                        ))
                    }
                };
                let [key, member] = pair.as_slice() else {
                    return Err(raise(
                        "ValueError",
                        &format!(
                            "dictionary update sequence element #{index} has length {}; 2 is required",
                            pair.len()
                        ),
                    ));
                };
                let FixtureValue::Text(key) = key.resolved() else {
                    return Err(Failure::Unsupported(
                        "dict() of a pair with a non-string key is not modelled".into(),
                    ));
                };
                out.insert(key.clone(), member.clone());
            }
            Ok(FixtureValue::Object(out))
        }
        FixtureValue::Text(own) => {
            if own.is_empty() {
                Ok(FixtureValue::Object(FixtureFields::default()))
            } else {
                Err(raise(
                    "ValueError",
                    "dictionary update sequence element #0 has length 1; 2 is required",
                ))
            }
        }
        other => Err(Failure::Unsupported(format!(
            "dict() of a {} is not modelled",
            other.type_name()
        ))),
    }
}

/// The items `for n in value` yields.
fn items_of(value: &FixtureValue) -> Res<Vec<FixtureValue>> {
    value.elements()
}

/// `.get(key)` where `key` is any value: strings look up, an unhashable key is a `TypeError`, any other key finds nothing in a string-keyed dict.
fn dict_get_any(map: &FixtureValue, key: &FixtureValue) -> Res<FixtureValue> {
    match key.resolved() {
        FixtureValue::Text(own) => match own.as_str() {
            Some(name) => dict_get(map, name),
            None => match map.resolved() {
                FixtureValue::Object(dict) => Ok(dict
                    .iter()
                    .find(|(candidate, _)| candidate == own)
                    .map(|(_, value)| value.clone())
                    .unwrap_or(FixtureValue::Null)),
                _ => Err(attribute_error(map, "get")),
            },
        },
        FixtureValue::List(_) | FixtureValue::Object(_) => {
            dict_get(map, "")?;
            Err(raise(
                "TypeError",
                &format!("unhashable type: '{}'", key.type_name()),
            ))
        }
        _ => {
            dict_get(map, "")?;
            Ok(FixtureValue::Null)
        }
    }
}

/// Operations where captured fixture inputs and the native values file differ.
trait AssemblyValue: Clone {
    fn null() -> Self;
    fn text(value: &str) -> Self;
    fn object(fields: Vec<(&str, Self)>) -> Self;
    fn list(items: Vec<Self>) -> Self;
    fn yes() -> Self;
    fn truthy(&self) -> bool;
    fn string_is(&self, value: &str) -> bool;
    fn display(&self) -> Text<'_>;
    fn member(&self, key: &str) -> Res<Self>;
    fn lookup(&self, key: &Self) -> Res<Self>;
    fn items(&self) -> Res<Vec<Self>>;
    fn copy_dict(&self) -> Res<Self>;

    fn or(self, fallback: impl FnOnce() -> Res<Self>) -> Res<Self> {
        if self.truthy() {
            Ok(self)
        } else {
            fallback()
        }
    }

    fn empty_object() -> Res<Self> {
        Ok(Self::object(Vec::new()))
    }

    fn empty_list() -> Res<Self> {
        Ok(Self::list(Vec::new()))
    }
}

impl AssemblyValue for FixtureValue {
    fn null() -> Self {
        Self::Null
    }
    fn text(value: &str) -> Self {
        text(value)
    }
    fn object(fields: Vec<(&str, Self)>) -> Self {
        dict_of(fields)
    }
    fn list(items: Vec<Self>) -> Self {
        Self::List(items)
    }
    fn yes() -> Self {
        Self::Bool(true)
    }
    fn truthy(&self) -> bool {
        self.is_truthy()
    }
    fn string_is(&self, value: &str) -> bool {
        equals_text(self, value)
    }
    fn display(&self) -> Text<'_> {
        match self.resolved() {
            FixtureValue::Text(text) => text.clone(),
            other => Text::from(other.repr()),
        }
    }
    fn member(&self, key: &str) -> Res<Self> {
        dict_get(self, key)
    }
    fn lookup(&self, key: &Self) -> Res<Self> {
        dict_get_any(self, key)
    }
    fn items(&self) -> Res<Vec<Self>> {
        items_of(self)
    }
    fn copy_dict(&self) -> Res<Self> {
        dict_copy(self)
    }
}

fn json_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

impl AssemblyValue for Value {
    fn null() -> Self {
        Self::Null
    }
    fn text(value: &str) -> Self {
        Self::from(value)
    }
    fn object(fields: Vec<(&str, Self)>) -> Self {
        Self::Object(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }
    fn list(items: Vec<Self>) -> Self {
        Self::Array(items)
    }
    fn yes() -> Self {
        Self::Bool(true)
    }
    fn truthy(&self) -> bool {
        crate::truthy(self)
    }
    fn string_is(&self, value: &str) -> bool {
        self.as_str() == Some(value)
    }
    fn display(&self) -> Text<'_> {
        match self {
            // The sub assembler searches for a version in the same text as the fixture.
            Self::String(text) => Text::from(text.as_str()),
            other => Text::from(agent_runtime_support::repr_text::exact::repr_value(other)),
        }
    }
    fn member(&self, key: &str) -> Res<Self> {
        self.as_object()
            .map(|map| map.get(key).cloned().unwrap_or_default())
            .ok_or_else(|| {
                raise(
                    "AttributeError",
                    &format!("'{}' object has no attribute 'get'", json_type(self)),
                )
            })
    }
    fn lookup(&self, key: &Self) -> Res<Self> {
        if let Some(name) = key.as_str() {
            return self.member(name);
        }
        self.member("")?;
        match key {
            Self::Array(_) | Self::Object(_) => Err(raise(
                "TypeError",
                &format!("unhashable type: '{}'", json_type(key)),
            )),
            _ => Ok(Self::Null),
        }
    }
    fn items(&self) -> Res<Vec<Self>> {
        match self {
            Self::Array(items) => Ok(items.clone()),
            Self::Object(map) => Ok(map.keys().map(|key| Self::text(key)).collect()),
            Self::String(text) => Ok(text.chars().map(|ch| Self::from(ch.to_string())).collect()),
            other => Err(raise(
                "TypeError",
                &format!("'{}' object is not iterable", json_type(other)),
            )),
        }
    }
    fn copy_dict(&self) -> Res<Self> {
        match self {
            Self::Object(_) => Ok(self.clone()),
            Self::Array(items) => {
                let mut out = Map::new();
                for (index, item) in items.iter().enumerate() {
                    let pair = item.items().map_err(|_| {
                        raise(
                            "TypeError",
                            &format!(
                        "cannot convert dictionary update sequence element #{index} to a sequence"
                    ),
                        )
                    })?;
                    let [key, value] = pair.as_slice() else {
                        return Err(raise("ValueError", &format!(
                            "dictionary update sequence element #{index} has length {}; 2 is required", pair.len()
                        )));
                    };
                    let Some(key) = key.as_str() else {
                        return Err(Failure::Unsupported(
                            "dict() of a pair with a non-string key is not modelled".into(),
                        ));
                    };
                    out.insert(key.to_owned(), value.clone());
                }
                Ok(Self::Object(out))
            }
            Self::String(text) if text.is_empty() => Self::empty_object(),
            Self::String(_) => Err(raise(
                "ValueError",
                "dictionary update sequence element #0 has length 1; 2 is required",
            )),
            other => Err(raise(
                "TypeError",
                &format!("'{}' object is not iterable", json_type(other)),
            )),
        }
    }
}

fn assemble<V: AssemblyValue>(
    issuer: &str,
    result: &V,
    peer_hw: &V,
    main_manifest: &V,
    scanned_at: V,
    egress_peer: &V,
    local_hour: impl FnOnce() -> V,
) -> Res<V> {
    let cuda_raw = peer_hw.member("cuda")?;
    let cuda = if cuda_raw.truthy() {
        cuda_digits(&cuda_raw.display()).map_or_else(V::null, |digits| V::text(&digits))
    } else {
        V::null()
    };
    let homo = result.member("homogeneity")?.or(V::empty_object)?;
    let topology = result.member("declared_topology")?.or(|| {
        result
            .member("topology")?
            .or(|| main_manifest.member("topology"))
    })?;
    let mut manifest = vec![
        ("self_role", V::text("sub")),
        ("topology", topology),
        ("cpu_arch", peer_hw.member("cpu_arch")?),
        ("cuda_version", cuda),
        ("gpus_per_node", peer_hw.member("gpus_per_node")?),
        ("gpu_model", peer_hw.member("gpu_model")?),
        ("driver_version", peer_hw.member("driver")?),
        ("gpu_memory_model", peer_hw.member("gpu_memory_model")?),
        ("gpu_vram_mib", peer_hw.member("gpu_vram_mib")?),
        ("compute_capability", peer_hw.member("compute_capability")?),
    ];
    let scanned = scanned_at.or(|| Ok(local_hour()))?;
    let rule = homo
        .member("verified_rule")?
        .or(|| Ok(V::text("single:peer-observed(gpus>=1)")))?;
    manifest.extend([
        (
            "terraforming",
            V::object(vec![
                ("complete", V::yes()),
                ("branch_verified", V::yes()),
                ("scanned_at", scanned),
                ("issued_by", V::text(issuer)),
                ("verified_rule", rule),
            ]),
        ),
        ("model_source", result.member("model_source")?),
        (
            "nas_model_path",
            result
                .member("nas_model_path")?
                .or(|| main_manifest.member("nas_model_path"))?,
        ),
        (
            "custom_model_paths",
            main_manifest
                .member("custom_model_paths")?
                .or(V::empty_object)?,
        ),
    ]);
    // HF_TOKEN stays at the sub's fixed envs/.env path.
    for key in ["quant_model_path", "tiktoken_host_path"] {
        manifest.push((key, main_manifest.member(key)?.or(|| Ok(V::text("")))?));
    }
    if egress_peer.truthy() {
        manifest.push((
            "network",
            V::object(vec![
                ("egress", egress_peer.clone()),
                ("egress_source", V::text("measured:peer-probe")),
            ]),
        ));
    }
    let origin = main_manifest.member("origin_url")?;
    if origin.truthy() {
        manifest.push(("origin_url", origin));
    }
    let interconnect = main_manifest.member("interconnect")?;
    if interconnect.truthy() {
        manifest.push(("interconnect", interconnect.copy_dict()?));
    }
    let nodes = result
        .member("nodes")?
        .or(V::empty_list)?
        .items()?
        .iter()
        .map(V::copy_dict)
        .collect::<Res<Vec<_>>>()?;
    let lib = main_manifest.member("library")?.or(V::empty_object)?;
    let main_nodes = main_manifest.member("nodes")?.or(V::empty_list)?.items()?;
    let mut main_node = V::empty_object()?;
    for node in main_nodes {
        if node.member("role")?.string_is("main") {
            main_node = node;
            break;
        }
    }
    let mut sub_node = V::empty_object()?;
    for node in &nodes {
        if node.member("role")?.string_is("sub") {
            sub_node = node.clone();
            break;
        }
    }
    manifest.push(("nodes", V::list(nodes)));
    let nid = sub_node.member("node_id")?.or(|| Ok(V::text("sub")))?;
    let access_points = lib.member("access_points")?.or(V::empty_object)?;
    let ap = access_points.lookup(&nid)?;
    if ap.truthy() {
        let host = main_node.member("host")?;
        if host.truthy() {
            manifest.push((
                "library",
                V::object(vec![
                    ("transport", V::text("ssh")),
                    ("host", host),
                    ("user", main_node.member("ssh_user")?),
                    (
                        "repo_root",
                        lib.member("repo_root")?
                            .or(|| main_node.member("work_dir"))?,
                    ),
                    (
                        "wiki_dir",
                        lib.member("wiki_dir")?.or(|| Ok(V::text("__llm-wiki")))?,
                    ),
                    ("identity_file", ap.member("identity_file")?),
                    ("known_hosts", ap.member("known_hosts")?),
                    ("node_id", nid),
                ]),
            ));
        }
    }
    Ok(V::object(manifest))
}

pub(crate) fn assemble_from_values(
    issuer: &str,
    result: &Value,
    local_hw: &Value,
    values: &Value,
    clock: &dyn Clock,
) -> Res<Value> {
    assemble_sub_values(
        issuer,
        result,
        local_hw,
        values,
        Value::Null,
        &Value::Null,
        clock,
    )
}

pub(crate) fn assemble_sub_values(
    issuer: &str,
    result: &Value,
    local_hw: &Value,
    values: &Value,
    scanned_at: Value,
    egress: &Value,
    clock: &dyn Clock,
) -> Res<Value> {
    assemble(issuer, result, local_hw, values, scanned_at, egress, || {
        Value::from(clock.local_hour())
    })
}

/// Assemble the frozen scanner fixture's lossless values.
pub fn build_sub_manifest(
    result: &FixtureValue,
    peer_hw: &FixtureValue,
    main_manifest: &FixtureValue,
    scanned_at: &FixtureValue,
    egress_peer: &FixtureValue,
    clock: &dyn Clock,
) -> Res<FixtureValue> {
    build_sub_manifest_as(
        "main",
        result,
        peer_hw,
        main_manifest,
        scanned_at,
        egress_peer,
        clock,
    )
}

pub(crate) fn build_sub_manifest_as(
    issuer: &str,
    result: &FixtureValue,
    peer_hw: &FixtureValue,
    main_manifest: &FixtureValue,
    scanned_at: &FixtureValue,
    egress_peer: &FixtureValue,
    clock: &dyn Clock,
) -> Res<FixtureValue> {
    assemble(
        issuer,
        result,
        peer_hw,
        main_manifest,
        scanned_at.clone(),
        egress_peer,
        || FixtureValue::Text(Text::from(clock.local_hour())),
    )
}

/// Fields of a node in the scanner's manifest output.
pub struct ScannedNode {
    pub role: &'static str,
    pub host: Text<'static>,
    pub node_id: Option<Text<'static>>,
    pub hostname: Option<Text<'static>>,
    pub ssh_user: Option<Text<'static>>,
    pub work_dir: Option<Text<'static>>,
}

pub struct ManifestScan<'a> {
    pub topology: ScanTopology,
    pub hardware: &'a crate::scan_node_probe::Hardware,
    pub memory: &'a crate::scan_node::GpuMemory,
    pub interconnect: &'a crate::scan_node_probe::Interconnect,
    pub bandwidth: Option<f64>,
    pub nodes: &'a [ScannedNode],
    pub model_source: Option<&'a Text<'static>>,
    pub nas_model_path: Option<&'a Text<'static>>,
    pub egress: Option<&'a str>,
    pub verified_peer: Option<&'a crate::scan_node_probe::Hardware>,
    /// The measured host `MemTotal` (MiB): the input of the `host_safety` floor derivation.
    pub host_ram_mib: Option<u64>,
    /// The probed online CPU count: the `BUILD_JOBS` render input recorded in `host_safety`.
    pub host_cpu_count: Option<crate::scan_node_probe::CpuCount>,
}

struct NodeBlock {
    role: Text<'static>,
    host: Text<'static>,
    node_id: Option<Text<'static>>,
    hostname: Text<'static>,
    ssh_user: Option<Text<'static>>,
    work_dir: Option<Text<'static>>,
    is_sub: bool,
    verified: Option<[Text<'static>; 3]>,
}

struct ManifestBlock {
    topo: &'static str,
    scanned_at: Text<'static>,
    cpu_arch: Text<'static>,
    cuda: Text<'static>,
    gpus: Text<'static>,
    gpu_model: Text<'static>,
    driver: Text<'static>,
    memory_model: Text<'static>,
    vram: Text<'static>,
    compute: Text<'static>,
    model_source: Option<Text<'static>>,
    nas: Option<Text<'static>>,
    egress: Option<Text<'static>>,
    nodes: Vec<NodeBlock>,
    empty_roster: bool,
    ic_type: Text<'static>,
    hcas: Text<'static>,
    gid: Text<'static>,
    socket: Text<'static>,
    mtu: Text<'static>,
    bandwidth: Text<'static>,
    bandwidth_source: &'static str,
    preset: &'static str,
    preset_source: String,
    /// The observed emission always carries it; the frozen fixture replay of the original (`emit_manifest_block`) has none.
    host_safety: Option<crate::host_safety_floor::HostSafetyFloor>,
}

fn null_text() -> Text<'static> {
    Text::from("null")
}

fn quote_verbatim(value: &Text<'_>) -> Text<'static> {
    let mut quoted = Text::from("\"");
    quoted.push_text(value);
    quoted.push_str("\"");
    quoted
}

fn present_text<'a>(value: &'a Option<Text<'static>>) -> Option<&'a Text<'static>> {
    value.as_ref().filter(|text| !text.is_empty())
}

fn yaml_utf8(value: Option<&str>) -> Text<'static> {
    yaml_text(value.map(Text::from).as_ref())
}

fn scalar(value: Option<&str>) -> Text<'static> {
    value.map_or_else(null_text, |text| Text::from(text.to_owned()))
}

fn model_source(value: &Text<'static>) -> bool {
    ["managed", "ephemeral", "custom"]
        .iter()
        .any(|text| value.as_str() == Some(text))
}

/// Render the observed scan without reading its serialized JSON report.
pub fn emit_observed_manifest(scan: &ManifestScan<'_>, clock: &dyn Clock) -> Res<Text<'static>> {
    Ok(render_observed(scan, Text::from(clock.local_hour())))
}

/// Render the observed scan with a supplied local hour.
pub fn emit_observed_manifest_text(scan: &ManifestScan<'_>, local_hour: &str) -> Text<'static> {
    render_observed(scan, Text::from(local_hour.to_owned()))
}

fn render_observed(scan: &ManifestScan<'_>, scanned_at: Text<'static>) -> Text<'static> {
    let hw = scan.hardware;
    let ic = scan.interconnect;
    let (preset, preset_source) = platform_preset(hw.gpu_model.as_deref());
    let nodes = scan
        .nodes
        .iter()
        .map(|node| {
            let is_sub = node.role == "sub";
            let hostname = if is_sub && present_text(&node.hostname).is_none() {
                Text::from("__REQUIRED__")
            } else {
                yaml_text(node.hostname.as_ref())
            };
            NodeBlock {
                role: Text::from(node.role),
                host: node.host.clone(),
                node_id: present_text(&node.node_id).map(|text| yaml_text(Some(text))),
                hostname,
                ssh_user: present_text(&node.ssh_user).map(|text| yaml_text(Some(text))),
                work_dir: present_text(&node.work_dir).map(|text| yaml_text(Some(text))),
                is_sub,
                verified: scan.verified_peer.filter(|_| is_sub).map(|peer| {
                    [
                        yaml_utf8(peer.gpu_model.as_deref()),
                        yaml_utf8(peer.driver.as_deref()),
                        yaml_utf8(peer.cuda.as_deref()),
                    ]
                }),
            }
        })
        .collect();
    render_manifest(ManifestBlock {
        topo: if scan.topology.equals("multi") {
            "multi"
        } else {
            "single"
        },
        scanned_at,
        cpu_arch: Text::from(hw.cpu_arch.clone().unwrap_or_else(|| "None".to_owned())),
        cuda: hw
            .cuda
            .as_deref()
            .map_or_else(null_text, |version| quote_verbatim(&Text::from(version))),
        gpus: scalar(hw.gpus_per_node.as_ref().map(|count| count.as_decimal())),
        gpu_model: yaml_utf8(hw.gpu_model.as_deref()),
        driver: yaml_utf8(hw.driver.as_deref()),
        memory_model: yaml_utf8(scan.memory.model),
        vram: scalar(scan.memory.vram_mib.as_ref().map(|vram| vram.as_decimal())),
        compute: yaml_utf8(scan.memory.compute_capability.as_deref()),
        model_source: scan
            .model_source
            .filter(|source| model_source(source))
            .cloned(),
        nas: scan
            .nas_model_path
            .filter(|path| !path.is_empty())
            .map(|text| yaml_text(Some(text))),
        egress: scan.egress.map(|text| Text::from(text.to_owned())),
        nodes,
        empty_roster: scan.nodes.is_empty(),
        ic_type: Text::from(if ic.present() {
            "RoCE v2"
        } else {
            "generic-ethernet"
        }),
        hcas: Text::from(format!("[{}]", ic.hcas.join(", "))),
        gid: if ic.present() {
            Text::from(ic.deployed_gid_text())
        } else {
            null_text()
        },
        socket: scalar(ic.socket_iface()),
        mtu: scalar(ic.mtu_decimal()),
        bandwidth: scan
            .bandwidth
            .map_or_else(null_text, |value| Text::from(float_repr(value))),
        bandwidth_source: bandwidth_source(scan.bandwidth.is_some()),
        preset,
        preset_source,
        host_safety: Some(crate::host_safety_floor::derive(
            scan.memory.model,
            hw.gpu_model.as_deref(),
            scan.host_ram_mib,
            scan.host_cpu_count,
        )),
    })
}

fn bandwidth_source(measured: bool) -> &'static str {
    if measured {
        "measured:ib_write_bw-injected"
    } else {
        "null"
    }
}

fn nullable(value: &FixtureValue) -> Text<'static> {
    if is_none(value) {
        null_text()
    } else {
        shown(value)
    }
}

fn fixture_yaml(value: &FixtureValue) -> Text<'static> {
    yaml_text(as_str(value))
}

fn yaml_member(result: &FixtureValue, key: &str) -> Res<Option<Text<'static>>> {
    let value = dict_get(result, key)?;
    Ok(value.is_truthy().then(|| fixture_yaml(&value)))
}

/// Replay the fixture's dynamic operations in their original order, including the clock call.
pub fn emit_manifest_block(result: &FixtureValue, clock: &dyn Clock) -> Res<Text<'static>> {
    let ic = subscript(result, "interconnect")?;
    let hca_items = subscript(&ic, "hca_devices")?;
    let mut hcas = Text::from("[");
    let elements = hca_items
        .elements()
        .map_err(|_| raise("TypeError", "can only join an iterable"))?;
    for (index, item) in elements.iter().enumerate() {
        let Some(name) = as_str(item) else {
            return Err(raise(
                "TypeError",
                &format!(
                    "sequence item {index}: expected str instance, {} found",
                    item.type_name()
                ),
            ));
        };
        if index != 0 {
            hcas.push_str(", ");
        }
        hcas.extend_code_points(name.code_points());
    }
    hcas.push_str("]");
    let topo = if equals_text(&subscript(result, "topology_declared")?, "multi") {
        "multi"
    } else {
        "single"
    };
    let cuda_value = subscript(result, "cuda_version")?;
    let cuda = if is_none(&cuda_value) {
        null_text()
    } else {
        quote_verbatim(&shown(&cuda_value))
    };
    let gpus = nullable(&subscript(result, "gpus_per_node")?);
    let gpu_model = fixture_yaml(&dict_get(result, "gpu_model")?);
    let driver = fixture_yaml(&dict_get(result, "driver_version")?);
    let scanned_at = Text::from(clock.local_hour());
    let cpu_arch = shown(&subscript(result, "cpu_arch")?);
    let memory_model = fixture_yaml(&dict_get(result, "gpu_memory_model")?);
    let vram = nullable(&dict_get(result, "gpu_vram_mib")?);
    let compute = fixture_yaml(&dict_get(result, "compute_capability")?);
    let source = dict_get(result, "model_source")?;
    let model_source = as_str(&source)
        .filter(|source| model_source(source))
        .cloned();
    let nas = yaml_member(result, "nas_model_path")?;
    let egress_all = or(dict_get(result, "egress")?, || {
        Ok(FixtureValue::Object(FixtureFields::default()))
    })?;
    let self_egress = or(dict_get(&egress_all, "self")?, || {
        Ok(FixtureValue::Object(FixtureFields::default()))
    })?;
    let egress = dict_get(&self_egress, "egress")?;
    let egress = egress.is_truthy().then(|| shown(&egress));
    let nodes_value = or(
        dict_get_or(result, "nodes", FixtureValue::List(vec![]))?,
        || Ok(FixtureValue::List(vec![])),
    )?;
    let mut nodes = Vec::new();
    for node in items_of(&nodes_value)? {
        let role = subscript(&node, "role")?;
        let host = shown(&subscript(&node, "host")?);
        let node_id = yaml_member(&node, "node_id")?;
        let is_sub = equals_text(&role, "sub");
        let hostname = if is_sub {
            yaml_member(&node, "hostname")?.unwrap_or_else(|| Text::from("__REQUIRED__"))
        } else {
            fixture_yaml(&dict_get(&node, "hostname")?)
        };
        let ssh_user = yaml_member(&node, "ssh_user")?;
        let work_dir = yaml_member(&node, "work_dir")?;
        let verified = if is_sub
            && dict_get(
                &dict_get_or(
                    result,
                    "homogeneity",
                    FixtureValue::Object(FixtureFields::default()),
                )?,
                "verified",
            )?
            .is_truthy()
        {
            let peer = subscript(&subscript(result, "homogeneity")?, "peer")?;
            Some([
                fixture_yaml(&dict_get(&peer, "gpu_model")?),
                fixture_yaml(&dict_get(&peer, "driver")?),
                fixture_yaml(&dict_get(&peer, "cuda")?),
            ])
        } else {
            None
        };
        nodes.push(NodeBlock {
            role: shown(&role),
            host,
            node_id,
            hostname,
            ssh_user,
            work_dir,
            is_sub,
            verified,
        });
    }
    let empty_roster = !dict_get(result, "nodes")?.is_truthy();
    let model = dict_get(result, "gpu_model")?;
    let model = as_str(&model).map(scalar_text).transpose()?;
    let (preset, preset_source) = platform_preset(model);
    let ic_type = shown(&subscript(&ic, "type")?);
    let gid = nullable(&subscript(&ic, "gid_index")?);
    let socket = nullable(&subscript(&ic, "socket_iface")?);
    let mtu = nullable(&dict_get(&ic, "mtu")?);
    let bandwidth = subscript(&ic, "bandwidth_gbps")?;
    let bandwidth_source = bandwidth_source(!is_none(&bandwidth));
    Ok(render_manifest(ManifestBlock {
        topo,
        scanned_at,
        cpu_arch,
        cuda,
        gpus,
        gpu_model,
        driver,
        memory_model,
        vram,
        compute,
        model_source,
        nas,
        egress,
        nodes,
        empty_roster,
        ic_type,
        hcas,
        gid,
        socket,
        mtu,
        bandwidth: nullable(&bandwidth),
        bandwidth_source,
        preset,
        preset_source,
        host_safety: None,
    }))
}

fn render_manifest(block: ManifestBlock) -> Text<'static> {
    let ManifestBlock {
        topo,
        scanned_at,
        cpu_arch,
        cuda,
        gpus,
        gpu_model,
        driver,
        memory_model,
        vram,
        compute,
        model_source,
        nas,
        egress,
        nodes,
        empty_roster,
        ic_type,
        hcas,
        gid,
        socket,
        mtu,
        bandwidth,
        bandwidth_source,
        preset,
        preset_source,
        host_safety,
    } = block;
    let mut out = Text::from(String::new());
    macro_rules! line {
        ($prefix:expr $(, $text:expr)? $(; $value:expr $(, $suffix:expr)?)?) => {{
            out.push_str($prefix);
            $(out.push_str($text);)?
            $(out.push_text($value); $(out.push_str($suffix);)?)?
            out.push_str("\n");
        }};
    }
    line!("# 테라포밍 완수 Flag (attestation · plan_26063018) — scan §1.5 3자일치 통과 시 기입(보수적).");
    line!("terraforming:");
    line!("  complete: true");
    line!("  branch_verified: true   # git 브랜치 ↔ topology ↔ scan 3자일치 단언 통과");
    line!("  scanned_at: \""; &scanned_at, "\"");
    line!("self_role: main");
    line!("topology: ", topo);
    line!("cpu_arch: \""; &cpu_arch, "\"");
    line!("cuda_version: "; &cuda);
    line!("gpus_per_node: "; &gpus);
    line!("gpu_model: "; &gpu_model);
    line!("driver_version: "; &driver);
    line!("gpu_memory_model: "; &memory_model, "   # unified(GB10 류 · memory.total [N/A]) | discrete");
    line!("gpu_vram_mib: "; &vram);
    line!("compute_capability: "; &compute, "   # nvidia-smi compute_cap → resolve_build_track");
    if let Some(source) = model_source {
        line!("model_source: "; &source);
    } else {
        line!("model_source: __REQUIRED__   # managed|ephemeral|custom — 인터뷰 확정값. 미기입 시 manifest_contract exit 5(3 런타임 스킬 info-only)");
    }
    if let Some(nas) = nas {
        line!("nas_model_path: "; &nas);
    } else {
        line!("nas_model_path: __REQUIRED__   # render_sub_env NAS_MOUNT 필수 — 미기입 시 렌더 exit 2");
    }
    if let Some(egress) = egress {
        line!("network:");
        line!("  egress: "; &egress, "          # --check-egress 실측(hf_reachable/gateway_reachable)");
    }
    line!("nodes:");
    for NodeBlock {
        role,
        host,
        node_id,
        hostname,
        ssh_user,
        work_dir,
        is_sub,
        verified,
    } in nodes
    {
        line!("  - role: "; &role);
        line!("    host: \""; &host, "\"");
        if let Some(node_id) = node_id {
            line!("    node_id: "; &node_id);
        } else {
            line!("    node_id: __REQUIRED__   # established propagation exact-scope identity");
        }
        if is_sub {
            line!("    hostname: "; &hostname, "   # CLAUDE.template SUB_HOSTNAME 계약");
        } else {
            line!("    hostname: "; &hostname);
        }
        if let Some(ssh_user) = ssh_user {
            line!("    ssh_user: "; &ssh_user);
        } else {
            line!("    ssh_user: __REQUIRED__   # sync_to_sub 주소 해소·A2A 위임 계정");
        }
        if let Some(work_dir) = work_dir {
            line!("    work_dir: "; &work_dir);
        } else {
            line!("    work_dir: __REQUIRED__   # 서브 프로젝트 절대경로(--sub-work-dir 로 주입 가능)");
        }
        if is_sub {
            if let Some([gpu_model, driver, cuda]) = verified {
                line!("    hw_verified: true        # --peer-ssh 동질성 단언 통과 → A2A 위임 키 발급 자격");
                line!("    gpu_model: "; &gpu_model);
                line!("    driver_version: "; &driver);
                line!("    cuda_version_raw: "; &cuda);
            } else {
                line!("    hw_verified: false       # --peer-ssh 동질성 미검증 → 위임 키 미발급(info-only)");
            }
        }
    }
    if empty_roster {
        line!("  []   # 노드 미등록. single 도 서브 등록이 가능하다(§2.7.0) — 등록 시 위 형식으로 추가");
    }
    line!("interconnect:");
    line!("  type: "; &ic_type);
    line!("  hca_devices: "; &hcas);
    line!("  gid_index: "; &gid);
    line!("  socket_iface: "; &socket);
    line!("  mtu: "; &mtu);
    line!("  bandwidth_gbps: "; &bandwidth);
    line!("  bandwidth_source: ", bandwidth_source);
    line!("  platform_preset: ", preset);
    line!(
        "  platform_preset_source: ",
        &format!(
            "{}{}",
            preset_source, "   # 결정론 파생(헌법 §결정론 규율 — 값 옆에 출처)"
        )
    );
    if let Some(host_safety) = host_safety {
        out.push_str(&host_safety.yaml_lines());
    }
    line!("# ⚠ `__REQUIRED__` 가 남아 있으면 그 manifest 는 아직 불완전하다 — 하류(manifest_contract·render_sub_env)가");
    line!("#   그 자리에서 fail-closed 한다. 값을 채우거나 해당 스캔 플래그(--model-source·--peer-ssh·--sub-work-dir)를 주고 재스캔한다.");
    line!("# ⚠ host_safety.installed(true|false): terraforming 세션 최종 Y/N 답변 후 기입(scan 무증거 기입 ✗ · Flag 와 독립 —");
    line!("#   안전체계 미설치여도 Flag valid. 헌법 §호스트 안전체계 따름정리 선택화 · plan_26071115).");
    out
}
