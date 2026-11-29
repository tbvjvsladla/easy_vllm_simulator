//! Private bridge of the in-process importers of `manifest_contract.py` (`render_sub_env`, `scan_node`, `render_dockerfile`,
//! `harness_permission_probe`, `publish_install_request`, the claim predicates, the hint evidence loader): one request on standard input,
//! one answer on standard output, selected by `MANIFEST_CONTRACT_BRIDGE` in the `manifest_contract` executable (the public command line gains
//! no argument and the bin count does not change).
//!
//! **Wire (`manifest-contract-bridge/1`).** Values are the typed graph of [`crate::typed_wire`]. Answers: `returned` (a plan, a value, a
//! reference or the main answer), `raised` (the exception class and the constructor facts that rebuild the exact object; the traceback frames are
//! NOT carried: U2 stays open), `unsupported` (a shape outside the supported typed set, reported before any business, never answered by guessing).
//! The process exits 0 for all three: the transport succeeded, the API outcome is data.
//!
//! The Python side marshals types and assembles results from its ORIGINAL input objects; every decision (flag, reason, exit code, tp, warnings,
//! which role names which entry, truthiness, topology comparison, git branch, grammar classification of `main` argv) is made here.

use crate::manifest_contract::Environment;
use crate::typed_wire::{hex_encode, wtf8_encode, Decoder, TIMESTAMP_UNSUPPORTED};
use agent_runtime_support::pyjson::loads_text;
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue, Typed};
use role_contract::load::LoadFailure;
use role_contract::manifest_gate::api::{
    effective_model_source_which, evaluate_contract_plan, load_manifest_answer, manifest_tp_answer,
    resolve_topology_answer, PlanEntry, RoleSource, TopologyAnswer, ValueSource,
};
use role_contract::manifest_gate::{GateFailure, Raised, Step};
use role_contract::manifest_gate_cli::{execute, parse_exact, GitBranch};
use role_contract::pyprofile;
use num_bigint::Sign;
use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

pub const BRIDGE_ENV: &str = "MANIFEST_CONTRACT_BRIDGE";
/// The file the REQUEST arrives in (a private file the adapter wrote with mode 0600 and removes after the answer): no descriptor other than
/// the caller's own is handed to this process, so neither this process nor the `git` child of `resolve_topology` inherits an extra one, and
/// the caller's standard input stays the caller's. Absent: the request is read from standard input (direct use of the bridge).
pub const BRIDGE_REQUEST_ENV: &str = "MANIFEST_CONTRACT_BRIDGE_REQUEST";
pub const PROTOCOL: &str = "manifest-contract-bridge/1";

/// The request bytes: from the file named by [`BRIDGE_REQUEST_ENV`] or, without the variable, from standard input.
pub fn read_request() -> Result<Vec<u8>, String> {
    use std::io::Read;
    match std::env::var_os(BRIDGE_REQUEST_ENV) {
        Some(path) if !path.is_empty() => std::fs::read(&path).map_err(|error| {
            format!(
                "the request file {} cannot be read: {error}",
                path.to_string_lossy()
            )
        }),
        _ => {
            let mut request = Vec::new();
            std::io::stdin()
                .lock()
                .read_to_end(&mut request)
                .map_err(|error| error.to_string())?;
            Ok(request)
        }
    }
}

fn object(entries: Vec<(&str, PyValue)>) -> PyValue {
    let mut dict = PyDict::new();
    for (key, value) in entries {
        dict.set(key, value);
    }
    PyValue::Dict(dict)
}

fn opt(value: Option<PyValue>) -> PyValue {
    value.unwrap_or(PyValue::None)
}

fn text_value(text: &PyStr) -> PyValue {
    let mut encoder = Encoder::new();
    encoder
        .encode(&PyValue::Str(text.clone()))
        .expect("text always encodes")
}

fn returned(entries: Vec<(&str, PyValue)>) -> PyValue {
    let mut all = vec![("status", PyValue::str("returned"))];
    all.extend(entries);
    object(all)
}

