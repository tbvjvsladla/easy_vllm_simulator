//! P1 file reading of `scan_node.py`: the flat `KEY=VALUE` / `KEY: value` greps of the compose and `.env.interconnect` files
//! (`_parse_nccl_lines`, `cross_validate`) and of `manifest.yaml` (`_read_manifest_line`, `read_manifest_field`,
//! `read_manifest_topology`). The bytes come through [`Files`], the explicit file boundary; the decoding (`open(path, encoding="utf-8")`:
//! strict UTF-8, universal newlines), the line grep and the decisions (absent is not unreadable; unreadable is `ManifestUnreadable`)
//! are here.

use crate::pyprofile::trim_space;
use crate::scan_node::{
    dict_of, raise, subscript, text, unsupported, Failure, Raised, Res, NCCL_KEYS,
};
use crate::scan_node::{fixture_equal, fixture_less_than};
use crate::scan_node_fixture::{FixtureFields, FixtureValue};
use crate::scan_node_probe::Interconnect;
use agent_runtime_support::encoding::{decode_utf8, DecodeReason};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::serde_json::{json, Map, Value};
use agent_runtime_support::sort_schedule::sort_indices;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The decoder's chunk: CPython's text layer decodes 8192 bytes at a time, so a decode error's `object`/positions are relative to that
/// chunk. Files longer than one chunk with invalid text are reported as not modelled.
const DECODE_CHUNK: usize = 8192;

/// An operating-system failure of `open()`/`read()`: `errno` and `strerror` as `OSError` carries them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFault {
    pub errno: i32,
    pub strerror: String,
}

/// The file boundary of P1. `path` is the file-system encoding of the argument (surrogate-escaped bytes). A real implementation reads the
/// operating system; checks hand in owned fixtures. No path is ever rewritten here.
pub trait Files {
    /// `os.path.exists(path)` after the embedded-NUL and type guards: any `stat` failure is "not there".
    fn exists(&self, path: &[u8]) -> bool;
    /// `open(path, encoding="utf-8")` followed by `read()`: the whole file, or the failure of the open/read.
    fn read(&self, path: &[u8]) -> Result<Vec<u8>, FileFault>;
}

fn type_name_error(prefix: &str, value: &FixtureValue) -> Failure {
    raise("TypeError", &format!("{prefix}, not {}", value.type_name()))
}

/// The `str` path of a call, or the error CPython raises for another type (`open`'s wording when `reading`, `os.stat`'s otherwise).
fn path_text(path: &FixtureValue, reading: bool) -> Res<Text<'static>> {
    match path.resolved() {
        FixtureValue::Text(own) => Ok(own.clone()),
        FixtureValue::Bool(_) | FixtureValue::Integer(_) => Err(unsupported(
            "an integer path is a file descriptor in the original and is not modelled",
        )),
        FixtureValue::Bytes(_) => Err(unsupported("a bytes path is not modelled")),
        other => Err(type_name_error(
            if reading {
                "expected str, bytes or os.PathLike object"
            } else {
                "stat: path should be string, bytes, os.PathLike or integer"
            },
            other,
        )),
    }
}

fn fs_bytes(path: &Text<'_>) -> Res<Vec<u8>> {
    path.to_os_bytes()
        .map(std::borrow::Cow::into_owned)
        .map_err(|error| raise("UnicodeEncodeError", &error.to_string()))
}

fn has_nul(path: &Text<'_>) -> bool {
    path.code_points().any(|point| point == 0)
}

/// The lines of a decoded text file (universal newlines) and the decode error that is raised only if the reader gets to the end.
struct Lines {
    lines: Vec<String>,
    deferred: Option<Raised>,
}

fn unicode_decode_error(object: &[u8], start: usize, end: usize, reason: &str) -> Raised {
    let message = if end == start + 1 {
        format!(
            "'utf-8' codec can't decode byte 0x{:02x} in position {start}: {reason}",
            object[start]
        )
    } else {
        format!(
            "'utf-8' codec can't decode bytes in position {start}-{}: {reason}",
            end - 1
        )
    };
    Raised {
        class: "UnicodeDecodeError",
        message: Text::from(message),
        ctor: vec![
            text("utf-8"),
            FixtureValue::Bytes(object.to_vec()),
            FixtureValue::integer(start),
            FixtureValue::integer(end),
            text(reason),
        ],
        ctor_kwargs: Vec::new(),
        cause: None,
    }
}

