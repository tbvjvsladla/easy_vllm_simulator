//! The native P1 self-check replays the 107 embedded saved rows against the role-contract functions.
//! File and clock inputs come from the frozen fixtures, including the recorded hour for clock rows.
//! The fixture format also records return identity and exception constructors.

use crate::scan_node_boundary::{FixedClock, StdFiles};
use agent_runtime_support::json::wire::{self, Format, Record, Text};
use num_bigint::{BigInt, Sign};
use role_contract::scan_node::{self as scan, Failure, GateArgs, GateReportValue, Raised, Res};
use role_contract::scan_node_files as files;
use role_contract::scan_node_fixture::{FixtureFields, FixtureValue};
use role_contract::scan_node_manifest::{self as manifest, Clock};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const GOLDEN: &str = include_str!("../checks/data/scan_node/p1_golden.json");
pub const TOKEN: &str = "$R50_FIXTURES";

fn parse(text: &str) -> Record {
    let document = wire::from_stdin(text.as_bytes()).expect("saved JSON");
    Record::decode(document.root())
}

fn get<'a>(value: &'a Record, key: &str) -> &'a Record {
    value.get(key).unwrap_or_else(|| panic!("no member {key}"))
}

fn text_of(value: &Record) -> String {
    let text = value.text().expect("string");
    text.as_str().expect("UTF-8").to_owned()
}

fn items(value: &Record) -> &[Record] {
    value.items().expect("list")
}

fn canon(value: &Record) -> String {
    value
        .encode_text(Format::Ascii)
        .expect("fixture record")
        .into_utf8()
        .expect("ASCII")
}

fn record_open_text(text: &Text<'_>) -> Record {
    Record::String(text.clone().into_owned())
}

fn unhex(value: &str) -> Vec<u8> {
    assert_eq!(value.len() % 2, 0, "hex byte pairs");
    (0..value.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&value[at..at + 2], 16).expect("hex"))
        .collect()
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

fn lay_out(root: &Path, row: &Record) {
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
            let bytes = unhex(&text_of(get(entry, "content_hex")));
            std::fs::write(&path, bytes).expect("write");
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("mode");
        if let Record::String(after) = get(entry, "opaque_mode_after_receipt") {
            let opaque = u32::from_str_radix(after.as_str().expect("mode"), 8).expect("mode");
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
type FixtureObjects = Vec<(Arc<FixtureValue>, Vec<Record>)>;

fn fixture_input(
    value: &Record,
    path: &mut Vec<Record>,
    objects: &mut FixtureObjects,
) -> FixtureValue {
    let tag = text_of(get(value, "t"));
    let parsed = match tag.as_str() {
        "none" => FixtureValue::Null,
        "bool" => match get(value, "v") {
            Record::Bool(flag) => FixtureValue::Bool(*flag),
            _ => panic!("fixture bool"),
        },
        "str" => FixtureValue::Text(get(value, "v").text().expect("fixture text").clone()),
        "bytes" => FixtureValue::Bytes(unhex(&text_of(get(value, "hex")))),
        "int" => {
            let word = text_of(get(value, "hex"));
            let digits = &word[1..];
            let number = BigInt::parse_bytes(digits.as_bytes(), 16).expect("fixture int");
            FixtureValue::Integer(if word.starts_with('-') {
                -number
            } else {
                number
            })
        }
        "float" => FixtureValue::Float(text_of(get(value, "repr")).parse().expect("fixture float")),
        "list" | "tuple" => {
            let entries = items(get(value, "v"))
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    path.push(Record::Integer(index.to_string()));
                    let entry = fixture_input(entry, path, objects);
                    path.pop();
                    entry
                })
                .collect();
            if tag == "list" {
                FixtureValue::List(entries)
            } else {
                FixtureValue::Tuple(entries)
            }
        }
        "dict" => {
            let mut map = FixtureFields::default();
            for pair in items(get(value, "v")) {
                let pair = items(pair);
                let key = get(&pair[0], "v").clone();
                path.push(key.clone());
                let entry = fixture_input(&pair[1], path, objects);
                path.pop();
                map.insert(key.text().expect("dictionary key").clone(), entry);
            }
            FixtureValue::Object(map)
        }
        _ => panic!("unknown P1 fixture value {tag:?}"),
    };
    if matches!(
        &parsed,
        FixtureValue::List(_) | FixtureValue::Tuple(_) | FixtureValue::Object(_)
    ) || matches!(&parsed, FixtureValue::Float(n) if n.is_nan())
    {
        let shared = Arc::new(parsed);
        objects.push((Arc::clone(&shared), path.clone()));
        FixtureValue::Shared(shared)
    } else {
        parsed
    }
}

fn tagged(tag: &str) -> Record {
    let mut record = Record::Object(Vec::new());
    record.set("t", Record::literal(tag));
    record
}

