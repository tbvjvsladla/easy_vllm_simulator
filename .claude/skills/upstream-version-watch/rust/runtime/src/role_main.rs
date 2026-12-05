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

use crate::gate_cli::{display_path, path_record};
use crate::host::Sink;
use crate::main_cmd::split_usage;
use crate::shell_json::{Field, ShellJson};
use crate::torch_main::Refusal;
use agent_runtime_support::json;
use agent_runtime_support::serde_json::{json, Value as JsonValue};
use recipe_runtime::cliparse::parse;
use recipe_runtime::cliparse::{format_usage, terminal_width, Kind, Opt, Outcome, Spec, Value};
use role_contract::load::{load_yaml_at, LoadFailure};
use role_contract::{
    evaluate_manifest, manifest_path_for, EVALUATE_FIELDS, SUB_WORKSPACE_SHARED, TOPOLOGIES,
};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub const PROGRAM: &str = "node_role_contract.sh";

const HELP: &str = "usage: node_role_contract.sh [-h] [--self-test] {evaluate} ...\n\n토폴로지 축 노드 계약(불변식 A)의 결정론 판정기\n\npositional arguments:\n  {evaluate}\n    evaluate   manifest 의 노드 계약을 평가\n\noptions:\n  -h, --help   show this help message and exit\n  --self-test\n";

/// What a run is on.
pub struct RoleWorld<'a> {
    pub host: &'a mut dyn Sink,
    pub argv: &'a [std::ffi::OsString],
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
                Kind::Utf8,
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
    let _ = host.out(&(text).to_owned());
}

fn print_to(host: &mut dyn Sink, text: &str) {
    let _ = host.out(text);
    let _ = host.out(&("\n").to_owned());
}

fn eprint(host: &mut dyn Sink, text: &str) {
    let _ = host.err(text);
    let _ = host.err(&("\n").to_owned());
}

fn print_json(host: &mut dyn Sink, mut value: JsonValue) {
    value.sort_all_objects();
    print_to(host, &(&json::python_default(&value)).to_owned());
}

fn load_doc(path: &Path) -> Result<Option<JsonValue>, LoadFailure> {
    if !path.is_file() {
        return Ok(None);
    }
    load_yaml_at(path).map(Some)
}

fn failure_text(failure: LoadFailure) -> Result<String, Refusal> {
    crate::role_errors::load_message(failure)
        .map_err(|(boundary, detail)| refusal(boundary, detail))
}

fn parse_evaluate(world: &mut RoleWorld<'_>) -> Result<Result<Evaluate, i32>, Refusal> {
    let spec = spec();
    let usage = (&format_usage(&spec, terminal_width(world.columns))).to_owned();
    let (status, stdout, stderr) = match parse(&spec, &world.argv[2..], world.columns) {
        Outcome::Values(values) => {
            let text = |dest: &str| match values.get(dest) {
                Some(Value::Text(text)) => Some(text.clone()),
                _ => None,
            };
            let choice =
                |dest: &str| text(dest).map(|value| value.into_string().expect("validated choice"));
            return Ok(Ok(Evaluate {
                manifest: text("manifest").map(PathBuf::from),
                repo: text("repo").map_or_else(|| PathBuf::from("."), PathBuf::from),
                topology: choice("topology"),
                role: choice("role").unwrap_or_else(|| "sub".into()),
                field: choice("field"),
                format: choice("format").unwrap_or_else(|| "json".into()),
            }));
        }
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => (status, stdout, stderr.to_string()),
    };
    let (head, rest) = split_usage(&usage, &stderr);
    if !stdout.is_empty() {
        world.host.parser_help(&stdout);
    }
    if !stderr.is_empty() {
        world.host.parser_error(&head, &rest);
    }
    if world.host.take_parser_failure().is_some() {
        return Err(refusal(
            "argparse_output_failure",
            "an argument-parser output write failed; its traceback was not captured",
        ));
    }
    Ok(Err(status))
}

struct Evaluate {
    manifest: Option<PathBuf>,
    repo: PathBuf,
    topology: Option<String>,
    role: String,
    field: Option<String>,
    format: String,
}

