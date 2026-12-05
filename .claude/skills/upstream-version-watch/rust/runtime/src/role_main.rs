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

use crate::os_text;
use crate::wire_text;

use crate::host::Sink;
use crate::main_cmd::{argument_error, split_usage};
use crate::shell_json::{Field, ShellJson};
use crate::torch_main::Refusal;
use crate::WireText;
use agent_runtime_support::json::{self, wire::Record};
use agent_runtime_support::serde_json::{json, Value as JsonValue};
use recipe_runtime::cliparse::parse;
use recipe_runtime::cliparse::{format_usage, terminal_width, Kind, Opt, Outcome, Spec, Value};
use role_contract::load::{load_yaml_at, LoadFailure};
use role_contract::{evaluate_manifest, manifest_path_for, EVALUATE_FIELDS, SUB_WORKSPACE_SHARED, TOPOLOGIES};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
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
    let _ = host.out(&wire_text(text));
}

fn print_to(host: &mut dyn Sink, text: &WireText) {
    let _ = host.out(text);
    let _ = host.out(&wire_text("\n"));
}

fn eprint(host: &mut dyn Sink, text: &WireText) {
    let _ = host.err(text);
    let _ = host.err(&wire_text("\n"));
}

fn print_json(host: &mut dyn Sink, mut value: JsonValue) {
    value.sort_all_objects();
    print_to(host, &wire_text(&json::python_default(&value)));
}

fn load_doc(path: &Path) -> Result<Option<JsonValue>, LoadFailure<PathBuf>> {
    if !path.is_file() {
        return Ok(None);
    }
    load_yaml_at(path).map(Some)
}

fn failure_text(failure: LoadFailure<PathBuf>) -> Result<WireText, Refusal> {
    crate::role_errors::load_message(failure)
        .map(WireText::from)
        .map_err(|(boundary, detail)| refusal(boundary, detail))
}

fn parse_evaluate(world: &mut RoleWorld<'_>) -> Result<Result<Evaluate, i32>, Refusal> {
    let spec = spec();
    let usage = wire_text(&format_usage(&spec, terminal_width(world.columns)));
    let (status, stdout, stderr, head, rest) = match parse(&spec, &world.argv[2..], world.columns) {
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
                role: text("role").unwrap_or_else(|| "sub".into()),
                field: choice("field"),
                format: choice("format").unwrap_or_else(|| "json".into()),
            }));
        }
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            let stdout = wire_text(&stdout);
            let stderr = WireText::from(stderr);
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
    manifest: Option<PathBuf>,
    repo: PathBuf,
    topology: Option<String>,
    role: OsString,
    field: Option<String>,
    format: String,
}

fn violation_line(host: &mut dyn Sink, violation: &role_contract::ContractViolation) {
    let mut text = wire_text(&format!("[node-role] VIOLATION {}: ", violation.code));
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
            &wire_text("[node-role] FAIL: --field sub_workspace_shared 는 --repo 의 두 토폴로지 manifest 쌍을 읽는다 — --manifest·--topology 와 함께 쓰지 않는다."),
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
            &wire_text(verdict.value_text().unwrap_or_default()),
        );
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
    path: &WireText,
) -> Result<(), Refusal> {
    // An invalid topology can be arbitrary YAML, including nested floats whose
    // historical formatting differs from serde_json. A path may hold raw Unix bytes.
    if let Some(path) = path
        .as_str()
        .map(str::to_owned)
        .filter(|_| value["topology"].is_string() || value["topology"].is_null())
    {
        value["manifest_path"] = JsonValue::String(path);
        value.sort_all_objects();
        print_to(host, &wire_text(&json::pretty(&value)));
        return Ok(());
    }
    value["manifest_path"] = JsonValue::Null;
    let mut report = ShellJson::Native(value);
    report.insert(
        "manifest_path",
        ShellJson::Wire(Record::String(path.clone())),
    );
    let text = report.sorted_text(recipe_runtime::operation_record::Layout::Pretty(2)).map_err(|error| {
        refusal("json_dump", format!("json.dumps would raise ({error}); its traceback was not captured"))
    })?;
    print_to(host, &text);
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
                    &wire_text(
                        "[node-role] FAIL: --manifest 또는 --topology 중 하나는 있어야 한다.",
                    ),
                );
                return Ok(2);
            };
            manifest_path_for(&args.repo, OsStr::new(topology))
        }
    };
    let path_text = os_text(path.as_os_str().as_bytes());
    let doc = match load_doc(&path) {
        Ok(Some(doc)) => doc,
        Ok(None) => {
            let mut text = wire_text("[node-role] FAIL: manifest 부재: ");
            text.push_text(&path_text);
            eprint(world.host, &text);
            return Ok(2);
        }
        Err(failure) => {
            let message = failure_text(failure)?;
            let mut text = wire_text("[node-role] FAIL: manifest 파싱 실패(");
            text.push_text(&path_text);
            text.push_str("): ");
            text.push_text(&message);
            eprint(world.host, &text);
            return Ok(2);
        }
    };
    let topology = JsonValue::from(args.topology);
    let Some(role) = args.role.to_str() else {
        eprint(
            world.host,
            &wire_text("[node-role] FAIL: --role 인자가 UTF-8 이 아니다."),
        );
        return Ok(2);
    };
    let result = evaluate_manifest(&doc, &topology, &JsonValue::from(role));
    let json_whole = args.format == "json" && args.field.is_none();
    if json_whole {
        print_evaluation(world.host, result.to_value(), &path_text)?;
    } else if let Some(name) = args.field.as_deref() {
        if !result.violations().is_empty() {
            for violation in result.violations() {
                violation_line(world.host, violation);
            }
        } else if args.format == "value" {
            let value = field_value(&result, name);
            let text = match value {
                JsonValue::Null if name != "topology" => WireText::default(),
                JsonValue::String(text) => wire_text(text),
                JsonValue::Number(number) if !number.is_f64() => wire_text(&number.to_string()),
                other => wire_text(&Field::Native(other).display()),
            };
            print_to(world.host, &text);
        } else {
            print_json(world.host, json!({(name): result.to_value()[name]}));
        }
    }
    for note in result.notes() {
        let mut text = wire_text("[node-role] note: ");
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
                print_to(world.host, &wire_text(line));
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
