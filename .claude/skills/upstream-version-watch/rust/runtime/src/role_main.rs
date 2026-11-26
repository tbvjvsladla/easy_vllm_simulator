//! `main()` of `node_role_contract.py`: the argument parser (`--self-test`, `evaluate ...`), `cmd_evaluate` with its `[node-role]` lines and exit codes
//! (0 consistent, 2 usage or parse failure, 5 contract violation), the JSON/value output and the translated `--self-test`.
//!
//! The policy lives in [`role_contract`]; this module is the shell only. The manifest file is read with `isfile` before the read, parsed by the library's
//! loader and handed to `evaluate_manifest` as the loaded structure (never serialised first).
//!
//! Top-level command lines decided here: no arguments (help, status 2), `-h`/`--help`, `--self-test` alone, and `evaluate ...` (parsed with the common
//! argument parser). Any other top-level form is a named refusal (status 70), not a guess at argparse's text for it.
//!
//! `evaluate --field sub_workspace_shared` (plan_26112012 #2b, not in the source) reads the manifest pair of `--repo`
//! (`output/{single,multi}/manifest.yaml`) instead of one manifest: status 0 with `shared`, `distinct` or `unknown` (an absent or unreadable
//! manifest is `unknown`), never a path or a manifest value in the output; with `--manifest` or `--topology` it is a usage error (status 2).

use crate::host::Sink;
use crate::main_cmd::{argument_error, split_usage};
use crate::torch_main::Refusal;
use agent_runtime_support::json;
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use agent_runtime_support::serde_json::{json, Value as JsonValue};
use recipe_runtime::cliparse::{
    format_usage, parse, terminal_width, Kind, Opt, Outcome, Spec, Value,
};
use role_contract::load::{load_yaml_path, LoadFailure};
use role_contract::{evaluate_manifest, manifest_path_for, EVALUATE_FIELDS, SUB_WORKSPACE_SHARED, TOPOLOGIES};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub const PROGRAM: &str = "node_role_contract.sh";

const HELP: &str = "usage: node_role_contract.sh [-h] [--self-test] {evaluate} ...\n\n토폴로지 축 노드 계약(불변식 A)의 결정론 판정기\n\npositional arguments:\n  {evaluate}\n    evaluate   manifest 의 노드 계약을 평가\n\noptions:\n  -h, --help   show this help message and exit\n  --self-test\n";

/// What a run is on.
pub struct RoleWorld<'a> {
    pub host: &'a mut dyn Sink,
    pub argv: &'a [PyStr],
    pub columns: Option<&'a str>,
}

fn refusal(boundary: &'static str, detail: impl Into<String>) -> Refusal {
    Refusal {
        boundary,
        detail: detail.into(),
    }
}

fn spec() -> Spec {
    let option = |flags: &'static [&'static str], dest, kind, help| Opt {
        flags,
        dest,
        kind,
        help,
        required: false,
        group: None,
    };
    Spec {
        prog: "node_role_contract.sh evaluate",
        description: "",
        options: vec![
            option(&["-h", "--help"], "help", Kind::Help, None),
            option(&["--manifest"], "manifest", Kind::Text, None),
            option(&["--repo"], "repo", Kind::Text, None),
            option(
                &["--topology"],
                "topology",
                Kind::Choice(&["single", "multi"]),
                Some("manifest 의 topology 를 덮어쓴다(통로 선택 겸용)."),
            ),
            option(
                &["--role"],
                "role",
                Kind::Text,
                Some("rank 를 물어볼 role 슬러그(기본 sub)"),
            ),
            option(&["--field"], "field", Kind::Choice(&EVALUATE_FIELDS), None),
            option(
                &["--format"],
                "format",
                Kind::Choice(&["json", "value"]),
                None,
            ),
        ],
        group_required: false,
        positional: None,
    }
}

fn say(host: &mut dyn Sink, text: &str) {
    let _ = host.out(&PyStr::new(text));
}

fn print_to(host: &mut dyn Sink, text: &PyStr) {
    let _ = host.out(text);
    let _ = host.out(&PyStr::new("\n"));
}

fn eprint(host: &mut dyn Sink, text: &PyStr) {
    let _ = host.err(text);
    let _ = host.err(&PyStr::new("\n"));
}

fn print_json(host: &mut dyn Sink, mut value: JsonValue) {
    value.sort_all_objects();
    print_to(host, &PyStr::new(&json::python_default(&value)));
}

fn path_bytes(path: &PyStr) -> Result<Vec<u8>, Refusal> {
    path.to_surrogateescape_bytes()
        .map_err(|_| refusal("path_encoding", "the path cannot be encoded for the file system"))
}

fn load_doc(bytes: &[u8]) -> Result<Option<JsonValue>, LoadFailure> {
    let path = OsStr::from_bytes(bytes);
    if !Path::new(path).is_file() {
        return Ok(None);
    }
    load_yaml_path(path).map(Some)
}