fn split_lines(valid: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut chars = valid.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' => lines.push(std::mem::take(&mut current)),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                lines.push(std::mem::take(&mut current));
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn decode_lines(bytes: &[u8]) -> Res<Lines> {
    match decode_utf8(bytes) {
        Ok(valid) => Ok(Lines {
            lines: split_lines(valid),
            deferred: None,
        }),
        Err(error) => {
            if bytes.len() > DECODE_CHUNK {
                return Err(unsupported(
                    "invalid UTF-8 in a file longer than the 8192-byte decoder chunk is not modelled",
                ));
            }
            let start = error.range.start;
            match error.reason {
                DecodeReason::UnexpectedEnd => {
                    // An incomplete sequence at the end waits in the incremental decoder; it fails only when the reader reaches the end.
                    let valid = std::str::from_utf8(&bytes[..start]).unwrap_or("");
                    let pending = &bytes[start..];
                    Ok(Lines {
                        lines: split_lines(valid),
                        deferred: Some(unicode_decode_error(
                            pending,
                            0,
                            pending.len(),
                            "unexpected end of data",
                        )),
                    })
                }
                reason => Err(Failure::Raised(unicode_decode_error(
                    bytes,
                    start,
                    error.range.end,
                    &reason.to_string(),
                ))),
            }
        }
    }
}

/// The error text of `OSError(errno, strerror, filename)`: `[Errno N] strerror: 'filename'`.
fn os_error_message(fault: &FileFault, filename: &Text<'_>) -> String {
    format!(
        "[Errno {}] {}: {}",
        fault.errno,
        fault.strerror,
        filename.repr()
    )
}

fn os_error(fault: &FileFault, filename: &Text<'_>) -> Raised {
    Raised {
        class: "OSError",
        message: Text::from(os_error_message(fault, filename)),
        ctor: vec![
            FixtureValue::integer(fault.errno),
            text(&fault.strerror),
            FixtureValue::Text(filename.clone().into_owned()),
        ],
        ctor_kwargs: Vec::new(),
        cause: None,
    }
}

type NcclFields = Vec<(&'static str, String)>;

fn read_nccl(files: &dyn Files, path: &Path, sep: Option<&str>) -> Res<NcclFields> {
    let path = path.as_os_str().as_bytes();
    if path.contains(&0) {
        return Err(raise("ValueError", "embedded null byte"));
    }
    let mut fields: NcclFields = Vec::new();
    let Ok(bytes) = files.read(path) else {
        return Ok(fields);
    };
    let decoded = decode_lines(&bytes)?;
    if let Some(sep) = sep.filter(|sep| !sep.is_empty()) {
        let prefixes = NCCL_KEYS.map(|key| (key, format!("{key}{sep}")));
        let space = trim_space;
        for line in &decoded.lines {
            let line = line.trim_matches(space);
            for (key, prefix) in &prefixes {
                if line.starts_with(prefix) {
                    // Fixture separators can also occur inside the key.
                    let (_, tail) = line.split_once(sep).expect("matched prefix");
                    let value = tail
                        .trim_matches(space)
                        .trim_matches('"')
                        .trim_matches(space);
                    let value = value.split_once('#').map_or(value, |(head, _)| head);
                    let value = value.trim_matches(space).trim_matches('"').to_owned();
                    if let Some((_, previous)) = fields.iter_mut().find(|(name, _)| name == key) {
                        *previous = value;
                    } else {
                        fields.push((key, value));
                    }
                }
            }
        }
    }
    if let Some(error) = decoded.deferred {
        return Err(Failure::Raised(error));
    }
    Ok(fields)
}

fn read_nccl_path(files: &dyn Files, path: &Text<'_>, sep: Option<&str>) -> Res<NcclFields> {
    if has_nul(path) {
        return Err(raise("ValueError", "embedded null byte"));
    }
    let bytes = fs_bytes(path)?;
    read_nccl(files, Path::new(OsStr::from_bytes(&bytes)), sep)
}

/// Read the fixture's dynamic path and separator.
pub fn parse_nccl_lines(
    files: &dyn Files,
    path: &FixtureValue,
    sep: &FixtureValue,
) -> Res<FixtureFields> {
    let Some(sep) = crate::scan_node::as_str(sep) else {
        return Err(unsupported(
            "`key + sep` with a non-string separator is not modelled",
        ));
    };
    let mut parsed = FixtureFields::default();
    for (key, value) in read_nccl_path(files, &path_text(path, true)?, sep.as_str())? {
        parsed.set(key, text(&value));
    }
    Ok(parsed)
}

struct DeployedNccl(Vec<(&'static str, String, &'static str)>);

impl DeployedNccl {
    fn merge(env: NcclFields, compose: NcclFields) -> Self {
        let mut fields: Vec<_> = env
            .into_iter()
            .map(|(key, value)| (key, value, "env.interconnect"))
            .collect();
        for (key, value) in compose {
            if let Some(entry) = fields.iter_mut().find(|entry| entry.0 == key) {
                *entry = (key, value, "compose");
            } else {
                fields.push((key, value, "compose"));
            }
        }
        Self(fields)
    }

    fn get(&self, key: &str) -> Option<(&str, &'static str)> {
        self.0
            .iter()
            .find(|entry| entry.0 == key)
            .map(|(_, value, source)| (value.as_str(), *source))
    }

    fn sources(&self) -> Map<String, Value> {
        self.0
            .iter()
            .map(|&(key, _, source)| (key.to_owned(), Value::from(source)))
            .collect()
    }
}

fn deployed_hcas(raw: &str) -> Vec<&str> {
    let mut hcas: Vec<_> = raw
        .trim_start_matches('=')
        .split(',')
        .filter(|hca| !hca.is_empty())
        .collect();
    hcas.sort_unstable();
    hcas
}

fn absent_reason(compose: &Text<'_>, env: Option<&Text<'_>>) -> Text<'static> {
    let mut reason = Text::from("NCCL env 부재(compose+env.interconnect 둘 다): compose=");
    reason.push_text(compose);
    reason.push_str(" env=");
    match env {
        Some(path) => reason.push_text(path),
        None => reason.push_str("(미지정)"),
    }
    reason
}

/// The missing reason can contain a surrogate-escaped filesystem name.
pub enum NcclValidation {
    Missing(Text<'static>),
    Compared(Value),
}

impl NcclValidation {
    pub fn into_report(self) -> FixtureValue {
        match self {
            Self::Missing(reason) => dict_of(vec![
                ("checked", FixtureValue::Bool(false)),
                ("reason", FixtureValue::Text(reason)),
            ]),
            Self::Compared(result) => FixtureValue::from_record(Record::from(result)),
        }
    }
}

/// NCCL comparison from observed interconnect facts and raw paths. Compose overrides env per key.
pub fn validate_nccl(
    ic: &Interconnect,
    compose: &Path,
    env: Option<&Path>,
    files: &dyn Files,
) -> Res<NcclValidation> {
    let env = env.filter(|path| !path.as_os_str().is_empty());
    let compose_fields = read_nccl(files, compose, Some(":"))?;
    let env_fields = env
        .map(|path| read_nccl(files, path, Some("=")))
        .transpose()?
        .unwrap_or_default();
    let merged = DeployedNccl::merge(env_fields, compose_fields);
    if merged.0.is_empty() {
        let env = env.map(|path| Text::from_os_bytes(path.as_os_str().as_bytes()));
        return Ok(NcclValidation::Missing(absent_reason(
            &Text::from_os_bytes(compose.as_os_str().as_bytes()),
            env.as_ref(),
        )));
    }

    let mut checks = Vec::new();
    let mut all_match = true;
    let mut check = |field: &str, scanned: Value, deployed: Value, source: &str, matched| {
        all_match &= matched;
        checks.push(json!({"field": field, "scanned": scanned, "deployed": deployed, "source": source, "match": matched}));
    };
    if let Some((raw, source)) = merged.get("NCCL_IB_HCA") {
        let deployed = deployed_hcas(raw);
        let mut scanned: Vec<_> = ic.hcas.iter().map(String::as_str).collect();
        scanned.sort_unstable();
        check(
            "hca_devices",
            json!(ic.hcas),
            json!(deployed),
            source,
            scanned == deployed,
        );
    }
    if let Some((deployed, source)) = merged.get("NCCL_IB_GID_INDEX") {
        let scanned = ic.deployed_gid_text();
        check(
            "gid_index",
            json!(scanned),
            json!(deployed),
            source,
            scanned == deployed,
        );
    }
    if let Some((deployed, source)) = merged.get("NCCL_SOCKET_IFNAME") {
        let scanned = ic.socket_iface();
        check(
            "socket_iface",
            json!(scanned),
            json!(deployed),
            source,
            scanned == Some(deployed),
        );
    }
    Ok(NcclValidation::Compared(json!({
        "checked": true, "all_match": all_match, "sources": merged.sources(), "checks": checks,
    })))
}

/// `cross_validate(ic, compose_path, env_interconnect_path)`: the scanned interconnect against the deployed NCCL values of the two sources.
pub fn cross_validate(
    ic: &FixtureValue,
    compose_path: &FixtureValue,
    env_interconnect_path: &FixtureValue,
    files: &dyn Files,
) -> Res<FixtureValue> {
    let compose = path_text(compose_path, true)?;
    let compose_fields = read_nccl_path(files, &compose, Some(":"))?;
    let env = env_interconnect_path
        .is_truthy()
        .then(|| path_text(env_interconnect_path, true))
        .transpose()?;
    let env_fields = env
        .as_ref()
        .map(|path| read_nccl_path(files, path, Some("=")))
        .transpose()?
        .unwrap_or_default();
    let merged = DeployedNccl::merge(env_fields, compose_fields);
    if merged.0.is_empty() {
        return Ok(NcclValidation::Missing(absent_reason(&compose, env.as_ref())).into_report());
    }
    let mut checks: Vec<FixtureValue> = Vec::new();
    let mut matches: Vec<bool> = Vec::new();
    if let Some((raw, source)) = merged.get("NCCL_IB_HCA") {
        let deployed = FixtureValue::List(deployed_hcas(raw).into_iter().map(text).collect());
        let hcas = subscript(ic, "hca_devices")?;
        let scanned = hcas.elements()?;
        let order = sort_indices(scanned.len(), &|a, b| {
            fixture_less_than(&scanned[a], &scanned[b])
        })?;
        let FixtureValue::List(devices) = &deployed else {
            unreachable!("list of deployed HCAs")
        };
        let matched = order.len() == devices.len()
            && order
                .into_iter()
                .zip(devices)
                .all(|(position, device)| fixture_equal(&scanned[position], device));
        matches.push(matched);
        checks.push(dict_of(vec![
            ("field", text("hca_devices")),
            ("scanned", hcas),
            ("deployed", deployed),
            ("source", text(source)),
            ("match", FixtureValue::Bool(matched)),
        ]));
    }
    if let Some((deployed, source)) = merged.get("NCCL_IB_GID_INDEX") {
        let scanned = FixtureValue::Text(subscript(ic, "gid_index")?.display_text());
        let deployed = text(deployed);
        let matched = fixture_equal(&scanned, &deployed);
        matches.push(matched);
        checks.push(dict_of(vec![
            ("field", text("gid_index")),
            ("scanned", scanned),
            ("deployed", deployed),
            ("source", text(source)),
            ("match", FixtureValue::Bool(matched)),
        ]));
    }
    if let Some((deployed, source)) = merged.get("NCCL_SOCKET_IFNAME") {
        let scanned = subscript(ic, "socket_iface")?;
        let deployed = text(deployed);
        let matched = fixture_equal(&scanned, &deployed);
        matches.push(matched);
        checks.push(dict_of(vec![
            ("field", text("socket_iface")),
            ("scanned", scanned),
            ("deployed", deployed),
            ("source", text(source)),
            ("match", FixtureValue::Bool(matched)),
        ]));
    }
    Ok(dict_of(vec![
        ("checked", FixtureValue::Bool(true)),
        ("all_match", FixtureValue::Bool(matches.iter().all(|m| *m))),
        (
            "sources",
            FixtureValue::from_record(Record::from(Value::Object(merged.sources()))),
        ),
        ("checks", FixtureValue::List(checks)),
    ]))
}

/// `_read_manifest_line(path, prefix)`: the value of the first line starting with `prefix`; `None` when the file is absent or has no such line;
/// `ManifestUnreadable` (from the `OSError`) when it exists and cannot be read.
pub fn read_manifest_line_of(
    files: &dyn Files,
    path: &FixtureValue,
    prefix: &FixtureValue,
) -> Res<FixtureValue> {
    let Some(prefix) = crate::scan_node::as_str(prefix) else {
        return Err(unsupported(
            "`line.startswith(prefix)` with a non-string prefix is not modelled",
        ));
    };
    read_manifest_value(files, path, prefix)
}

/// An existing manifest can be unreadable or contain invalid text.
#[derive(Debug)]
pub enum ManifestReadError {
    Unreadable {
        path: std::path::PathBuf,
        fault: FileFault,
    },
    InvalidText(Failure),
}

impl ManifestReadError {
    pub fn unreadable_message(path: &Path, fault: &FileFault) -> Text<'static> {
        let mut message = Text::from_os_bytes(path.as_os_str().as_bytes()).into_owned();
        let cause = os_error_message(fault, &message);
        message.push_str(": ");
        message.push_str(&cause);
        message
    }

    pub fn into_failure(self) -> Failure {
        match self {
            Self::InvalidText(failure) => failure,
            Self::Unreadable { path, fault } => {
                let mut message = Text::from_os_bytes(path.as_os_str().as_bytes()).into_owned();
                let cause = os_error(&fault, &message);
                message.push_str(": ");
                message.push_text(&cause.message);
                Failure::Raised(Raised {
                    class: "ManifestUnreadable",
                    ctor: vec![FixtureValue::Text(message.clone())],
                    ctor_kwargs: Vec::new(),
                    message,
                    cause: Some(Box::new(cause)),
                })
            }
        }
    }
}

fn read_manifest_line(
    files: &dyn Files,
    path: &Path,
    prefix: Option<&str>,
) -> Result<Option<String>, ManifestReadError> {
    let path_bytes = path.as_os_str().as_bytes();
    if path_bytes.contains(&0) || !files.exists(path_bytes) {
        return Ok(None);
    }
    let bytes = files
        .read(path_bytes)
        .map_err(|fault| ManifestReadError::Unreadable {
            path: path.to_path_buf(),
            fault,
        })?;
    let decoded = decode_lines(&bytes).map_err(ManifestReadError::InvalidText)?;
    let space = trim_space;
    for line in &decoded.lines {
        let stripped = line.trim_matches(space);
        if prefix.is_some_and(|prefix| stripped.starts_with(prefix)) {
            let Some((_, after)) = stripped.split_once(':') else {
                continue;
            };
            let value = after.split_once('#').map_or(after, |(head, _)| head);
            return Ok(Some(value.trim_matches(space).trim_matches('"').to_owned()));
        }
    }
    if let Some(error) = decoded.deferred {
        return Err(ManifestReadError::InvalidText(Failure::Raised(error)));
    }
    Ok(None)
}

/// Read the first matching top-level `key: value`. Paths retain their filesystem bytes.
pub fn read_manifest_field(
    files: &dyn Files,
    path: &Path,
    key: &str,
) -> Result<Option<String>, ManifestReadError> {
    read_manifest_line(files, path, Some(&format!("{key}:")))
}

/// Read the manifest's `topology:` value.
pub fn read_manifest_topology(
    files: &dyn Files,
    path: &Path,
) -> Result<Option<String>, ManifestReadError> {
    read_manifest_line(files, path, Some("topology:"))
}

fn read_manifest_value(
    files: &dyn Files,
    path: &FixtureValue,
    prefix: &Text<'_>,
) -> Res<FixtureValue> {
    // A prefix containing a surrogate cannot match decoded UTF-8, but file errors still apply.
    let path = path_text(path, false)?;
    if has_nul(&path) {
        return Ok(FixtureValue::Null);
    }
    let bytes = fs_bytes(&path)?;
    let found = read_manifest_line(files, Path::new(OsStr::from_bytes(&bytes)), prefix.as_str())
        .map_err(ManifestReadError::into_failure)?;
    Ok(found.as_deref().map_or(FixtureValue::Null, text))
}

/// Replay the typed fixture's key and path validation before reading the manifest.
pub fn read_manifest_field_value(
    files: &dyn Files,
    path: &FixtureValue,
    key: &FixtureValue,
) -> Res<FixtureValue> {
    let prefix = match key.resolved() {
        FixtureValue::Text(own) => {
            let mut joined = own.clone();
            joined.push_str(":");
            joined
        }
        other @ (FixtureValue::List(_) | FixtureValue::Tuple(_)) => {
            return Err(raise(
                "TypeError",
                &format!(
                    "can only concatenate {name} (not \"str\") to {name}",
                    name = other.type_name()
                ),
            ))
        }
        other => {
            return Err(raise(
                "TypeError",
                &format!(
                    "unsupported operand type(s) for +: '{}' and 'str'",
                    other.type_name()
                ),
            ))
        }
    };
    read_manifest_value(files, path, &prefix)
}

/// Replay the typed fixture's path validation before reading the topology.
pub fn read_manifest_topology_value(files: &dyn Files, path: &FixtureValue) -> Res<FixtureValue> {
    read_manifest_value(files, path, &Text::from("topology:"))
}
