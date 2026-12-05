//! `main()` and `_self_test()` of `resolve_build_track.py`.

use recipe_runtime::operation_record::{render, Layout};
use crate::wire_text;

use crate::business::{
    map_torch_cuda_arch, native_manifest_arch, require, resolve, resolve_text, TrackProposal,
};
use crate::manifest::{is_file, load_manifest_value, World};
use crate::thrown::{Done, Thrown};
use crate::WireText;
use crate::tagged::Argument;
use agent_runtime_support::serde_json::json;
use agent_runtime_support::{json, json::wire::Record};
use recipe_runtime::cliparse::{format_usage, terminal_width, Kind, Opt, Outcome, Spec, Value};
use recipe_runtime::escalation::Raised;

/// The program name of `sys.argv[0]` in the command line (every usage and error text says `resolve_build_track.py`).
pub const PROGRAM: &str = "resolve_build_track.sh";

const TOPOLOGIES: &[&str] = &["single", "multi"];

fn option(
    flags: &'static [&'static str],
    dest: &'static str,
    kind: Kind,
    help: Option<&'static str>,
) -> Opt {
    Opt {
        flags,
        dest,
        kind,
        help,
        required: false,
        group: None,
    }
}

/// The parser of `main` for the program name `prog`.
pub fn spec(prog: &str) -> Spec {
    Spec {
        prog: intern(prog),
        description: "resolve_build_track.sh — build_track 제안 + torch_cuda_arch (proposer; 스모크가 최종 중재)",
        options: vec![
            option(&["-h", "--help"], "help", Kind::Help, None),
            option(
                &["--torch-pin"],
                "torch_pin",
                Kind::Text,
                Some("resolve_torch_pin.sh 의 torch_pin (예: 2.11.0)"),
            ),
            option(
                &["--sm-arch"],
                "sm_arch",
                Kind::Text,
                Some("GPU compute-capability (예: sm_121a | 121a | 12.1a). manifest 보다 우선"),
            ),
            option(
                &["--manifest"],
                "manifest",
                Kind::Text,
                Some("--sm-arch 미지정 시 여기서 compute-capability 읽음(기본: output/<--topology>/manifest.yaml)"),
            ),
            option(
                &["--topology"],
                "topology",
                Kind::Choice(TOPOLOGIES),
                Some("manifest 통로 파생(output/<t>/manifest.yaml) — 루트 manifest.yaml 은 없다(plan_26103120)"),
            ),
            option(
                &["--self-test"],
                "self_test",
                Kind::Flag,
                Some("내장 self-test"),
            ),
        ],
        group_required: false,
        positional: None,
    }
}

/// The program names the parsers were built for: `argparse` takes `os.path.basename(sys.argv[0])`, and a [`Spec`] holds a `'static` name,
/// so every distinct name is kept once (a process meets a handful).
pub(crate) fn intern(name: &str) -> &'static str {
    use std::sync::{Mutex, OnceLock};
    static NAMES: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();
    let mut names = NAMES
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(held) = names.iter().find(|held| **held == name) {
        return held;
    }
    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.push(leaked);
    leaked
}

/// `os.path.basename(path)`: what follows the last `/`.
pub(crate) fn basename(path: &WireText) -> String {
    let shown = path.as_str().map(str::to_owned).unwrap_or_else(|| {
        String::from_utf8_lossy(&path.to_os_bytes().unwrap_or_default()).into_owned()
    });
    shown.rsplit('/').next().unwrap_or("").to_string()
}

/// `print(text)`: the text and then its newline, two writes, each of which can fail before the next step.
fn print(world: &mut World<'_>, text: &WireText) -> Done<()> {
    world.host.out(text)?;
    world.host.out(&wire_text("\n"))
}

pub(crate) fn exit_with(code: i64) -> Box<Thrown> {
    Thrown::plain(crate::thrown::exit_with_code(code))
}

/// The `ArgumentError` behind a usage error whose message names an argument; the errors `parse_args` itself reports (`unrecognized arguments`)
/// are not raised from one.
pub(crate) fn argument_error(message: &WireText) -> Option<Raised> {
    let shown = message.as_str().map(str::to_owned)?;
    let detail = shown.trim_end_matches('\n').rsplit_once(": error: ")?.1;
    detail
        .starts_with("argument ")
        .then(|| Raised::new("ArgumentError", "argparse", wire_text(detail)))
}

fn text_value<'a>(
    values: &'a std::collections::BTreeMap<&'static str, Value>,
    key: &str,
) -> Option<WireText> {
    match values.get(key) {
        Some(Value::Text(text)) => Some(crate::gate_cli::option_text(text)),
        _ => None,
    }
}