fn violation_line(host: &mut dyn Sink, violation: &role_contract::ContractViolation) {
    let mut text = format!("[node-role] VIOLATION {}: ", violation.code);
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
            &("[node-role] FAIL: --field sub_workspace_shared 는 --repo 의 두 토폴로지 manifest 쌍을 읽는다 — --manifest·--topology 와 함께 쓰지 않는다.").to_owned(),
        );
        return Ok(2);
    }
    let docs = TOPOLOGIES.map(|topology| {
        load_doc(&manifest_path_for(&args.repo, OsStr::new(topology)))
            .ok()
            .flatten()
    });
    let verdict = role_contract::sub_workspace_shared(docs[0].as_ref(), docs[1].as_ref());
    if args.format == "value" {
        print_to(
            world.host,
            &(verdict.value_text().unwrap_or_default()).to_owned(),
        );
        return Ok(0);
    }
    print_json(
        world.host,
        json!({(SUB_WORKSPACE_SHARED): verdict.to_value()}),
    );
    Ok(0)
}

fn print_evaluation(host: &mut dyn Sink, mut value: JsonValue, path: &Path) -> Result<(), Refusal> {
    // An invalid topology can be arbitrary YAML, including nested floats whose
    // historical formatting differs from serde_json. A path may hold raw Unix bytes.
    if let Some(path) = path
        .to_str()
        .map(str::to_owned)
        .filter(|_| value["topology"].is_string() || value["topology"].is_null())
    {
        value["manifest_path"] = JsonValue::String(path);
        value.sort_all_objects();
        print_to(host, &(&json::pretty(&value)).to_owned());
        return Ok(());
    }
    value["manifest_path"] = JsonValue::Null;
    let mut report = ShellJson::Native(value);
    report.insert("manifest_path", ShellJson::Wire(path_record(path)));
    let text = report
        .sorted_text(recipe_runtime::operation_record::Layout::Pretty(2))
        .map_err(|error| {
            refusal(
                "json_dump",
                format!("json.dumps would raise ({error}); its traceback was not captured"),
            )
        })?;
    let bytes = text
        .to_os_bytes()
        .map_err(|error| refusal("json_dump", error.to_string()))?;
    let _ = host.out_bytes(&bytes);
    let _ = host.out("\n");
    Ok(())
}

fn cmd_evaluate(world: &mut RoleWorld<'_>, args: Evaluate) -> Result<i32, Refusal> {
    if args.field.as_deref() == Some(SUB_WORKSPACE_SHARED) {
        return cmd_sub_workspace_shared(world, &args);
    }
    let path = match args.manifest.filter(|path| !path.as_os_str().is_empty()) {
        Some(path) => path,
        None => {
            let Some(topology) = args.topology.as_deref() else {
                eprint(
                    world.host,
                    &("[node-role] FAIL: --manifest 또는 --topology 중 하나는 있어야 한다.")
                        .to_owned(),
                );
                return Ok(2);
            };
            manifest_path_for(&args.repo, OsStr::new(topology))
        }
    };
    let path_text = display_path(&path);
    let doc = match load_doc(&path) {
        Ok(Some(doc)) => doc,
        Ok(None) => {
            let mut text = ("[node-role] FAIL: manifest 부재: ").to_owned();
            text.push_str(&path_text);
            eprint(world.host, &text);
            return Ok(2);
        }
        Err(failure) => {
            let message = failure_text(failure)?;
            let mut text = ("[node-role] FAIL: manifest 파싱 실패(").to_owned();
            text.push_str(&path_text);
            text.push_str("): ");
            text.push_str(&message);
            eprint(world.host, &text);
            return Ok(2);
        }
    };
    let topology = JsonValue::from(args.topology);
    let result = evaluate_manifest(&doc, &topology, &JsonValue::from(args.role));
    let json_whole = args.format == "json" && args.field.is_none();
    if json_whole {
        print_evaluation(world.host, result.to_value(), &path)?;
    } else if let Some(name) = args.field.as_deref() {
        if !result.violations().is_empty() {
            for violation in result.violations() {
                violation_line(world.host, violation);
            }
        } else if args.format == "value" {
            let value = field_value(&result, name);
            let text = match value {
                JsonValue::Null if name != "topology" => String::default(),
                JsonValue::String(text) => (text).to_owned(),
                JsonValue::Number(number) if !number.is_f64() => number.to_string(),
                other => (&Field::Native(other).display()).to_owned(),
            };
            print_to(world.host, &text);
        } else {
            print_json(world.host, json!({(name): result.to_value()[name]}));
        }
    }
    for note in result.notes() {
        let mut text = ("[node-role] note: ").to_owned();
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
    match &world.argv[1..] {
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
                print_to(world.host, &(line).to_owned());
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