fn unsupported(boundary: &str, detail: &str) -> PyValue {
    object(vec![
        ("status", PyValue::str("unsupported")),
        ("boundary", PyValue::str(boundary)),
        ("detail", PyValue::str(detail)),
    ])
}

fn step_value(step: &Step) -> PyValue {
    match step {
        Step::Arg(index) => object(vec![("arg", PyValue::int(*index as i64))]),
        Step::Key(key) => object(vec![("key", PyValue::str(key))]),
        Step::Index(index) => object(vec![("index", PyValue::int(*index as i64))]),
    }
}

fn raised_gate(raised: &Raised) -> PyValue {
    object(vec![
        ("status", PyValue::str("raised")),
        ("cls", PyValue::str(raised.class)),
        ("kind", PyValue::str("plain")),
        ("message", text_value(&raised.message)),
        ("name", opt(raised.name.as_deref().map(PyValue::str))),
        (
            "obj",
            opt(raised
                .obj
                .as_ref()
                .map(|path| PyValue::List(path.iter().map(step_value).collect()))),
        ),
    ])
}

fn gate_failure(failure: &GateFailure) -> PyValue {
    match failure {
        GateFailure::Raised(raised) => raised_gate(raised),
        GateFailure::Unsupported { boundary, detail } => unsupported(boundary, detail),
    }
}

fn plain(cls: &str, message: &str) -> PyValue {
    object(vec![
        ("status", PyValue::str("raised")),
        ("cls", PyValue::str(cls)),
        ("kind", PyValue::str("plain")),
        ("message", str_value(message)),
        ("name", PyValue::None),
        ("obj", PyValue::None),
    ])
}

fn load_failure(failure: &LoadFailure) -> PyValue {
    match failure {
        LoadFailure::NotPathLike(name) => plain(
            "TypeError",
            &format!("expected str, bytes or os.PathLike object, not {name}"),
        ),
        LoadFailure::EmbeddedNull => plain("ValueError", "embedded null byte"),
        LoadFailure::Os { error, filename } => {
            let number = error.raw_os_error().unwrap_or(0);
            let text = error.to_string();
            let strerror = text
                .rsplit_once(" (os error ")
                .map_or(text.clone(), |(head, _)| head.to_string());
            object(vec![
                ("status", PyValue::str("raised")),
                ("cls", PyValue::str("OSError")),
                ("kind", PyValue::str("os")),
                ("errno", PyValue::int(i64::from(number))),
                ("strerror", str_value(&strerror)),
                ("filename", text_value(filename)),
                ("message", str_value(&text)),
                ("name", PyValue::None),
                ("obj", PyValue::None),
            ])
        }
        LoadFailure::Yaml(error) => plain("YAMLError", &error.to_string()),
        LoadFailure::Unsupported { boundary, detail } => unsupported(boundary, detail),
    }
}

fn args_of(request: &PyValue) -> Result<Vec<PyValue>, String> {
    Ok(items_of(field(request, "args")?)?.to_vec())
}

fn plan_value(plan: &[PlanEntry]) -> Result<PyValue, String> {
    let mut entries = Vec::new();
    for entry in plan {
        entries.push(match entry {
            PlanEntry::Input { key, name } => object(vec![
                ("key", PyValue::str(key)),
                ("from", PyValue::str("input")),
                ("name", PyValue::str(name)),
            ]),
            PlanEntry::Value { key, value } => object(vec![
                ("key", PyValue::str(key)),
                ("from", PyValue::str("value")),
                ("v", Encoder::new().encode(value)?),
            ]),
            PlanEntry::EffectiveMap { key, entries: map } => object(vec![
                ("key", PyValue::str(key)),
                ("from", PyValue::str("effective_map")),
                (
                    "entries",
                    PyValue::List(
                        map.iter()
                            .map(|entry| {
                                object(vec![
                                    ("node", PyValue::int(entry.node as i64)),
                                    (
                                        "role",
                                        match &entry.role {
                                            RoleSource::NodeRole => PyValue::str("node_role"),
                                            RoleSource::Fallback(text) => {
                                                object(vec![("text", PyValue::str(text))])
                                            }
                                        },
                                    ),
                                    (
                                        "value",
                                        PyValue::str(match entry.value {
                                            ValueSource::NodeModelSource => "node_model_source",
                                            ValueSource::TopModelSource => "top_model_source",
                                        }),
                                    ),
                                ])
                            })
                            .collect(),
                    ),
                ),
            ]),
        });
    }
    Ok(PyValue::List(entries))
}

