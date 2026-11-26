//! `agent_card_contract.py` — Agent Card structural/capability metadata validator.
//!
//! Endpoint authentication belongs to the Terraform-provisioned OpenSSH transport. The card advertises interfaces,
//! capabilities, skills and the derived node-role extension; it is neither a credential nor an authorization token.
//! Exit codes: 0 OK · 2 usage · 5 contract violation (1 = an uncaught Python exception of the original).

use crate::argp::{self, flag, store, Outcome, Spec, HELP};
use crate::bb::{self, JsonRef, OpenJson};
use crate::py;
use agent_runtime_support::pydyn::dict_key;
use agent_runtime_support::pyjson;
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{DictKey, PyDict, PyValue};
use agent_runtime_support::serde_json::{self, Value};
use std::borrow::Cow;

pub const EXIT_OK: i32 = 0;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_CONTRACT: i32 = 5;

const CARD_REQUIRED: [&str; 8] = [
    "name",
    "description",
    "supportedInterfaces",
    "version",
    "capabilities",
    "defaultInputModes",
    "defaultOutputModes",
    "skills",
];
const CARD_OPTIONAL: [&str; 5] = [
    "provider",
    "documentationUrl",
    "securitySchemes",
    "securityRequirements",
    "iconUrl",
];
const INTERFACE_REQUIRED: [&str; 3] = ["url", "protocolBinding", "protocolVersion"];
const SKILL_REQUIRED: [&str; 6] = [
    "id",
    "name",
    "description",
    "tags",
    "inputModes",
    "outputModes",
];
const SKILL_EXTRA: [&str; 3] = ["examples", "securityRequirements", "extendedDocumentation"];
const CAPABILITY_FIELDS: [&str; 4] = [
    "streaming",
    "pushNotifications",
    "extendedAgentCard",
    "extensions",
];
const EXTENSION_FIELDS: [&str; 4] = ["uri", "description", "required", "params"];
const PROVIDER_REQUIRED: [&str; 2] = ["url", "organization"];
const STANDARD_BINDINGS: [&str; 3] = ["JSONRPC", "GRPC", "HTTP+JSON"];
pub const NODE_ROLE_EXT_URI: &str = "urn:easy-vllm:ext:node-role:v1";
pub const NODE_ROLE_PARAMS: [&str; 9] = [
    "topology",
    "sub_mode",
    "sub_mode_source",
    "rank",
    "rank_source",
    "identity_authority",
    "delivery_plane",
    "tool_plane",
    "tool_plane_source",
];
pub const EXPECTED_SKILL_IDS: [&str; 6] =
    ["inspect", "config", "build", "serve", "bench", "publish"];

pub use crate::raise::Raised;

