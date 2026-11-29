//! The native P1 self-check replays the 107 embedded saved rows against the role-contract functions.
//! File and clock inputs come from the frozen fixtures, including the recorded hour for clock rows.
//! The fixture format also records return identity and exception constructors.

use crate::scan_node_boundary::{FixedClock, StdFiles};
use agent_runtime_support::pyjson::loads_text;
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use num_bigint::{BigInt, Sign};
use role_contract::scan_node::{self as scan, Failure, GateArgs, Raised, Res};
use role_contract::scan_node_files as files;
use role_contract::scan_node_manifest::{self as manifest, Clock};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const GOLDEN: &str = include_str!("../checks/data/scan_node/p1_golden.json");
pub const TOKEN: &str = "$R50_FIXTURES";

pub fn parse(text: &str) -> PyValue {
    loads_text(&PyStr::new(text)).expect("JSON")
}

pub fn get<'a>(value: &'a PyValue, key: &str) -> &'a PyValue {
    match value.peel() {
        PyValue::Dict(map) => map.get(key).unwrap_or_else(|| panic!("no member {key}")),
        _ => panic!("not an object while reading {key}"),
    }
}

pub fn text_of(value: &PyValue) -> String {
    match value.peel() {
        PyValue::Str(own) => own.to_utf8().expect("utf-8"),
        other => panic!("not a string: {}", other.type_name()),
    }
}

pub fn items(value: &PyValue) -> &Vec<PyValue> {
    match value.peel() {
        PyValue::List(items) => items,
        _ => panic!("not a list"),
    }
}

pub fn canon(value: &PyValue) -> String {
    value.dumps_ascii().expect("dump")
}

fn fixtures_root() -> PathBuf {
    // one root per run: the checks of this file run in parallel threads
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let root = std::env::temp_dir().join(format!("scan-node-p1-{}-{run}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("fixtures root");
    root
}

fn lay_out(root: &Path, row: &PyValue) {
    let fixture = get(row, "fixture");
    let case_dir = root.join(text_of(get(fixture, "case_dir")));
    std::fs::create_dir_all(&case_dir).expect("case dir");
    for entry in items(get(fixture, "files")) {
        let path = case_dir.join(text_of(get(entry, "path")));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        let mode = u32::from_str_radix(&text_of(get(entry, "mode")), 8).expect("mode");
        if text_of(get(entry, "kind")) == "dir" {
            std::fs::create_dir_all(&path).expect("dir");
        } else {
            let hex = text_of(get(entry, "content_hex"));
            let bytes: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hex"))
                .collect();
            std::fs::write(&path, bytes).expect("write");
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("mode");
        if let PyValue::Str(after) = get(entry, "opaque_mode_after_receipt").peel() {
            let opaque = u32::from_str_radix(&after.to_utf8().expect("mode"), 8).expect("mode");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(opaque)).expect("mode");
        }
    }
}

fn errno_class(errno: &str) -> String {
    match errno {
        "+d" => "PermissionError".to_string(),
        "+15" => "IsADirectoryError".to_string(),
        "+2" => "FileNotFoundError".to_string(),
        "+14" => "NotADirectoryError".to_string(),
        other => format!("unmapped errno {other}"),
    }
}

/// The frozen fixture path of each input container and NaN whose identity may be returned.
type FixtureObjects = Vec<(Arc<PyValue>, Vec<PyValue>)>;

fn fixture_input(
    value: &PyValue,
    path: &mut Vec<PyValue>,
    objects: &mut FixtureObjects,
) -> PyValue {
    let tag = text_of(get(value, "t"));
    let parsed = match tag.as_str() {
        "none" => PyValue::None,
        "bool" | "str" => get(value, "v").clone(),
        "int" => {
            let word = text_of(get(value, "hex"));
            let digits = &word[1..];
            let number = BigInt::parse_bytes(digits.as_bytes(), 16).expect("fixture int");
            PyValue::Int(if word.starts_with('-') {
                -number
            } else {
                number
            })
        }
        "float" => PyValue::Float(text_of(get(value, "repr")).parse().expect("fixture float")),
        "list" | "tuple" => {
            let entries = items(get(value, "v"))
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    path.push(PyValue::int(index));
                    let entry = fixture_input(entry, path, objects);
                    path.pop();
                    entry
                })
                .collect();
            if tag == "list" {
                PyValue::List(entries)
            } else {
                PyValue::Tuple(entries)
            }
        }
        "dict" => {
            let mut map = PyDict::new();
            for pair in items(get(value, "v")) {
                let pair = items(pair);
                let key = get(&pair[0], "v").clone();
                path.push(key.clone());
                let entry = fixture_input(&pair[1], path, objects);
                path.pop();
                map.set(&text_of(&key), entry);
            }
            PyValue::Dict(map)
        }
        _ => panic!("unknown P1 fixture value {tag:?}"),
    };
    if matches!(
        &parsed,
        PyValue::List(_) | PyValue::Tuple(_) | PyValue::Dict(_)
    ) || matches!(&parsed, PyValue::Float(n) if n.is_nan())
    {
        let shared = Arc::new(parsed);
        objects.push((Arc::clone(&shared), path.clone()));
        PyValue::Shared(shared)
    } else {
        parsed
    }
}