/// Text of a wire string as raw bytes the way Python's `os.fsencode` makes them (surrogateescape).
fn fs_bytes(value: &PyValue) -> Result<Vec<u8>, String> {
    match value.peel() {
        PyValue::Str(text) => text.to_surrogateescape_bytes().map_err(|e| e.message()),
        _ => Err("text expected".into()),
    }
}

fn argv_bytes(value: &PyValue) -> Result<Vec<Vec<u8>>, String> {
    match value.peel() {
        PyValue::List(items) => items.iter().map(fs_bytes).collect(),
        _ => Err("argv must be a list of text".into()),
    }
}

fn answer_main(args: &[PyValue]) -> PyValue {
    let argv = match args.first().map(argv_bytes) {
        Some(Ok(argv)) => argv,
        Some(Err(why)) => return unsupported("main_argv", &why),
        None => return unsupported("main_argv", "argv is required"),
    };
    let Some(request) = parse_exact(&argv) else {
        return unsupported("main_legacy_shape", "the adapter classifies this argv as a legacy shape before any business; it must not be sent to the native main");
    };
    match execute(
        &request,
        b"manifest_contract.sh",
        &mut GitBranch::from_process(),
    ) {
        Err(error) => unsupported(error.boundary, &error.detail),
        Ok(answer) => {
            if answer.crashed {
                return match &answer.exception {
                    Some((class, message)) => object(vec![
                        ("status", PyValue::str("raised")),
                        ("cls", PyValue::str(class)),
                        ("kind", PyValue::str("plain")),
                        ("message", text_value(message)),
                        ("name", PyValue::None),
                        ("obj", PyValue::None),
                    ]),
                    None => unsupported(
                        "main_crash_class",
                        "the native answer crashed without a modelled exception class",
                    ),
                };
            }
            returned(vec![
                ("rc", PyValue::int(i64::from(answer.status))),
                (
                    "stdout",
                    opt(answer
                        .stdout
                        .as_ref()
                        .map(|printed| text_value(&printed.text))),
                ),
                ("stderr", opt(answer.stderr.as_ref().map(text_value))),
            ])
        }
    }
}