fn as_str(value: Option<JsonRef<'_>>) -> Option<Cow<'_, str>> {
    value.and_then(JsonRef::text)
}

fn unknown_keys(record: JsonRef<'_>, allowed: &[&str]) -> Option<String> {
    if let JsonRef::Historical(PyValue::Dict(fields)) = record {
        let mut keys: Vec<_> = fields
            .iter()
            .filter(|(key, _)| !allowed.iter().any(|name| key.equals(name)))
            .map(|(key, _)| key)
            .collect();
        keys.sort_by(|a, b| a.code_points().cmp(b.code_points()));
        return (!keys.is_empty()).then(|| {
            format!(
                "[{}]",
                keys.iter()
                    .map(|key| key.repr())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        });
    }
    let mut keys: Vec<_> = record
        .fields()
        .into_iter()
        .map(|(key, _)| key)
        .filter(|key| !allowed.contains(&key.as_ref()))
        .collect();
    keys.sort();
    (!keys.is_empty()).then(|| {
        format!(
            "[{}]",
            keys.iter()
                .map(|key| bb::repr(key))
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

/// `urllib.parse.urlparse(value)` reduced to the original's question: `scheme and (netloc or path)`.
fn is_uri(value: Option<JsonRef<'_>>) -> Result<bool, Raised> {
    let Some(s) = as_str(value) else {
        return Ok(false);
    };
    if s.is_empty() {
        return Ok(false);
    }
    let mut url: Vec<char> = s
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let lead = url.iter().take_while(|&&c| (c as u32) <= 0x20).count();
    url.drain(..lead);
    let mut scheme = String::new();
    if let Some(i) = url.iter().position(|&c| c == ':') {
        if i > 0
            && url[0].is_ascii_alphabetic()
            && url[..i]
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            scheme = url[..i].iter().collect::<String>().to_ascii_lowercase();
            url.drain(..=i);
        }
    }
    let mut netloc = String::new();
    if url.len() >= 2 && url[0] == '/' && url[1] == '/' {
        let rest = &url[2..];
        let end = rest
            .iter()
            .position(|c| matches!(c, '/' | '?' | '#'))
            .unwrap_or(rest.len());
        netloc = rest[..end].iter().collect();
        url = rest[end..].to_vec();
        let (o, c) = (netloc.contains('['), netloc.contains(']'));
        if o != c {
            return Err(Raised("ValueError: Invalid IPv6 URL".into()));
        }
        if o && c {
            check_bracketed_netloc(&netloc)?;
        }
    }
    if let Some(i) = url.iter().position(|&c| c == '#') {
        url.truncate(i);
    }
    if let Some(i) = url.iter().position(|&c| c == '?') {
        url.truncate(i);
    }
    const USES_PARAMS: [&str; 16] = [
        "", "ftp", "hdl", "prospero", "http", "imap", "https", "shttp", "rtsp", "rtsps", "rtspu",
        "sip", "sips", "mms", "sftp", "tel",
    ];
    if USES_PARAMS.contains(&scheme.as_str()) && url.contains(&';') {
        let i = match url.iter().rposition(|&c| c == '/') {
            Some(slash) => url[slash..]
                .iter()
                .position(|&c| c == ';')
                .map(|k| k + slash),
            None => url.iter().position(|&c| c == ';'),
        };
        if let Some(i) = i {
            url.truncate(i);
        }
    }
    Ok(!scheme.is_empty() && (!netloc.is_empty() || !url.is_empty()))
}

fn check_bracketed_netloc(netloc: &str) -> Result<(), Raised> {
    let hp = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let host = match hp.split_once('[') {
        Some((before, bracketed)) => {
            if !before.is_empty() {
                return Err(Raised("ValueError: Invalid IPv6 URL".into()));
            }
            let (h, port) = bracketed.split_once(']').unwrap_or((bracketed, ""));
            if !port.is_empty() && !port.starts_with(':') {
                return Err(Raised("ValueError: Invalid IPv6 URL".into()));
            }
            h.to_string()
        }
        None => hp.split_once(':').map_or(hp, |(h, _)| h).to_string(),
    };
    if let Some(rest) = host.strip_prefix('v') {
        let ok = rest.split_once('.').is_some_and(|(hex, tail)| {
            !hex.is_empty()
                && hex.chars().all(|c| c.is_ascii_hexdigit())
                && !tail.is_empty()
                && !tail.contains('\n')
        });
        if !ok {
            return Err(Raised("ValueError: IPvFuture address is invalid".into()));
        }
        return Ok(());
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return Err(Raised(
            "ValueError: An IPv4 address cannot be in brackets".into(),
        ));
    }
    let bare = host.split_once('%').map_or(host.as_str(), |(a, _)| a);
    if bare.parse::<std::net::Ipv6Addr>().is_err() {
        return Err(Raised(format!(
            "ValueError: {} does not appear to be an IPv4 or IPv6 address",
            bb::repr(&host)
        )));
    }
    Ok(())
}

fn no_floats(value: JsonRef<'_>, path: &str) -> Option<String> {
    if value.type_name() == "float" {
        return Some(format!(
            "{path}: float 금지(결정론 metadata는 정수/문자열로 표현)"
        ));
    }
    if let Some(items) = value.items() {
        return items
            .into_iter()
            .enumerate()
            .find_map(|(index, item)| no_floats(item, &format!("{path}[{index}]")));
    }
    value
        .fields()
        .into_iter()
        .find_map(|(key, item)| no_floats(item, &format!("{path}.{key}")))
}

fn hash_all(values: &[PyValue]) -> Result<Vec<DictKey>, Raised> {
    values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            dict_key(v, i + 1).map_err(|f| Raised(format!("{}: {}", f.class, py::text(&f.message))))
        })
        .collect()
}

fn distinct(keys: &[DictKey]) -> usize {
    let mut seen: Vec<&DictKey> = vec![];
    for k in keys {
        if !seen.iter().any(|s| same_key(s, k)) {
            seen.push(k);
        }
    }
    seen.len()
}

/// `validate_card(card)`.
pub(crate) fn validate_card(card: JsonRef<'_>) -> Result<Vec<String>, Raised> {
    let mut v: Vec<String> = vec![];
    if !card.is_object() {
        return Ok(vec!["카드가 JSON 객체가 아니다".into()]);
    }
    if let Some(m) = no_floats(card, "$") {
        v.push(m);
    }
    let all: Vec<&str> = CARD_REQUIRED
        .iter()
        .chain(CARD_OPTIONAL.iter())
        .copied()
        .collect();
    if let Some(unknown) = unknown_keys(card, &all) {
        v.push(format!(
            "표준 밖 최상위 키 {unknown} — 고유 항목은 capabilities.extensions[] 에만 둔다"
        ));
    }
    for k in CARD_REQUIRED {
        if card.get(k).is_none() {
            v.push(format!("필수 필드 누락: {k}"));
        }
    }
    for k in ["name", "description", "version"] {
        if let Some(x) = card.get(k) {
            let bad = as_str(Some(x))
                .is_none_or(|text| k != "description" && py::strip(&text).is_empty());
            if bad {
                v.push(format!("{k}: 비어 있지 않은 문자열이어야 한다"));
            }
        }
    }
    if let Some(interfaces) = card.get("supportedInterfaces").filter(|x| !x.is_null()) {
        match interfaces.items() {
            Some(l) if !l.is_empty() => {
                for (i, iface) in l.into_iter().enumerate() {
                    if !iface.is_object() {
                        v.push(format!("supportedInterfaces[{i}]: 객체가 아니다"));
                        continue;
                    }
                    for k in INTERFACE_REQUIRED {
                        let ok = as_str(iface.get(k)).is_some_and(|s| !s.is_empty());
                        if !ok {
                            v.push(format!("supportedInterfaces[{i}].{k}: 필수 문자열"));
                        }
                    }
                    if let Some(bad) = unknown_keys(
                        iface,
                        &["url", "protocolBinding", "protocolVersion", "tenant"],
                    ) {
                        v.push(format!("supportedInterfaces[{i}]: 표준 밖 키 {bad}"));
                    }
                    if let Some(b) = as_str(iface.get("protocolBinding")) {
                        if !STANDARD_BINDINGS.contains(&b.as_ref())
                            && !is_uri(iface.get("protocolBinding"))?
                        {
                            v.push(format!("supportedInterfaces[{i}].protocolBinding={}: 표준 binding 또는 URI여야 한다", iface.get("protocolBinding").unwrap().repr()));
                        }
                    }
                }
            }
            _ => v.push("supportedInterfaces: 비어 있지 않은 배열".into()),
        }
    }
    for k in ["defaultInputModes", "defaultOutputModes"] {
        if let Some(x) = card.get(k).filter(|x| !x.is_null()) {
            let ok = x.items().is_some_and(|items| {
                !items.is_empty()
                    && items
                        .iter()
                        .all(|item| item.text().is_some_and(|text| !text.is_empty()))
            });
            if !ok {
                v.push(format!("{k}: 비어 있지 않은 문자열 배열"));
            }
        }
    }
    if let Some(caps) = card.get("capabilities").filter(|x| !x.is_null()) {
        if caps.is_object() {
            validate_capabilities(caps, &mut v)?;
        } else {
            v.push("capabilities: 객체여야 한다".into());
        }
    }
    if let Some(skills) = card.get("skills").filter(|x| !x.is_null()) {
        match skills.items() {
            Some(l) if !l.is_empty() => {
                let mut ids = vec![];
                for (i, skill) in l.into_iter().enumerate() {
                    if !skill.is_object() {
                        v.push(format!("skills[{i}]: 객체가 아니다"));
                        continue;
                    }
                    for k in SKILL_REQUIRED {
                        if skill.get(k).is_none() {
                            v.push(format!("skills[{i}].{k}: 필수"));
                        }
                    }
                    let allowed: Vec<&str> = SKILL_REQUIRED
                        .iter()
                        .chain(SKILL_EXTRA.iter())
                        .copied()
                        .collect();
                    if let Some(bad) = unknown_keys(skill, &allowed) {
                        v.push(format!("skills[{i}]: 표준 밖 키 {bad}"));
                    }
                    if let Some(t) = skill.get("tags") {
                        if t.items().is_none_or(|items| items.is_empty()) {
                            v.push(format!("skills[{i}].tags: 비어 있지 않은 배열"));
                        }
                    }
                    ids.push(skill_id(skill));
                }
                if has_duplicate_ids(&ids)? {
                    v.push("skills[].id 중복".into());
                }
            }
            _ => v.push("skills: 비어 있지 않은 배열".into()),
        }
    }
    if let Some(p) = card.get("provider").filter(|x| !x.is_null()) {
        let ok = p.is_object() && PROVIDER_REQUIRED.iter().all(|k| as_str(p.get(k)).is_some());
        if !ok {
            v.push("provider: {url, organization} 둘 다 필수 문자열".into());
        }
    }
    Ok(v)
}

fn validate_capabilities(caps: JsonRef<'_>, v: &mut Vec<String>) -> Result<(), Raised> {
    if let Some(bad) = unknown_keys(caps, &CAPABILITY_FIELDS) {
        v.push(format!("capabilities: 표준 밖 키 {bad}"));
    }
    for k in ["streaming", "pushNotifications", "extendedAgentCard"] {
        if let Some(x) = caps.get(k) {
            if x.type_name() != "bool" {
                v.push(format!("capabilities.{k}: bool"));
            }
        }
    }
    let extensions = match caps.get("extensions") {
        None => Vec::new(),
        Some(value) => value.items().unwrap_or_else(|| {
            v.push("capabilities.extensions: 배열".into());
            Vec::new()
        }),
    };
    let mut role = Vec::new();
    for (i, ext) in extensions.into_iter().enumerate() {
        if !ext.is_object() {
            v.push(format!("capabilities.extensions[{i}]: 객체가 아니다"));
            continue;
        }
        if let Some(bad) = unknown_keys(ext, &EXTENSION_FIELDS) {
            v.push(format!("capabilities.extensions[{i}]: 표준 밖 키 {bad}"));
        }
        if !is_uri(ext.get("uri"))? {
            v.push(format!("capabilities.extensions[{i}].uri: URI여야 한다"));
        }
        if let Some(r) = ext.get("required") {
            if r.type_name() != "bool" {
                v.push(format!("capabilities.extensions[{i}].required: bool"));
            }
        }
        if let Some(p) = ext.get("params") {
            if !p.is_object() {
                v.push(format!("capabilities.extensions[{i}].params: 객체"));
            }
        }
        if as_str(ext.get("uri")).as_deref() == Some(NODE_ROLE_EXT_URI) {
            role.push(ext);
        }
    }
    if role.len() != 1 {
        v.push(format!(
            "노드 역할 확장 {NODE_ROLE_EXT_URI} 는 정확히 1개여야 한다(현재 {})",
            role.len()
        ));
        return Ok(());
    }
    let ext = role[0];
    let required = ext
        .get("required")
        .is_some_and(|value| value.type_name() == "bool" && value.truthy());
    let empty_params = Value::Object(serde_json::Map::new());
    let params = ext
        .get("params")
        .filter(|value| value.truthy())
        .unwrap_or(JsonRef::Native(&empty_params));
    if !params.is_object() {
        // Ill-typed params retain the original membership and indexing diagnostics.
        not_mapping(&params.to_owned().into_legacy(), v)?;
        if !required {
            v.push("node-role 확장은 required: true".into());
        }
        return Ok(());
    }
    let missing: Vec<String> = NODE_ROLE_PARAMS
        .iter()
        .filter(|k| params.get(k).is_none())
        .map(|k| bb::repr(k))
        .collect();
    let extra = unknown_keys(params, &NODE_ROLE_PARAMS);
    if !missing.is_empty() {
        v.push(format!(
            "node-role 확장 params 누락: [{}]",
            missing.join(", ")
        ));
    }
    if let Some(extra) = extra {
        v.push(format!("node-role 확장 params 표준 밖 키: {extra}"));
    }
    if let Some(r) = params.get("rank") {
        if !matches!(r.type_name(), "NoneType" | "int" | "bool") {
            v.push("node-role.rank: 정수 또는 null(single)".into());
        }
    }
    if let Some(t) = params.get("tool_plane") {
        let ok = t
            .items()
            .is_some_and(|items| items.iter().all(|item| item.type_name() == "str"));
        if !ok {
            v.push("node-role.tool_plane: 문자열 배열".into());
        }
    }
    for k in [
        "topology",
        "sub_mode",
        "sub_mode_source",
        "rank_source",
        "identity_authority",
        "delivery_plane",
        "tool_plane_source",
    ] {
        if let Some(x) = params.get(k) {
            if x.text().is_none_or(|text| text.is_empty()) {
                v.push(format!("node-role.{k}: 비어 있지 않은 문자열"));
            }
        }
    }
    if !required {
        v.push("node-role 확장은 required: true".into());
    }
    Ok(())
}

/// The original with a truthy non-dict `params`: membership/iteration of a list or str, then the exception its
/// `params["rank"]`-style subscripts (or `in` on a non-container) raise.
#[allow(clippy::type_complexity)]
fn not_mapping(x: &PyValue, v: &mut Vec<String>) -> Result<(), Raised> {
    let (members, items): (Box<dyn Fn(&str) -> bool>, Vec<PyStr>) =
        match x {
            PyValue::List(l) => {
                let mut items = vec![];
                for i in l {
                    match i.peel() {
                        PyValue::Str(s) => items.push(s.clone()),
                        _ => return Err(Raised(
                            "TypeError: '<' not supported between instances (mixed params list)"
                                .into(),
                        )),
                    }
                }
                let owned = items.clone();
                (
                    Box::new(move |k: &str| owned.iter().any(|s| s.equals(k))),
                    items,
                )
            }
            PyValue::Str(s) => {
                let t = py::text(s);
                let chars = s
                    .code_points()
                    .iter()
                    .map(|&p| PyStr::from_code_points(vec![p]))
                    .collect();
                (Box::new(move |k: &str| t.contains(k)), chars)
            }
            other => {
                return Err(Raised(format!(
                    "TypeError: argument of type '{}' is not iterable",
                    other.type_name()
                )))
            }
        };
    let missing: Vec<String> = NODE_ROLE_PARAMS
        .iter()
        .filter(|k| !members(k))
        .map(|k| bb::repr(k))
        .collect();
    let extra: Vec<PyStr> = items
        .into_iter()
        .filter(|s| !NODE_ROLE_PARAMS.iter().any(|k| s.equals(k)))
        .collect();
    if !missing.is_empty() {
        v.push(format!(
            "node-role 확장 params 누락: [{}]",
            missing.join(", ")
        ));
    }
    if !extra.is_empty() {
        v.push(format!("node-role 확장 params 표준 밖 키: {}", {
            let mut keys = extra;
            keys.sort_by(|a, b| a.code_points().cmp(b.code_points()));
            format!(
                "[{}]",
                keys.iter().map(PyStr::repr).collect::<Vec<_>>().join(", ")
            )
        }));
    }
    let subscript = match x {
        PyValue::Str(_) => "TypeError: string indices must be integers, not 'str'",
        _ => "TypeError: list indices must be integers or slices, not str",
    };
    for k in [
        "rank",
        "tool_plane",
        "topology",
        "sub_mode",
        "sub_mode_source",
        "rank_source",
        "identity_authority",
        "delivery_plane",
        "tool_plane_source",
    ] {
        if members(k) {
            return Err(Raised(subscript.into()));
        }
    }
    Ok(())
}

fn skill_id(skill: JsonRef<'_>) -> JsonRef<'_> {
    // The historical decoder shares the NaN object used by Python hashing.
    if let JsonRef::Historical(PyValue::Dict(fields)) = skill {
        return JsonRef::Historical(fields.get("id").unwrap_or(&PyValue::None));
    }
    skill.get("id").unwrap_or(JsonRef::Native(&Value::Null))
}

fn legacy_skill_ids(ids: &[JsonRef<'_>]) -> Result<Vec<DictKey>, Raised> {
    let exact: Vec<_> = ids
        .iter()
        .map(|id| match id {
            JsonRef::Native(value) => PyValue::from(*value),
            JsonRef::Historical(value) => (*value).clone(),
        })
        .collect();
    hash_all(&exact)
}

fn has_duplicate_ids(ids: &[JsonRef<'_>]) -> Result<bool, Raised> {
    if ids
        .iter()
        .all(|id| matches!(id, JsonRef::Native(Value::String(_))))
    {
        let mut seen = std::collections::HashSet::new();
        return Ok(ids.iter().any(|id| !seen.insert(id.text().unwrap())));
    }
    Ok(distinct(&legacy_skill_ids(ids)?) != ids.len())
}

pub(crate) fn require_skills(card: JsonRef<'_>) -> Result<Vec<String>, Raised> {
    if !card.is_object() {
        return Err(Raised(format!(
            "AttributeError: '{}' object has no attribute 'get'",
            card.type_name()
        )));
    }
    let mut ids = Vec::new();
    if let Some(skills) = card.get("skills").filter(|value| value.truthy()) {
        if let Some(items) = skills.items() {
            ids.extend(
                items
                    .into_iter()
                    .filter(|item| item.is_object())
                    .map(skill_id),
            );
        } else if !skills.is_object() && skills.type_name() != "str" {
            return Err(Raised(format!(
                "TypeError: '{}' object is not iterable",
                skills.type_name()
            )));
        }
    }
    if ids.iter().any(|id| id.type_name() != "str") {
        legacy_skill_ids(&ids)?;
    }
    Ok(EXPECTED_SKILL_IDS
        .into_iter()
        .filter(|key| !ids.iter().any(|id| id.text().as_deref() == Some(key)))
        .map(|key| format!("skill 누락: {key}"))
        .collect())
}

pub fn fixture_card() -> PyValue {
    let text = format!(
        r#"{{"name": "fixture", "description": "fixture", "version": "2.0.0",
 "supportedInterfaces": [{{"url": "ssh://sub", "protocolBinding": "urn:test:ssh", "protocolVersion": "1.0"}}],
 "capabilities": {{"streaming": false, "extensions": [{{"uri": "{NODE_ROLE_EXT_URI}", "required": true,
   "params": {{"topology": "single", "sub_mode": "a2a-agent", "sub_mode_source": "derived-from-topology", "rank": null,
     "rank_source": "not-applicable:single", "identity_authority": "ssh-public-key", "delivery_plane": "dormant",
     "tool_plane": [], "tool_plane_source": "fixture"}}}}]}},
 "defaultInputModes": ["text/plain"], "defaultOutputModes": ["application/json"],
 "skills": [{}]}}"#,
        EXPECTED_SKILL_IDS
            .iter()
            .map(|k| format!(r#"{{"id": "{k}", "name": "{k}", "description": "{k}", "tags": ["{k}"], "inputModes": ["text/plain"], "outputModes": ["application/json"]}}"#))
            .collect::<Vec<_>>()
            .join(", ")
    );
    pyjson::loads(&text).expect("fixture card is JSON")
}

fn with<F: FnOnce(&mut PyDict)>(card: &PyValue, f: F) -> PyValue {
    let PyValue::Dict(mut d) = card.clone() else {
        unreachable!()
    };
    f(&mut d);
    PyValue::Dict(d)
}

fn self_test() -> i32 {
    let mut ok = true;
    let mut check = |name: &str, cond: bool| {
        println!("  [{}] {}", if cond { "PASS" } else { "FAIL" }, name);
        ok &= cond;
    };
    let vc = |c: &PyValue| {
        validate_card(JsonRef::Native(&Value::try_from(c).unwrap())).unwrap_or_default()
    };
    let any = |c: &PyValue, needle: &str| vc(c).iter().any(|m| m.contains(needle));
    let card = fixture_card();
    check(
        "metadata card contract",
        vc(&card).is_empty()
            && require_skills(JsonRef::Native(&Value::try_from(&card).unwrap()))
                .is_ok_and(|r| r.is_empty()),
    );
    let bad = with(&card, |d| {
        d.set(
            "node_identity",
            pyjson::loads(r#"{"role": "sub"}"#).unwrap(),
        )
    });
    check(
        "unknown top-level identity field rejected",
        any(&bad, "표준 밖 최상위"),
    );
    let bad =
        pyjson::loads(&py::dumps_unicode(&card).replace("urn:test:ssh", "ssh-claude-p")).unwrap();
    check("non-URI custom binding rejected", any(&bad, "URI"));
    let bad =
        pyjson::loads(&py::dumps_unicode(&card).replace(r#""tool_plane": [], "#, "")).unwrap();
    check("missing role capability rejected", any(&bad, "params 누락"));
    let bad = with(&card, |d| d.set("version", PyValue::Float(1.5)));
    check("float rejected", any(&bad, "float"));
    let bad = with(&card, |d| {
        if let Some(PyValue::List(l)) = d.get_mut("skills") {
            l.truncate(4);
        }
    });
    check(
        "missing skills reported",
        require_skills(JsonRef::Native(&Value::try_from(&bad).unwrap())).unwrap_or_default()
            == vec![
                "skill 누락: bench".to_string(),
                "skill 누락: publish".to_string(),
            ],
    );
    let bad = with(&card, |d| {
        d.set(
            "signatures",
            pyjson::loads(r#"[{"protected": "x", "signature": "y"}]"#).unwrap(),
        )
    });
    check("credential field rejected", any(&bad, "표준 밖 최상위"));
    println!("self-test: {}", if ok { "PASS" } else { "FAIL" });
    if ok {
        0
    } else {
        1
    }
}

static VALIDATE: Spec = Spec {
    prog: "agent_card_contract.sh validate",
    usage: include_str!("../help/agent_card_contract.validate.usage"),
    help: include_str!("../help/agent_card_contract.validate.help"),
    args: &[
        HELP,
        store(&["--card"]).required(),
        flag(&["--require-skills"]),
    ],
    subs: None,
};

pub static SPEC: Spec = Spec {
    prog: "agent_card_contract.sh",
    usage: include_str!("../help/agent_card_contract.usage"),
    help: include_str!("../help/agent_card_contract.help"),
    args: &[HELP, flag(&["--self-test"])],
    subs: Some(("cmd", &[("validate", &VALIDATE)])),
};

/// `json.load(open(path, encoding="utf-8"))`; `Err` = the traceback's last line.
pub(crate) fn load_card(path: &str) -> Result<OpenJson, Raised> {
    let text = bb::read_json_text(path)?;
    if let Some(value) = bb::native_json(&text) {
        return Ok(OpenJson::Native(value));
    }
    let exact = pyjson::loads_objects(&text).map_err(|e| match e {
        pyjson::LoadError::Decode { .. } => Raised(format!("json.decoder.JSONDecodeError: {e}")),
        pyjson::LoadError::TooDeep { .. } => Raised(format!("RecursionError: {e}")),
        _ => Raised(format!("ValueError: {e}")),
    })?;
    Ok(match Value::try_from(&exact) {
        Ok(value) => OpenJson::Native(value),
        Err(_) => OpenJson::Historical(exact),
    })
}

pub fn main(args: &[String]) -> i32 {
    let a = match argp::parse(&SPEC, args) {
        Outcome::Ok(p) => p,
        Outcome::Exit(c) => return c,
    };
    if a.flag(1) {
        return self_test();
    }
    let Some((_, sub)) = &a.sub else {
        argp::print_help_stdout(&SPEC);
        return EXIT_USAGE;
    };
    let path = sub.text(1).unwrap_or("");
    let run = || -> Result<i32, Raised> {
        let card = load_card(path)?;
        let mut violations = validate_card(card.as_ref())?;
        violations.extend(require_skills(card.as_ref())?);
        if !violations.is_empty() {
            eprintln!("[agent-card] 계약 위반:\n  - {}", violations.join("\n  - "));
            return Ok(EXIT_CONTRACT);
        }
        let card = card.as_ref();
        let skills = card
            .get("skills")
            .and_then(JsonRef::items)
            .map_or(0, |items| items.len());
        println!(
            "[agent-card] OK: metadata fields {} · skills {} · unsigned",
            card.fields().len(),
            skills
        );
        Ok(EXIT_OK)
    };
    match run() {
        Ok(c) => c,
        Err(r) => crate::raise::exit(&r),
    }
}

/// Python key equality of two hashable values (`1`, `1.0` and `True` are one key; a NaN only equals the same object).
fn same_key(a: &DictKey, b: &DictKey) -> bool {
    match (a, b) {
        (DictKey::Str(x), DictKey::Str(y)) => x == y,
        (DictKey::Other(x), DictKey::Other(y)) => x.identity == y.identity,
        _ => false,
    }
}
