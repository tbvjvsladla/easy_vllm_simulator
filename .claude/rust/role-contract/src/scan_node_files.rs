//! P1 file reading of `scan_node.py`: the flat `KEY=VALUE` / `KEY: value` greps of the compose and `.env.interconnect` files
//! (`_parse_nccl_lines`, `cross_validate`) and of `manifest.yaml` (`_read_manifest_line`, `read_manifest_field`,
//! `read_manifest_topology`). The bytes come through [`Files`], the explicit file boundary; the decoding (`open(path, encoding="utf-8")`:
//! strict UTF-8, universal newlines), the line grep and the decisions (absent is not unreadable; unreadable is `ManifestUnreadable`)
//! are here.

use crate::scan_node::{
    dict_of, none_if_absent, raise, sorted_values, subscript, text, unsupported, Failure, Raised,
    Res, NCCL_KEYS,
};
use crate::scan_node_probe::Interconnect;
use agent_runtime_support::pydyn::iterate;
use agent_runtime_support::pysort::py_eq;
use agent_runtime_support::pystr::{is_python_space, PyStr};
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use agent_runtime_support::serde_json::{json, Map, Value};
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

fn type_name_error(prefix: &str, value: &PyValue) -> Failure {
    raise("TypeError", &format!("{prefix}, not {}", value.type_name()))
}