fn serve_request(request: &PyValue) -> Result<PyValue, String> {
    let op = text_of(field(request, "op")?)?;
    let wires = args_of(request)?;
    let documents: Vec<&PyValue> = wires.iter().collect();
    let mut decoder = Decoder::new(&documents);
    let mut decode_all = |wires: &[PyValue]| -> Result<Vec<PyValue>, String> {
        wires.iter().map(|wire| decoder.decode(wire)).collect()
    };
    let need = |args: &[PyValue], count: usize| -> Result<(), String> {
        if args.len() == count {
            Ok(())
        } else {
            Err(format!("{op} takes {count} argument(s)"))
        }
    };
    Ok(match op.as_str() {
        "evaluate_contract" => {
            need(&wires, 2)?;
            let values = decode_all(&wires)?;
            match evaluate_contract_plan(&values[0], &values[1]) {
                Ok(plan) => returned(vec![("plan", plan_value(&plan)?)]),
                Err(failure) => gate_failure(&failure),
            }
        }
        "manifest_tp" => {
            need(&wires, 2)?;
            let values = decode_all(&wires)?;
            match manifest_tp_answer(&values[0], &values[1]) {
                Ok(value) => returned(vec![("value", Encoder::new().encode(&value)?)]),
                Err(failure) => gate_failure(&failure),
            }
        }
        "effective_model_source" => {
            need(&wires, 2)?;
            let values = decode_all(&wires)?;
            let which = match effective_model_source_which(&values[0], &values[1]) {
                ValueSource::NodeModelSource => "node_model_source",
                ValueSource::TopModelSource => "top_model_source",
            };
            returned(vec![("which", PyValue::str(which))])
        }
        "resolve_topology" => {
            need(&wires, 2)?;
            let values = decode_all(&wires)?;
            let repo = fs_bytes(&values[0]).map_err(|why| format!("repo: {why}"))?;
            match resolve_topology_answer(&mut GitBranch::from_process(), &repo, &values[1]) {
                TopologyAnswer::Explicit => returned(vec![("which", PyValue::str("explicit"))]),
                TopologyAnswer::Branch(branch) => returned(vec![
                    ("which", PyValue::str("value")),
                    (
                        "value",
                        branch.map_or(object(vec![("t", PyValue::str("none"))]), |text| {
                            str_value(&text)
                        }),
                    ),
                ]),
            }
        }
        "load_manifest" => {
            need(&wires, 1)?;
            let values = decode_all(&wires)?;
            match load_manifest_answer(&values[0]) {
                Ok(value) => returned(vec![("value", Encoder::new().encode(&value)?)]),
                Err(failure) => load_failure(&failure),
            }
        }
        "classify_main" => {
            need(&wires, 1)?;
            let values = decode_all(&wires)?;
            match argv_bytes(&values[0]) {
                Ok(argv) => returned(vec![(
                    "which",
                    PyValue::str(if parse_exact(&argv).is_some() {
                        "native"
                    } else {
                        "legacy"
                    }),
                )]),
                Err(why) => unsupported("main_argv", &why),
            }
        }
        "main" => {
            need(&wires, 1)?;
            let values = decode_all(&wires)?;
            answer_main(&values)
        }
        other => unsupported("operation", &format!("{other} is not a bridge operation")),
    })
}

fn event(
    env: &Environment,
    kind: &str,
    shape: Option<&str>,
    outcome: Option<&str>,
) -> Result<(), String> {
    let Some(path) = &env.observer else {
        return Ok(());
    };
    let line = object(vec![
        ("event", PyValue::str(kind)),
        ("route", PyValue::str("NativeBridge")),
        ("shape", shape.map_or(PyValue::None, PyValue::str)),
        ("pid", PyValue::int(i64::from(std::process::id()))),
        (
            "ppid",
            PyValue::int(i64::from(std::os::unix::process::parent_id())),
        ),
        ("outcome", outcome.map_or(PyValue::None, PyValue::str)),
    ]);
    let text = line.dumps_ascii().map_err(|error| error.to_string())?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| writeln!(file, "{text}"))
        .map_err(|error| format!("the route observation cannot be written: {error}"))
}

fn outcome_of(answer: &PyValue) -> String {
    match answer.peel() {
        PyValue::Dict(map) => match map.get("status").map(PyValue::peel) {
            Some(PyValue::Str(status)) => {
                let status = status.to_utf8().unwrap_or_default();
                match (status.as_str(), map.get("cls")) {
                    ("raised", Some(cls)) => format!("raised:{}", text_of(cls).unwrap_or_default()),
                    _ => status,
                }
            }
            _ => "unknown".into(),
        },
        _ => "unknown".into(),
    }
}