fn manifest_path(repo: &PyStr, topology: &OsStr) -> Result<PyStr, Refusal> {
    let bytes = path_bytes(repo)?;
    let path = manifest_path_for(Path::new(OsStr::from_bytes(&bytes)), topology);
    Ok(PyStr::from_surrogateescape(path.as_os_str().as_bytes()))
}

/// `str(exc)` of a failure of `load_yaml`.
fn failure_text(failure: LoadFailure) -> Result<PyStr, Refusal> {
    match crate::role_errors::load_failure(failure) {
        crate::role_errors::Raised::Exception { error, .. } => Ok(error.message.clone()),
        crate::role_errors::Raised::OutOfScope { boundary, detail } => {
            Err(refusal(boundary, detail))
        }
    }
}

fn parse_evaluate(world: &mut RoleWorld<'_>) -> Result<Result<Evaluate, i32>, Refusal> {
    let spec = spec();
    let usage = PyStr::new(&format_usage(&spec, terminal_width(world.columns)));
    let (status, stdout, stderr, head, rest) = match parse(&spec, &world.argv[2..], world.columns) {
        Outcome::Values(values) => {
            let text = |dest: &str| match values.get(dest) {
                Some(Value::Text(text)) => Some(text.clone()),
                _ => None,
            };
            return Ok(Ok(Evaluate {
                manifest: text("manifest"),
                repo: text("repo").unwrap_or_else(|| PyStr::new(".")),
                topology: text("topology"),
                role: text("role").unwrap_or_else(|| PyStr::new("sub")),
                field: text("field"),
                format: text("format").unwrap_or_else(|| PyStr::new("json")),
            }));
        }
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            let (head, rest) = split_usage(&usage, &stderr);
            (status, stdout, stderr, head, rest)
        }
    };
    if !stdout.is_empty() {
        world.host.parser_help(&stdout);
    }
    let mut message = None;
    if !stderr.is_empty() || !rest.is_empty() {
        world.host.parser_error(&head, &rest);
        message = Some(rest);
    }
    if world.host.take_parser_failure().is_some() {
        let _ = message.as_ref().and_then(argument_error);
        return Err(refusal(
            "argparse_output_failure",
            "an argument-parser output write failed; its traceback was not captured",
        ));
    }
    Ok(Err(status))
}

struct Evaluate {
    manifest: Option<PyStr>,
    repo: PyStr,
    topology: Option<PyStr>,
    role: PyStr,
    field: Option<PyStr>,
    format: PyStr,
}

fn violation_line(host: &mut dyn Sink, violation: &role_contract::ContractViolation) {
    let mut text = PyStr::new(&format!("[node-role] VIOLATION {}: ", violation.code));
    text.push_str(&violation.message);
    eprint(host, &text);
}

fn field_value<'a>(result: &'a role_contract::Evaluation, field: &str) -> &'a JsonValue {
    if field == "topology" {
        return result.topology();
    }
    let verdict = match field {
        "sub_mode" => result.sub_mode(),
        "rank" => result.rank(),
        "identity_authority" => result.identity_authority(),
        "delivery_plane" => Some(result.delivery_plane()),
        _ => Some(result.tool_plane()),
    };
    verdict.map(|v| &v.value).unwrap_or(&JsonValue::Null)
}

/// `evaluate --field sub_workspace_shared`: the manifest pair of the repo, value or `{"sub_workspace_shared": {"source", "value"}}`.
fn cmd_sub_workspace_shared(world: &mut RoleWorld<'_>, args: &Evaluate) -> Result<i32, Refusal> {
    if args.manifest.is_some() || args.topology.is_some() {
        eprint(
            world.host,
            &PyStr::new("[node-role] FAIL: --field sub_workspace_shared 는 --repo 의 두 토폴로지 manifest 쌍을 읽는다 — --manifest·--topology 와 함께 쓰지 않는다."),
        );
        return Ok(2);
    }
    let docs = TOPOLOGIES.map(|topology| manifest_path(&args.repo, OsStr::new(topology))
        .and_then(|path| path_bytes(&path))
        .ok().and_then(|bytes| load_doc(&bytes).ok().flatten()));
    let verdict = role_contract::sub_workspace_shared(docs[0].as_ref(), docs[1].as_ref());
    if args.format.equals("value") {
        print_to(world.host, &PyStr::new(verdict.value_text().unwrap_or_default()));
        return Ok(0);
    }
    print_json(
        world.host,
        json!({(SUB_WORKSPACE_SHARED): verdict.to_value()}),
    );
    Ok(0)
}