fn tagged(tag: &str) -> PyDict {
    let mut dict = PyDict::new();
    dict.set("t", PyValue::str(tag));
    dict
}

fn fixture_result(value: &PyValue, objects: &FixtureObjects) -> PyValue {
    if let PyValue::Shared(value) = value {
        if let Some((_, path)) = objects.iter().find(|(input, _)| Arc::ptr_eq(input, value)) {
            let mut out = tagged("argref");
            out.set("path", PyValue::List(path.clone()));
            return PyValue::Dict(out);
        }
    }
    let tag = if matches!(value.peel(), PyValue::None) {
        "none"
    } else {
        value.type_name()
    };
    let mut out = tagged(tag);
    match value.peel() {
        PyValue::None => {}
        PyValue::Bool(_) | PyValue::Str(_) => out.set("v", value.peel().clone()),
        PyValue::Int(number) => {
            let sign = if number.sign() == Sign::Minus {
                "-"
            } else {
                "+"
            };
            out.set(
                "hex",
                PyValue::str(&format!("{sign}{:x}", number.magnitude())),
            );
        }
        PyValue::Float(_) => out.set("repr", PyValue::str(&value.repr())),
        PyValue::List(entries) | PyValue::Tuple(entries) => {
            out.set(
                "v",
                PyValue::List(
                    entries
                        .iter()
                        .map(|entry| fixture_result(entry, objects))
                        .collect(),
                ),
            );
        }
        PyValue::Dict(map) => {
            let pairs = map.iter().map(|(key, entry)| {
                PyValue::List(vec![
                    fixture_result(&PyValue::Str(key.clone()), objects),
                    fixture_result(entry, objects),
                ])
            });
            out.set("v", PyValue::List(pairs.collect()));
        }
        other => panic!("unknown P1 result type {}", other.type_name()),
    }
    PyValue::Dict(out)
}

fn replay(operation: &str, args: &PyDict, clock: &dyn Clock) -> Res<PyValue> {
    let arg = |name| {
        args.get(name)
            .unwrap_or_else(|| panic!("missing fixture argument {name}"))
    };
    match operation {
        "valid_host" => Ok(PyValue::Bool(scan::valid_host(arg("value")))),
        "_ver_tuple" => scan::ver_tuple(arg("s")),
        "_yaml_str" => Ok(PyValue::Str(scan::yaml_str(arg("value")))),
        "parse_gpu_memory_line" => scan::parse_gpu_memory_line(arg("line")),
        "check_model_env" => {
            let word = |name| match arg(name).peel() {
                PyValue::Str(value) => value.to_utf8().unwrap_or_default(),
                _ => String::new(),
            };
            let measured = |name| match arg(name).peel() {
                PyValue::Bool(flag) => Some(*flag),
                _ => None,
            };
            let reason = scan::model_env_blocker(
                &word("model_source"),
                &word("egress"),
                measured("nas_reachable"),
                measured("hf_token_present"),
            );
            let mut answer = PyDict::new();
            answer.set("ok", PyValue::Bool(reason.is_none()));
            answer.set("reason", reason.as_deref().map_or(PyValue::None, PyValue::str));
            Ok(PyValue::Dict(answer))
        }
        "derive_platform_preset" => scan::derive_platform_preset(arg("gpu_model")),
        "assert_homogeneity" => scan::assert_homogeneity(arg("local"), arg("peer")),
        "default_env_interconnect_path" => match arg("compose_path").peel() {
            PyValue::Str(path) => Ok(PyValue::Str(scan::default_env_interconnect_path(path))),
            other => Err(scan::raise(
                "TypeError",
                &format!(
                    "expected str, bytes or os.PathLike object, not {}",
                    other.type_name()
                ),
            )),
        },
        "emit_gate" => Ok(PyValue::int(scan::emit_gate(
            arg("emit_manifest").is_truthy(),
            match arg("topology").peel() {
                PyValue::Str(text) => text.to_utf8(),
                _ => None,
            }.as_deref(),
        ))),
        "evaluate_gate" => scan::evaluate_gate(&GateArgs {
            declared: arg("declared").clone(),
            ic_present: arg("ic_present").clone(),
            peer_given: arg("peer_given").clone(),
            peer_reachable: arg("peer_reachable").clone(),
            bandwidth: arg("bandwidth").clone(),
            bw_floor: arg("bw_floor").clone(),
            per_port_gbps: arg("per_port_gbps").clone(),
            per_port_floor: arg("per_port_floor").clone(),
            branch: arg("branch").clone(),
            branch_topo: arg("branch_topo").clone(),
            mani_topo: arg("mani_topo").clone(),
            mani_path: arg("mani_path").clone(),
            peer_ip: arg("peer_ip").clone(),
            egress_self: arg("egress_self").clone(),
            egress_peer: arg("egress_peer").clone(),
            model_env_ok: arg("model_env_ok").clone(),
            model_env_reason: arg("model_env_reason").clone(),
            manifest_read_error: arg("manifest_read_error").clone(),
        })
        .map(|out| {
            PyValue::Tuple(vec![
                PyValue::Dict(out.assertion),
                PyValue::Dict(out.gate),
                PyValue::int(out.exit_code),
            ])
        }),
        "emission_blockers" => scan::emission_blockers(arg("result")),
        "build_sub_manifest" => manifest::build_sub_manifest(
            arg("result"),
            arg("peer_hw"),
            arg("main_manifest"),
            arg("scanned_at"),
            arg("egress_peer"),
            clock,
        ),
        "emit_manifest_block" => {
            manifest::emit_manifest_block(arg("result"), clock).map(PyValue::Str)
        }
        "cross_validate" => files::cross_validate(
            arg("ic"),
            arg("compose_path"),
            arg("env_interconnect_path"),
            &StdFiles,
        ),
        "read_manifest_field" => {
            files::read_manifest_field_value(&StdFiles, arg("path"), arg("key"))
        }
        "read_manifest_topology" => files::read_manifest_topology_value(&StdFiles, arg("path")),
        other => panic!("unknown P1 fixture operation {other:?}"),
    }
}