/// Answers one request. `Err` is a TRANSPORT failure (the request is not a valid bridge request).
pub fn serve(input: &[u8], env: &Environment) -> Result<String, String> {
    let profile = env
        .text_profile()
        .map_err(|reason| format!("the text profile is not modelled: {reason}"))?;
    let text = PyStr::from_surrogateescape(input);
    let request = loads_text(&text).map_err(|error| format!("the request is not JSON: {error}"))?;
    let shape = field(&request, "op").ok().and_then(|op| text_of(op).ok());
    let version = field(&request, "v").ok().map(int_of);
    if !matches!(version, Some(Ok(1))) {
        return Err(format!(
            "the request must declare protocol version 1 ({PROTOCOL})"
        ));
    }
    event(env, "start", shape.as_deref(), None)?;
    let answer = pyprofile::with_profile(&profile, || match serve_request(&request) {
        Err(why) if why.starts_with(TIMESTAMP_UNSUPPORTED) => Ok(unsupported("typed_timestamp", &why)),
        other => other,
    })?;
    event(env, "end", shape.as_deref(), Some(&outcome_of(&answer)))?;
    let mut framed = tagged("answer");
    framed.set("protocol", PyValue::str(PROTOCOL));
    framed.set("answer", answer);
    PyValue::Dict(framed)
        .dumps_ascii()
        .map_err(|error| error.to_string())
}

pub fn tagged(tag: &str) -> PyDict {
    let mut dict = PyDict::new();
    dict.set("t", PyValue::str(tag));
    dict
}

pub fn field<'a>(value: &'a PyValue, name: &str) -> Result<&'a PyValue, String> {
    match value.peel() {
        PyValue::Dict(map) => map
            .get(name)
            .ok_or_else(|| format!("missing field {name:?}")),
        _ => Err(format!("an object with {name:?} was expected")),
    }
}

pub fn text_of(value: &PyValue) -> Result<String, String> {
    match value.peel() {
        PyValue::Str(text) => text
            .to_utf8()
            .ok_or_else(|| "text with a lone surrogate".to_string()),
        _ => Err("text expected".into()),
    }
}

pub fn int_of(value: &PyValue) -> Result<i64, String> {
    match value.peel() {
        PyValue::Int(number) => number
            .to_string()
            .parse()
            .map_err(|_| "integer out of range".to_string()),
        _ => Err("integer expected".into()),
    }
}

pub fn items_of(value: &PyValue) -> Result<&[PyValue], String> {
    match value.peel() {
        PyValue::List(items) => Ok(items),
        _ => Err("list expected".into()),
    }
}

/// Encoder state for ONE answer.
#[derive(Default)]
pub struct Encoder {
    next: i64,
    shared: HashMap<usize, i64>,
    nans: HashMap<usize, i64>,
    open: Vec<i64>,
}

fn str_wire(text: &PyStr) -> PyValue {
    let mut out = tagged("str");
    out.set(
        "utf8_surrogatepass_hex",
        PyValue::str(&hex_encode(&wtf8_encode(text.code_points()))),
    );
    out.set("codepoints", PyValue::int(text.len() as i64));
    PyValue::Dict(out)
}

pub fn str_value(text: &str) -> PyValue {
    str_wire(&PyStr::new(text))
}

impl Encoder {
    pub fn new() -> Self {
        Encoder::default()
    }

    fn fresh(&mut self) -> i64 {
        self.next += 1;
        self.next
    }

    fn nan_id(&mut self, key: usize) -> i64 {
        let next = self.nans.len() as i64 + 1;
        *self.nans.entry(key).or_insert(next)
    }

    pub fn encode(&mut self, value: &PyValue) -> Result<PyValue, String> {
        self.encode_with(value, None)
    }