fn print_evaluation(
    host: &mut dyn Sink,
    mut value: JsonValue,
    path: &PyStr,
) -> Result<(), Refusal> {
    // An invalid topology can be arbitrary YAML, including nested floats whose
    // historical formatting differs from serde_json. A path may hold raw Unix bytes.
    if let Some(path) = path
        .to_utf8()
        .filter(|_| value["topology"].is_string() || value["topology"].is_null())
    {
        value["manifest_path"] = JsonValue::String(path);
        value.sort_all_objects();
        print_to(host, &PyStr::new(&json::pretty(&value)));
        return Ok(());
    }
    value["manifest_path"] = JsonValue::Null;
    value.sort_all_objects();
    let mut fields: PyDict = match PyValue::from(value) {
        PyValue::Dict(fields) => fields,
        _ => unreachable!("evaluation is an object"),
    };
    fields.set("manifest_path", PyValue::Str(path.clone()));
    let text = PyValue::Dict(fields).dumps_indented(2).map_err(|error| {
        refusal(
            "json_dump",
            format!("json.dumps would raise ({error:?}); its traceback was not captured"),
        )
    })?;
    print_to(host, &text);
    Ok(())
}

fn cmd_evaluate(world: &mut RoleWorld<'_>, args: Evaluate) -> Result<i32, Refusal> {
    if args.field.as_ref().is_some_and(|field| field.equals(SUB_WORKSPACE_SHARED)) {
        return cmd_sub_workspace_shared(world, &args);
    }
    let path = match args.manifest.clone().filter(|m| !m.is_empty()) {
        Some(path) => path,
        None => {
            let Some(topology) = args.topology.clone().filter(|t| !t.is_empty()) else {
                eprint(
                    world.host,
                    &PyStr::new(
                        "[node-role] FAIL: --manifest 또는 --topology 중 하나는 있어야 한다.",
                    ),
                );
                return Ok(2);
            };
            let topology = path_bytes(&topology)?;
            manifest_path(&args.repo, OsStr::from_bytes(&topology))?
        }
    };
    let doc = match load_doc(&path_bytes(&path)?) {
        Ok(Some(doc)) => doc,
        Ok(None) => {
            let mut text = PyStr::new("[node-role] FAIL: manifest 부재: ");
            text.push_py(&path);
            eprint(world.host, &text);
            return Ok(2);
        }
        Err(failure) => {
            let message = failure_text(failure)?;
            let mut text = PyStr::new("[node-role] FAIL: manifest 파싱 실패(");
            text.push_py(&path);
            text.push_str("): ");
            text.push_py(&message);
            eprint(world.host, &text);
            return Ok(2);
        }
    };
    let topology = JsonValue::from(args.topology.as_ref().and_then(PyStr::to_utf8));
    let Some(role) = args.role.to_utf8() else {
        eprint(world.host, &PyStr::new("[node-role] FAIL: --role 인자가 UTF-8 이 아니다."));
        return Ok(2);
    };
    let result = evaluate_manifest(&doc, &topology, &JsonValue::from(role));
    let json_whole = args.format.equals("json") && args.field.is_none();
    if json_whole {
        print_evaluation(world.host, result.to_value(), &path)?;
    } else if let Some(field) = &args.field {
        let name = field.to_utf8().unwrap_or_default();
        if !result.violations().is_empty() {
            for violation in result.violations() {
                violation_line(world.host, violation);
            }
        } else if args.format.equals("value") {
            let value = field_value(&result, &name);
            let text = match value {
                JsonValue::Null if name != "topology" => PyStr::default(),
                JsonValue::String(text) => PyStr::new(text),
                JsonValue::Number(number) if !number.is_f64() => PyStr::new(&number.to_string()),
                other => PyValue::from(other).display_text(),
            };
            print_to(world.host, &text);
        } else {
            print_json(world.host, json!({(&name): result.to_value()[&name]}));
        }
    }
    for note in result.notes() {
        let mut text = PyStr::new("[node-role] note: ");
        text.push_str(note);
        eprint(world.host, &text);
    }
    if !result.violations().is_empty() {
        if !json_whole && args.field.is_none() {
            for violation in result.violations() {
                violation_line(world.host, violation);
            }
        }
        return Ok(5);
    }
    Ok(0)
}

/// The program over `argv`: the status it ends with.
pub fn main(world: &mut RoleWorld<'_>) -> Result<i32, Refusal> {
    let args: Vec<String> = world.argv[1..]
        .iter()
        .map(|a| a.to_utf8().unwrap_or_default())
        .collect();
    match args.as_slice() {
        [] => {
            say(world.host, HELP);
            Ok(2)
        }
        [one] if one == "-h" || one == "--help" => {
            say(world.host, HELP);
            Ok(0)
        }
        [one] if one == "--self-test" => {
            let run = role_contract::self_test::run();
            for line in &run.lines {
                print_to(world.host, &PyStr::new(line));
            }
            Ok(if run.failures == 0 { 0 } else { 1 })
        }
        [first, ..] if first == "evaluate" => match parse_evaluate(world)? {
            Ok(evaluate) => cmd_evaluate(world, evaluate),
            Err(status) => Ok(status),
        },
        _ => Err(refusal(
            "argparse_top_level_form",
            "only no arguments, -h/--help, --self-test and `evaluate ...` are decided by this port; the argparse text for other top-level forms was not captured",
        )),
    }
}