/// The `str` path of a call, or the error CPython raises for another type (`open`'s wording when `reading`, `os.stat`'s otherwise).
fn path_text(path: &PyValue, reading: bool) -> Res<PyStr> {
    match path.peel() {
        PyValue::Str(own) => Ok(own.clone()),
        PyValue::Bool(_) | PyValue::Int(_) => Err(unsupported(
            "an integer path is a file descriptor in the original and is not modelled",
        )),
        PyValue::Bytes(_) => Err(unsupported("a bytes path is not modelled")),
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

fn fs_bytes(path: &PyStr) -> Res<Vec<u8>> {
    path.to_surrogateescape_bytes()
        .map_err(|error| raise("UnicodeEncodeError", &error.message()))
}

fn has_nul(path: &PyStr) -> bool {
    path.code_points().contains(&0)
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
        message: PyStr::new(&message),
        ctor: vec![
            text("utf-8"),
            PyValue::Bytes(object.to_vec()),
            PyValue::int(start),
            PyValue::int(end),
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
    match std::str::from_utf8(bytes) {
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
            let start = error.valid_up_to();
            match error.error_len() {
                Some(length) => {
                    let lead = bytes[start];
                    let reason = if (0x80..=0xC1).contains(&lead) || lead >= 0xF5 {
                        "invalid start byte"
                    } else {
                        "invalid continuation byte"
                    };
                    let end = if reason == "invalid start byte" {
                        start + 1
                    } else {
                        start + length
                    };
                    Err(Failure::Raised(unicode_decode_error(
                        bytes, start, end, reason,
                    )))
                }
                None => {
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
            }
        }
    }
}

/// The error text of `OSError(errno, strerror, filename)`: `[Errno N] strerror: 'filename'`.
fn os_error(fault: &FileFault, filename: &PyStr) -> Raised {
    let message = format!(
        "[Errno {}] {}: {}",
        fault.errno,
        fault.strerror,
        filename.repr()
    );
    Raised {
        class: "OSError",
        message: PyStr::new(&message),
        ctor: vec![
            PyValue::int(fault.errno),
            text(&fault.strerror),
            PyValue::Str(filename.clone()),
        ],
        ctor_kwargs: Vec::new(),
        cause: None,
    }
}

type NcclFields = Vec<(&'static str, String)>;

fn read_nccl(files: &dyn Files, path: &[u8], sep: Option<&str>) -> Res<NcclFields> {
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
        let space = |ch: char| is_python_space(u32::from(ch));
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

fn parse_nccl_path(files: &dyn Files, path: &PyStr, sep: &PyStr) -> Res<PyDict> {
    if has_nul(path) {
        return Err(raise("ValueError", "embedded null byte"));
    }
    let mut parsed = PyDict::new();
    for (key, value) in read_nccl(files, &fs_bytes(path)?, sep.to_utf8().as_deref())? {
        parsed.set(key, text(&value));
    }
    Ok(parsed)
}

/// Read the fixture's dynamic path and separator.
pub fn parse_nccl_lines(files: &dyn Files, path: &PyValue, sep: &PyValue) -> Res<PyDict> {
    let Some(sep) = crate::scan_node::as_str(sep) else {
        return Err(unsupported(
            "`key + sep` with a non-string separator is not modelled",
        ));
    };
    parse_nccl_path(files, &path_text(path, true)?, sep)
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

fn absent_reason(compose: &PyStr, env: Option<&PyStr>) -> PyStr {
    let mut reason = PyStr::new("NCCL env 부재(compose+env.interconnect 둘 다): compose=");
    reason.push_py(compose);
    reason.push_str(" env=");
    match env {
        Some(path) => reason.push_py(path),
        None => reason.push_str("(미지정)"),
    }
    reason
}

/// The missing reason can contain a surrogate-escaped filesystem name.
pub enum NcclValidation {
    Missing(PyStr),
    Compared(Value),
}

impl NcclValidation {
    pub fn into_report(self) -> PyValue {
        match self {
            Self::Missing(reason) => dict_of(vec![
                ("checked", PyValue::Bool(false)),
                ("reason", PyValue::Str(reason)),
            ]),
            Self::Compared(result) => PyValue::from(result),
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
    let compose = compose.as_os_str().as_encoded_bytes();
    let env = env
        .map(|path| path.as_os_str().as_encoded_bytes())
        .filter(|bytes| !bytes.is_empty());
    let compose_fields = read_nccl(files, compose, Some(":"))?;
    let env_fields = env
        .map(|path| read_nccl(files, path, Some("=")))
        .transpose()?
        .unwrap_or_default();
    let merged = DeployedNccl::merge(env_fields, compose_fields);
    if merged.0.is_empty() {
        let env = env.map(PyStr::from_surrogateescape);
        return Ok(NcclValidation::Missing(absent_reason(
            &PyStr::from_surrogateescape(compose),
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

fn lstrip_equals(value: &PyStr) -> PyStr {
    let points = value.code_points();
    let start = points
        .iter()
        .position(|&p| p != u32::from(b'='))
        .unwrap_or(points.len());
    PyStr::from_code_points(points[start..].to_vec())
}

fn str_value(value: &PyValue) -> PyStr {
    value.display_text()
}

/// `cross_validate(ic, compose_path, env_interconnect_path)`: the scanned interconnect against the deployed NCCL values of the two sources.
pub fn cross_validate(
    ic: &PyValue,
    compose_path: &PyValue,
    env_interconnect_path: &PyValue,
    files: &dyn Files,
) -> Res<PyValue> {
    let compose = path_text(compose_path, true)?;
    let nccl = parse_nccl_path(files, &compose, &PyStr::new(":"))?;
    let env = env_interconnect_path
        .is_truthy()
        .then(|| path_text(env_interconnect_path, true))
        .transpose()?;
    let env_nccl = env
        .as_ref()
        .map(|path| parse_nccl_path(files, path, &PyStr::new("=")))
        .transpose()?
        .unwrap_or_default();
    let mut merged = PyDict::new();
    let mut sources = PyDict::new();
    for (key, value) in env_nccl.iter() {
        merged.insert(key.clone(), value.clone());
        sources.insert(key.clone(), text("env.interconnect"));
    }
    for (key, value) in nccl.iter() {
        merged.insert(key.clone(), value.clone());
        sources.insert(key.clone(), text("compose"));
    }
    if merged.is_empty() {
        let reason = absent_reason(&compose, env.as_ref());
        return Ok(dict_of(vec![
            ("checked", PyValue::Bool(false)),
            ("reason", PyValue::Str(reason)),
        ]));
    }
    let merged_get = |key: &str| -> PyValue { none_if_absent(merged.get(key)) };
    let source_of = |key: &str| -> PyValue { none_if_absent(sources.get(key)) };
    let mut checks: Vec<PyValue> = Vec::new();
    let mut matches: Vec<bool> = Vec::new();
    if merged.contains_key("NCCL_IB_HCA") {
        let raw = match merged_get("NCCL_IB_HCA").peel() {
            PyValue::Str(own) => lstrip_equals(own),
            _ => unreachable!("a parsed NCCL value is a string"),
        };
        let mut deployed: Vec<PyValue> = raw
            .code_points()
            .split(|&p| p == u32::from(b','))
            .filter(|piece| !piece.is_empty())
            .map(|piece| PyValue::Str(PyStr::from_code_points(piece.to_vec())))
            .collect();
        deployed = sorted_values(deployed)?;
        let hcas = subscript(ic, "hca_devices")?;
        let scanned_sorted = sorted_values(iterate(&subscript(ic, "hca_devices")?)?)?;
        let matched = py_eq(
            &PyValue::List(scanned_sorted),
            &PyValue::List(deployed.clone()),
        );
        matches.push(matched);
        checks.push(dict_of(vec![
            ("field", text("hca_devices")),
            ("scanned", hcas),
            ("deployed", PyValue::List(deployed)),
            ("source", source_of("NCCL_IB_HCA")),
            ("match", PyValue::Bool(matched)),
        ]));
    }
    if merged.contains_key("NCCL_IB_GID_INDEX") {
        let deployed = merged_get("NCCL_IB_GID_INDEX");
        let scanned = PyValue::Str(str_value(&subscript(ic, "gid_index")?));
        let matched = py_eq(
            &PyValue::Str(str_value(&subscript(ic, "gid_index")?)),
            &deployed,
        );
        matches.push(matched);
        checks.push(dict_of(vec![
            ("field", text("gid_index")),
            ("scanned", scanned),
            ("deployed", deployed),
            ("source", source_of("NCCL_IB_GID_INDEX")),
            ("match", PyValue::Bool(matched)),
        ]));
    }
    if merged.contains_key("NCCL_SOCKET_IFNAME") {
        let scanned = subscript(ic, "socket_iface")?;
        let deployed = merged_get("NCCL_SOCKET_IFNAME");
        let matched = py_eq(&subscript(ic, "socket_iface")?, &deployed);
        matches.push(matched);
        checks.push(dict_of(vec![
            ("field", text("socket_iface")),
            ("scanned", scanned),
            ("deployed", deployed),
            ("source", source_of("NCCL_SOCKET_IFNAME")),
            ("match", PyValue::Bool(matched)),
        ]));
    }
    Ok(dict_of(vec![
        ("checked", PyValue::Bool(true)),
        ("all_match", PyValue::Bool(matches.iter().all(|m| *m))),
        ("sources", PyValue::Dict(sources.clone())),
        ("checks", PyValue::List(checks)),
    ]))
}

/// `_read_manifest_line(path, prefix)`: the value of the first line starting with `prefix`; `None` when the file is absent or has no such line;
/// `ManifestUnreadable` (from the `OSError`) when it exists and cannot be read.
pub fn read_manifest_line_of(files: &dyn Files, path: &PyValue, prefix: &PyValue) -> Res<PyValue> {
    let Some(prefix) = crate::scan_node::as_str(prefix) else {
        return Err(unsupported(
            "`line.startswith(prefix)` with a non-string prefix is not modelled",
        ));
    };
    read_manifest_value(files, path, prefix)
}

fn read_manifest_line(
    files: &dyn Files,
    path: &PyStr,
    prefix: Option<&str>,
) -> Res<Option<String>> {
    if has_nul(path) {
        return Ok(None);
    }
    let path_bytes = fs_bytes(path)?;
    if !files.exists(&path_bytes) {
        return Ok(None);
    }
    let bytes = match files.read(&path_bytes) {
        Ok(bytes) => bytes,
        Err(fault) => {
            let cause = os_error(&fault, path);
            let mut message = path.clone();
            message.push_str(": ");
            message.push_py(&cause.message);
            return Err(Failure::Raised(Raised {
                class: "ManifestUnreadable",
                ctor: vec![PyValue::Str(message.clone())],
                ctor_kwargs: Vec::new(),
                message,
                cause: Some(Box::new(cause)),
            }));
        }
    };
    let decoded = decode_lines(&bytes)?;
    let space = |ch: char| is_python_space(u32::from(ch));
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
        return Err(Failure::Raised(error));
    }
    Ok(None)
}

/// Read the first matching top-level `key: value`. Paths retain their filesystem bytes.
pub fn read_manifest_field(files: &dyn Files, path: &PyStr, key: &str) -> Res<Option<String>> {
    read_manifest_line(files, path, Some(&format!("{key}:")))
}

/// Read the manifest's `topology:` value.
pub fn read_manifest_topology(files: &dyn Files, path: &PyStr) -> Res<Option<String>> {
    read_manifest_line(files, path, Some("topology:"))
}

fn read_manifest_value(files: &dyn Files, path: &PyValue, prefix: &PyStr) -> Res<PyValue> {
    // A prefix containing a surrogate cannot match decoded UTF-8, but file errors still apply.
    let found = read_manifest_line(files, &path_text(path, false)?, prefix.to_utf8().as_deref())?;
    Ok(found.as_deref().map_or(PyValue::None, text))
}

/// Replay the typed fixture's key and path validation before reading the manifest.
pub fn read_manifest_field_value(files: &dyn Files, path: &PyValue, key: &PyValue) -> Res<PyValue> {
    let prefix = match key.peel() {
        PyValue::Str(own) => {
            let mut joined = own.clone();
            joined.push_str(":");
            joined
        }
        other @ (PyValue::List(_) | PyValue::Tuple(_)) => {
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
pub fn read_manifest_topology_value(files: &dyn Files, path: &PyValue) -> Res<PyValue> {
    let found = read_manifest_topology(files, &path_text(path, false)?)?;
    Ok(found.as_deref().map_or(PyValue::None, text))
}