    fn encode_with(&mut self, value: &PyValue, forced: Option<i64>) -> Result<PyValue, String> {
        if let PyValue::Shared(object) = value {
            let key = Arc::as_ptr(object) as *const () as usize;
            if let PyValue::Float(number) = object.as_ref() {
                if number.is_nan() {
                    let mut out = tagged("float");
                    out.set("repr", PyValue::str("nan"));
                    out.set("nan_id", PyValue::int(self.nan_id(key)));
                    return Ok(PyValue::Dict(out));
                }
            }
            if let Some(id) = self.shared.get(&key) {
                let mut out = tagged("ref");
                out.set("id", PyValue::int(*id));
                return Ok(PyValue::Dict(out));
            }
            let id = self.fresh();
            self.shared.insert(key, id);
            return self.encode_with(object.as_ref(), Some(id));
        }
        let mut out;
        match value {
            PyValue::None => out = tagged("none"),
            PyValue::Bool(flag) => {
                out = tagged("bool");
                out.set("v", PyValue::Bool(*flag));
            }
            PyValue::Int(number) => {
                out = tagged("int");
                out.set(
                    "sign",
                    PyValue::str(if number.sign() == Sign::Minus {
                        "-"
                    } else {
                        "+"
                    }),
                );
                out.set("hex", PyValue::str(&number.magnitude().to_str_radix(16)));
            }
            PyValue::Float(number) => {
                out = tagged("float");
                out.set("repr", PyValue::str(&value.repr()));
                if number.is_nan() {
                    // a bare NaN is an object nobody else refers to
                    out.set(
                        "nan_id",
                        PyValue::int(self.nan_id(value as *const PyValue as usize)),
                    );
                }
            }
            PyValue::Str(text) => return Ok(str_wire(text)),
            PyValue::Bytes(bytes) => {
                out = tagged("bytes");
                out.set("hex", PyValue::str(&hex_encode(bytes)));
            }
            PyValue::List(items) | PyValue::Tuple(items) => {
                let id = forced.unwrap_or_else(|| self.fresh());
                out = tagged(if matches!(value, PyValue::List(_)) {
                    "list"
                } else {
                    "tuple"
                });
                out.set("id", PyValue::int(id));
                self.open.push(id);
                let mut wire = Vec::new();
                for item in items {
                    wire.push(self.encode(item)?);
                }
                self.open.pop();
                out.set("v", PyValue::List(wire));
            }
            PyValue::Dict(map) => {
                let id = forced.unwrap_or_else(|| self.fresh());
                out = tagged("dict");
                out.set("id", PyValue::int(id));
                self.open.push(id);
                let mut pairs = Vec::new();
                for (other, key, item) in map.keyed_entries() {
                    let key_wire = match other {
                        None => str_wire(key),
                        Some(non_string) => match non_string.value.as_deref() {
                            Some(inner) => self.encode(inner)?,
                            None => {
                                return Err(
                                    "a dictionary key without its value cannot be carried".into()
                                )
                            }
                        },
                    };
                    pairs.push(PyValue::List(vec![key_wire, self.encode(item)?]));
                }
                self.open.pop();
                out.set("pairs", PyValue::List(pairs));
            }
            PyValue::Opaque(opaque) => match &opaque.typed {
                Typed::Cycle(up) => {
                    let target = self
                        .open
                        .len()
                        .checked_sub(*up)
                        .and_then(|at| self.open.get(at))
                        .ok_or("a cycle marker points above the document")?;
                    out = tagged("ref");
                    out.set("id", PyValue::int(*target));
                }
                Typed::Date(iso) => {
                    out = tagged("date");
                    out.set("iso", PyValue::str(iso));
                }
                Typed::DateTime(iso) => {
                    out = tagged("datetime");
                    out.set("iso", PyValue::str(iso));
                }
                Typed::Set(members) => {
                    let id = forced.unwrap_or_else(|| self.fresh());
                    out = tagged("set");
                    out.set("id", PyValue::int(id));
                    self.open.push(id);
                    let mut wire = Vec::new();
                    for member in members {
                        wire.push(self.encode(member)?);
                    }
                    self.open.pop();
                    out.set("members", PyValue::List(wire));
                }
                _ => {
                    return Err(format!(
                        "a value of type {} cannot be carried",
                        opaque.type_name
                    ))
                }
            },
            PyValue::Shared(_) => unreachable!("handled above"),
        }
        Ok(PyValue::Dict(out))
    }
}