fn compare_raised(
    expected: &PyValue,
    actual: &Raised,
    objects: &FixtureObjects,
    problems: &mut Vec<String>,
    id: &str,
) {
    let expected_cls = text_of(get(expected, "cls"));
    if actual.class != expected_cls {
        problems.push(format!("{id}: class {} != {expected_cls}", actual.class));
    }
    let ctor: Vec<_> = actual
        .ctor
        .iter()
        .map(|item| fixture_result(item, objects))
        .collect();
    if canon(&PyValue::List(ctor)) != canon(get(expected, "ctor")) {
        problems.push(format!("{id}: constructor arguments differ"));
    }
    match (get(expected, "cause").peel(), &actual.cause) {
        (PyValue::None, None) => {}
        (want @ PyValue::Dict(_), Some(have)) => {
            // The saved OSError gives its filename separately, but native construction takes it as the third argument.
            let want_ctor = items(get(want, "ctor"));
            let filename = get(get(want, "attrs"), "filename");
            let rebuilt = [&want_ctor[0], &want_ctor[1], filename];
            if rebuilt.len() != have.ctor.len()
                || rebuilt
                    .iter()
                    .zip(&have.ctor)
                    .any(|(a, b)| canon(a) != canon(&fixture_result(b, objects)))
            {
                problems.push(format!("{id}: cause constructor differs"));
            }
            let errno = text_of(get(&want_ctor[0], "hex"));
            if errno_class(&errno) != text_of(get(want, "cls")) {
                problems.push(format!(
                    "{id}: errno {errno} does not map to the original cause class"
                ));
            }
            if have.class != "OSError" {
                problems.push(format!("{id}: the cause is not carried as OSError"));
            }
        }
        _ => problems.push(format!("{id}: cause presence differs")),
    }
}

fn contains_argref(value: &PyValue) -> bool {
    match value.peel() {
        PyValue::Dict(map) => {
            map.get("t").is_some_and(|t| text_of(t) == "argref")
                || map.iter().any(|(_, m)| contains_argref(m))
        }
        PyValue::List(entries) => entries.iter().any(contains_argref),
        _ => false,
    }
}

pub struct Outcome {
    pub argref_rows: usize,
    pub executed: usize,
    pub returned: usize,
    pub raised: usize,
    pub by_plane: std::collections::BTreeMap<String, usize>,
    pub problems: Vec<String>,
}

pub fn run_all() -> Outcome {
    run_golden(GOLDEN)
}