/// `ap.parse_args()` over `sys.argv[1:]`: the values, or the `SystemExit` of help and of a usage error, with what argparse wrote.
fn parse_arguments(world: &mut World<'_>) -> Done<std::collections::BTreeMap<&'static str, Value>> {
    let program = world
        .argv
        .program_name()
        .ok_or_else(|| Thrown::builtin("IndexError", "list index out of range"))?;
    let spec = spec(&program);
    let outcome = world.argv.parse(&spec, world.columns);
    let (status, stdout, stderr) = match outcome {
        Outcome::Values(values) => return Ok(values),
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => (status, wire_text(&stdout), WireText::from(stderr)),
    };
    let mut message = None;
    if !stdout.is_empty() {
        world.host.parser_help(&stdout);
    }
    if !stderr.is_empty() {
        let usage = wire_text(&format_usage(&spec, terminal_width(world.columns)));
        let (head, rest) = split_usage(&usage, &stderr);
        world.host.parser_error(&head, &rest);
        message = Some(rest);
    }
    // A parser output write that failed with an exception argparse does not swallow stopped the parse there: that exception is the outcome,
    // in place of the `SystemExit`; raised inside the `except ArgumentError` handler it has that error as its implicit context.
    if let Some(mut failure) = world.host.take_parser_failure() {
        if failure.raised.cause.is_none() {
            if let Some(context) = message.as_ref().and_then(argument_error) {
                failure.raised.cause = Some(Box::new(context));
                failure.raised.via_context = true;
            }
        }
        return Err(failure);
    }
    let mut raised = crate::thrown::exit_with_code(i64::from(status));
    if let Some(context) = message.as_ref().and_then(argument_error) {
        raised.cause = Some(Box::new(context));
        raised.via_context = true;
    }
    Err(Thrown::plain(raised))
}

/// The usage the parser put first in `report`, and the rest; no usage at the start means no usage part.
pub(crate) fn split_usage(usage: &WireText, report: &WireText) -> (WireText, WireText) {
    if let (Some(usage), Some(report)) = (usage.as_str(), report.as_str()) {
        return match report.strip_prefix(usage) {
            Some(rest) => (wire_text(usage), wire_text(rest)),
            None => (WireText::default(), wire_text(report)),
        };
    }
    let mut report_points = report.code_points();
    for point in usage.code_points() {
        if report_points.next() != Some(point) {
            return (WireText::default(), report.clone());
        }
    }
    (
        usage.clone(),
        WireText::from_code_points(report_points.collect()),
    )
}

/// `_self_test()`: the same assertions through the same functions, then the one line it prints.
pub fn self_test(world: &mut World<'_>) -> Done<Argument> {
    let none = Argument::None;
    let decision = |pin: &str, arch: &Argument| -> Done<String> {
        let resolved = resolve(&Argument::str(pin), arch)?;
        let Argument::Dict(map) = resolved else {
            unreachable!("resolve returns a dict")
        };
        let Some(Argument::Dict(track)) = map.get("build_track") else {
            unreachable!("a build_track")
        };
        Ok(match track.get("decision") {
            Some(Argument::Str(text)) => text.as_str().map(str::to_owned).unwrap_or_default(),
            _ => String::new(),
        })
    };
    let check =
        |condition: bool, message: &str| require(&Argument::Bool(condition), &Argument::str(message));
    check(
        decision("2.11.0", &none)? == "source-build",
        "2.11 source build",
    )?;
    check(
        decision("2.11.0a0+a6c236b", &none)? == "source-build",
        "2.11 alpha source build",
    )?;
    check(
        decision("2.12.0", &none)? == "source-build",
        "2.12 source build",
    )?;
    check(decision("2.10.0", &none)? == "wheel", "2.10 wheel")?;
    check(decision("2.9.1", &none)? == "wheel", "2.9 wheel")?;
    let resolved = resolve(&Argument::str("2.11.0"), &none)?;
    let arbiter = match &resolved {
        Argument::Dict(map) => match map.get("build_track") {
            Some(Argument::Dict(track)) => track.get("arbiter").cloned(),
            _ => None,
        },
        _ => None,
    };
    check(
        matches!(arbiter, Some(Argument::Str(ref text)) if text.as_str() == Some("smoke")),
        "smoke arbiter",
    )?;
    let maps = |arg: Argument, want: Option<&str>, message: &str| -> Done<Argument> {
        let got = map_torch_cuda_arch(&arg)?;
        let same = match (&got, want) {
            (Argument::Str(text), Some(want)) => text.as_str() == Some(want),
            (Argument::None, None) => true,
            _ => false,
        };
        check(same, message)
    };
    maps(Argument::str("sm_121a"), Some("12.1a"), "sm_121a mapping")?;
    maps(Argument::str("121a"), Some("12.1a"), "121a mapping")?;
    maps(Argument::str("sm_90a"), Some("9.0a"), "sm_90a mapping")?;
    maps(Argument::str("89"), Some("8.9"), "89 mapping")?;
    maps(Argument::str("12.1a"), Some("12.1a"), "12.1a mapping")?;
    maps(
        Argument::str("12.0"),
        Some("12.0"),
        "12.0(RTX 5090 · nvidia-smi compute_cap) mapping",
    )?;
    maps(Argument::None, None, "None arch mapping")?;
    check(
        decision("garbage", &none)? == "source-build",
        "invalid version fail-closed",
    )?;
    print(
        world,
        &wire_text("[build_track] self-test OK — track 제안(wheel/source) + torch_cuda_arch 결정론 매핑 정상"),
    )?;
    Ok(Argument::None)
}

/// `main()`: reads `sys.argv[1:]`; the proposal is printed as JSON (`ensure_ascii=False`, indent 2).
pub fn main(world: &mut World<'_>) -> Done<Argument> {
    let values = parse_arguments(world)?;
    if values.contains_key("self_test") {
        self_test(world)?;
        return Ok(Argument::None);
    }
    let Some(torch_pin) = text_value(&values, "torch_pin").filter(|pin| !pin.is_empty()) else {
        let line =
            wire_text("{\"error\": \"--torch-pin 필요 (resolve_torch_pin.sh 의 torch_pin)\"}");
        world.host.err(&line)?;
        world.host.err(&wire_text("\n"))?;
        return Err(exit_with(2));
    };
    let (sm_arch, sm_source) =
        if let Some(arch) = text_value(&values, "sm_arch").filter(|arch| !arch.is_empty()) {
            (Some(arch.clone()), Some("--sm-arch".to_owned()))
        } else {
            let mpath = if let Some(manifest) =
                text_value(&values, "manifest").filter(|manifest| !manifest.is_empty())
            {
                manifest.clone()
            } else if let Some(Value::Text(topology)) = values.get("topology") {
                let mut path = wire_text("output/");
                path.push_text(&crate::gate_cli::option_text(topology));
                path.push_str("/manifest.yaml");
                path
            } else {
                wire_text("manifest.yaml")
            };
            let manifest = if is_file(world, &mpath) {
                load_manifest_value(world, &mpath)?
            } else {
                json!({})
            };
            match native_manifest_arch(&manifest)? {
                Some((arch, key)) => (Some(arch), Some(format!("manifest[{key}]"))),
                None => (None, None),
            }
        };
    let (track, arch) = resolve_text(&torch_pin, sm_arch.as_ref())?;
    let shown = format_proposal(track, arch, sm_arch, sm_source)?;
    print(world, &shown)?;
    Ok(Argument::None)
}

fn format_proposal(
    track: TrackProposal,
    arch: Option<WireText>,
    input: Option<WireText>,
    source: Option<String>,
) -> Done<WireText> {
    let mut report = json!({
        "build_track": {"decision": track.decision, "rationale": null, "arbiter": "smoke"},
        "source_build": {"torch_cuda_arch": null, "sm_arch_input": null, "sm_arch_source": source},
    });
    if arch.is_none() {
        report["source_build"]["note"] = json!("torch_cuda_arch 미해소 — --sm-arch 또는 manifest compute_capability 필요 (source-build 트랙이면 TORCH_CUDA_ARCH_LIST 빈값 → 렌더 fail-loud)");
    }
    fn utf8(value: &Option<WireText>) -> Option<Option<String>> {
        match value {
            Some(text) => text.as_str().map(str::to_owned).map(Some),
            None => Some(None),
        }
    }
    if let (Some(rationale), Some(arch), Some(input)) = (
        track.rationale.as_str().map(str::to_owned),
        utf8(&arch),
        utf8(&input),
    ) {
        report["build_track"]["rationale"] = json!(rationale);
        report["source_build"]["torch_cuda_arch"] = json!(arch);
        report["source_build"]["sm_arch_input"] = json!(input);
        return Ok(wire_text(&json::pretty(&report)));
    }
    // Unix arguments can carry lone surrogates. Preserve them through to the
    // existing stdout encoder, which decides their byte and error behavior.
    let mut report = Record::from(report);
    let mut fill = |section: &str, fields: Vec<(&str, Record)>| {
        let Some(mut object @ Record::Object(_)) = report.get(section).cloned() else {
            unreachable!("build-track report section")
        };
        for (key, value) in fields {
            object.set(key, value);
        }
        report.set(section, object);
    };
    fill(
        "build_track",
        vec![("rationale", Record::String(track.rationale.clone()))],
    );
    fill(
        "source_build",
        vec![
            (
                "torch_cuda_arch",
                arch.as_ref()
                    .map_or(Record::Null, |value| Record::String(value.clone())),
            ),
            (
                "sm_arch_input",
                input
                    .as_ref()
                    .map_or(Record::Null, |value| Record::String(value.clone())),
            ),
        ],
    );
    render(&report, false, Layout::Pretty(2))
        .map_err(crate::thrown::from_failure)
}