fn fixture_result(value: &FixtureValue, objects: &FixtureObjects) -> Record {
    if let FixtureValue::Shared(value) = value {
        if let Some((_, path)) = objects.iter().find(|(input, _)| Arc::ptr_eq(input, value)) {
            let mut out = tagged("argref");
            out.set("path", Record::Array(path.clone()));
            return out;
        }
    }
    let tag = if matches!(value.resolved(), FixtureValue::Null) {
        "none"
    } else {
        value.type_name()
    };
    let mut out = tagged(tag);
    match value.resolved() {
        FixtureValue::Null => {}
        FixtureValue::Bool(flag) => out.set("v", Record::Bool(*flag)),
        FixtureValue::Text(text) => out.set("v", record_open_text(text)),
        FixtureValue::Integer(number) => {
            let sign = if number.sign() == Sign::Minus {
                "-"
            } else {
                "+"
            };
            out.set(
                "hex",
                Record::literal(&format!("{sign}{:x}", number.magnitude())),
            );
        }
        FixtureValue::Float(_) => out.set("repr", Record::literal(&value.repr())),
        FixtureValue::Bytes(bytes) => {
            use std::fmt::Write as _;
            let mut hex = String::new();
            for byte in bytes {
                write!(hex, "{byte:02x}").expect("write to String");
            }
            out.set("hex", Record::literal(&hex));
        }
        FixtureValue::List(entries) | FixtureValue::Tuple(entries) => {
            out.set(
                "v",
                Record::Array(
                    entries
                        .iter()
                        .map(|entry| fixture_result(entry, objects))
                        .collect(),
                ),
            );
        }
        FixtureValue::Object(fields) => {
            let pairs = fields.iter().map(|(key, entry)| {
                let mut encoded_key = tagged("str");
                encoded_key.set("v", record_open_text(key));
                Record::Array(vec![encoded_key, fixture_result(entry, objects)])
            });
            out.set("v", Record::Array(pairs.collect()));
        }
        FixtureValue::Shared(_) => unreachable!("resolved value"),
    }
    out
}

fn replay(operation: &str, args: &FixtureFields, clock: &dyn Clock) -> Res<FixtureValue> {
    let arg = |name| {
        args.get(name)
            .unwrap_or_else(|| panic!("missing fixture argument {name}"))
    };
    match operation {
        "valid_host" => Ok(FixtureValue::Bool(scan::valid_host(arg("value")))),
        "_ver_tuple" => scan::ver_tuple(arg("s")),
        "_yaml_str" => Ok(FixtureValue::Text(scan::yaml_str(arg("value")))),
        "parse_gpu_memory_line" => scan::parse_gpu_memory_line(arg("line")),
        "check_model_env" => {
            let word = |name| match arg(name).resolved() {
                FixtureValue::Text(value) => value.as_str().unwrap_or_default().to_owned(),
                _ => String::new(),
            };
            let measured = |name| match arg(name).resolved() {
                FixtureValue::Bool(flag) => Some(*flag),
                _ => None,
            };
            let reason = scan::model_env_blocker(
                &word("model_source"),
                &word("egress"),
                measured("nas_reachable"),
                measured("hf_token_present"),
            );
            let mut answer = FixtureFields::default();
            answer.set("ok", FixtureValue::Bool(reason.is_none()));
            answer.set(
                "reason",
                reason
                    .as_deref()
                    .map_or(FixtureValue::Null, FixtureValue::text),
            );
            Ok(FixtureValue::Object(answer))
        }
        "derive_platform_preset" => scan::derive_platform_preset(arg("gpu_model")),
        "assert_homogeneity" => scan::assert_homogeneity(arg("local"), arg("peer")),
        "default_env_interconnect_path" => match arg("compose_path").resolved() {
            FixtureValue::Text(path) => Ok(FixtureValue::Text(
                scan::default_env_interconnect_path(path),
            )),
            other => Err(scan::raise(
                "TypeError",
                &format!(
                    "expected str, bytes or os.PathLike object, not {}",
                    other.type_name()
                ),
            )),
        },
        "emit_gate" => Ok(FixtureValue::integer(scan::emit_gate(
            arg("emit_manifest").is_truthy(),
            match arg("topology").resolved() {
                FixtureValue::Text(text) => text.as_str(),
                _ => None,
            },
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
            FixtureValue::Tuple(vec![
                FixtureValue::Object(out.assertion),
                FixtureValue::Object(out.gate),
                FixtureValue::integer(out.exit_code),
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
            manifest::emit_manifest_block(arg("result"), clock).map(FixtureValue::Text)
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
    expected: &Record,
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
    if canon(&Record::Array(ctor)) != canon(get(expected, "ctor")) {
        problems.push(format!("{id}: constructor arguments differ"));
    }
    match (get(expected, "cause"), &actual.cause) {
        (Record::Null, None) => {}
        (want @ Record::Object(_), Some(have)) => {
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

fn contains_argref(value: &Record) -> bool {
    match value {
        Record::Object(fields) => {
            value.get("t").is_some_and(|tag| text_of(tag) == "argref")
                || fields.iter().any(|(_, field)| contains_argref(field))
        }
        Record::Array(entries) => entries.iter().any(contains_argref),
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
        let Record::Object(params) = get(row, "params") else {
            panic!("fixture params must be a mapping");
        };
        let mut objects = FixtureObjects::new();
        let mut args = FixtureFields::default();
        for (name, value) in params.iter() {
            let mut path = vec![Record::String(name.clone())];
            args.insert(name.clone(), fixture_input(value, &mut path, &mut objects));
        }
        let nan_count = objects.iter().filter(|(value, _)| {
            matches!(value.resolved(), FixtureValue::Float(number) if number.is_nan())
        }).count();
        let expected_nan_count = items(get(get(row, "identity"), "arg_nan_identity")).len();
        if nan_count != expected_nan_count {
            outcome
                .problems
                .push(format!("{id}: NaN argument identities differ"));
        }
        // only the clock rows carry a bracket; for every other row the hour is never read (and would fail loudly if it were)
        let hour = row.get("clock").map_or_else(
            || String::from("not-a-clock-row"),
            |clock| text_of(get(clock, "hour")),
        );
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