pub fn run_golden(source: &str) -> Outcome {
    let root = fixtures_root();
    let golden_text = source.replace(TOKEN, root.to_str().expect("utf-8 root"));
    let golden = parse(&golden_text);
    let mut outcome = Outcome {
        argref_rows: 0,
        executed: 0,
        returned: 0,
        raised: 0,
        by_plane: Default::default(),
        problems: Vec::new(),
    };
    for row in items(get(&golden, "rows")) {
        let id = text_of(get(row, "id"));
        lay_out(&root, row);
        let PyValue::Dict(params) = get(row, "params").peel() else {
            panic!("fixture params must be a mapping");
        };
        let mut objects = FixtureObjects::new();
        let mut args = PyDict::new();
        for (name, value) in params.iter() {
            let mut path = vec![PyValue::Str(name.clone())];
            args.insert(name.clone(), fixture_input(value, &mut path, &mut objects));
        }
        // only the clock rows carry a bracket; for every other row the hour is never read (and would fail loudly if it were)
        let hour = match row.peel() {
            PyValue::Dict(map) => map.get("clock").map_or_else(
                || String::from("not-a-clock-row"),
                |clock| text_of(get(clock, "hour")),
            ),
            _ => unreachable!("a row is an object"),
        };
        let clock = FixedClock {
            hour,
            provenance: "the local hour of the row's own recorded before/after bracket",
        };
        let operation = text_of(get(row, "operation"));
        let result = replay(&operation, &args, &clock);
        let status = match &result {
            Ok(_) => "returned",
            Err(Failure::Raised(_)) => "raised",
            Err(Failure::Unsupported(_)) => "unsupported",
        };
        outcome.executed += 1;
        *outcome
            .by_plane
            .entry(text_of(get(row, "plane")))
            .or_default() += 1;
        match text_of(get(row, "status")).as_str() {
            "RETURNED" => {
                outcome.returned += 1;
                if let Ok(value) = result {
                    let planned = fixture_result(&value, &objects);
                    if contains_argref(&planned) {
                        outcome.argref_rows += 1;
                    }
                    if canon(&planned) != canon(get(row, "returned")) {
                        outcome.problems.push(format!(
                            "{id}: value or identity plan differs\n  have {}\n  want {}",
                            canon(&planned),
                            canon(get(row, "returned"))
                        ));
                    }
                } else {
                    outcome
                        .problems
                        .push(format!("{id}: answered {status}, the original returned"));
                }
            }
            "RAISED" => {
                outcome.raised += 1;
                if let Err(Failure::Raised(raised)) = result {
                    compare_raised(
                        get(row, "raised"),
                        &raised,
                        &objects,
                        &mut outcome.problems,
                        &id,
                    );
                } else {
                    outcome
                        .problems
                        .push(format!("{id}: answered {status}, the original raised"));
                }
            }
            other => outcome
                .problems
                .push(format!("{id}: golden status {other}")),
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    outcome
}

pub trait OwnerUid {
    fn uid_of_owner(&self) -> u32;
}

impl OwnerUid for std::fs::Metadata {
    fn uid_of_owner(&self) -> u32 {
        std::os::unix::fs::MetadataExt::uid(self)
    }
}

/// The self-check as the program runs it: the report lines and whether the native P1 passed.
pub fn report() -> (Vec<String>, bool) {
    let mut lines = vec![
        "scan_node P1 native self-check (embedded saved-raw rows; native P1 only - not the legacy scan_node.sh --self-test, no P2/P3/CLI)".to_string(),
    ];
    let uid = OwnerUid::uid_of_owner(&std::fs::metadata("/proc/self").expect("proc"));
    if uid == 0 {
        lines.push("FAIL: run as an ordinary user (a mode-000 fixture is readable by root)".into());
        return (lines, false);
    }
    let outcome = run_all();
    let expected = (107, 105, 2, 6);
    let shape = (
        outcome.executed,
        outcome.returned,
        outcome.raised,
        outcome.argref_rows,
    );
    lines.push(format!(
        "rows executed={} returned={} raised={} argref-plans={} planes={:?}",
        outcome.executed, outcome.returned, outcome.raised, outcome.argref_rows, outcome.by_plane
    ));
    for problem in &outcome.problems {
        lines.push(format!("FAIL {problem}"));
    }
    let ok = outcome.problems.is_empty() && shape == expected;
    if !ok && outcome.problems.is_empty() {
        lines.push(format!(
            "FAIL the row counts {shape:?} are not the golden's {expected:?}"
        ));
    }
    lines.push(if ok {
        "OK native P1 rows match the saved raw".into()
    } else {
        "FAILED".into()
    });
    (lines, ok)
}
