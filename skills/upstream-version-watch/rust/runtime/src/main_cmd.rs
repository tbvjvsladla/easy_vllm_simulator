//! `main()` and `_self_test()` of `resolve_build_track.py`.

use crate::business::{
    map_torch_cuda_arch, native_manifest_arch, require, resolve, resolve_text, Facts, TrackProposal,
};
use crate::manifest::{is_file, load_manifest_value, World};
use crate::tagged::Argument;
use crate::thrown::{Done, Thrown};
use agent_runtime_support::json;
use agent_runtime_support::serde_json::json;
use recipe_runtime::cliparse::{format_usage, terminal_width, Kind, Opt, Outcome, Spec, Value};
use recipe_runtime::escalation::Raised;
use std::path::PathBuf;

/// The program name of `sys.argv[0]` in the command line (every usage and error text says `resolve_build_track.py`).
pub const PROGRAM: &str = "resolve_build_track.sh";

const TOPOLOGIES: &[&str] = &["single", "multi"];
const TRACKS: &[&str] = &["wheel", "source-build"];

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
                Kind::Utf8,
                Some("resolve_torch_pin.sh 의 torch_pin (예: 2.11.0)"),
            ),
            option(
                &["--sm-arch"],
                "sm_arch",
                Kind::Utf8,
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
                &["--ngc-torch"],
                "ngc_torch",
                Kind::Utf8,
                Some("선택한 NGC 이미지의 PYTORCH_BUILD_VERSION (resolve_ngc_tag.sh)"),
            ),
            option(
                &["--wheel-asset"],
                "wheel_asset",
                Kind::Utf8,
                Some("arch wheel 자산 이름(resolve_wheel.sh) 또는 none"),
            ),
            option(
                &["--track"],
                "track",
                Kind::Choice(TRACKS),
                Some("사람이 명시한 트랙(있으면 우선)"),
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

/// `print(text)`: the text and then its newline, two writes, each of which can fail before the next step.
fn print(world: &mut World<'_>, text: &str) -> Done<()> {
    world.host.out(text)?;
    world.host.out("\n")
}

pub(crate) fn exit_with(code: i32) -> Box<Thrown> {
    Thrown::plain(Raised::exit(code))
}

/// The `ArgumentError` behind a usage error whose message names an argument; the errors `parse_args` itself reports (`unrecognized arguments`)
/// are not raised from one.
pub(crate) fn argument_error(message: &str) -> Option<Raised> {
    let detail = message.trim_end_matches('\n').rsplit_once(": error: ")?.1;
    detail.starts_with("argument ").then(|| {
        Raised::plain_kind(
            recipe_runtime::error::ErrorKind::Argument,
            "argparse",
            detail.to_owned(),
        )
    })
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
        } => (status, stdout, stderr.to_string()),
    };
    let mut message = None;
    if !stdout.is_empty() {
        world.host.parser_help(&stdout);
    }
    if !stderr.is_empty() {
        let usage = format_usage(&spec, terminal_width(world.columns));
        let (head, rest) = split_usage(&usage, &stderr);
        world.host.parser_error(&head, &rest);
        message = Some(rest);
    }
    // A parser output write that failed with an exception argparse does not swallow stopped the parse there: that exception is the outcome,
    // in place of the `SystemExit`; raised inside the `except ArgumentError` handler it has that error as its implicit context.
    if let Some(mut failure) = world.host.take_parser_failure() {
        if failure.raised.cause.is_none() {
            if let Some(context) = message.as_deref().and_then(argument_error) {
                failure.raised.cause = Some(Box::new(context));
                failure.raised.via_context = true;
            }
        }
        return Err(failure);
    }
    let mut raised = Raised::exit(status);
    if let Some(context) = message.as_deref().and_then(argument_error) {
        raised.cause = Some(Box::new(context));
        raised.via_context = true;
    }
    Err(Thrown::plain(raised))
}

/// The usage the parser put first in `report`, and the rest; no usage at the start means no usage part.
pub(crate) fn split_usage(usage: &str, report: &str) -> (String, String) {
    match report.strip_prefix(usage) {
        Some(rest) => (usage.to_owned(), rest.to_owned()),
        None => (String::new(), report.to_owned()),
    }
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
    let check = |condition: bool, message: &str| {
        require(&Argument::Bool(condition), &Argument::str(message))
    };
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
    check(
        decision("2.10.0", &none)? == "source-build",
        "no wheel facts: no wheel proposal",
    )?;
    let with_facts = |pin: &str, ngc: &str, asset: &str| -> Done<&'static str> {
        let facts = Facts {
            ngc_torch: Some(ngc.to_owned()),
            wheel_asset: Some(asset.to_owned()),
            requested: None,
        };
        Ok(resolve_text(pin, None, &facts)?.0.decision)
    };
    check(
        with_facts("2.10.0", "2.10.0a0+a36e1d3", "vllm-0.18.0+cu130-cp38-abi3-manylinux_2_35_aarch64.whl")? == "wheel",
        "prefix match + asset: wheel",
    )?;
    check(
        with_facts("2.14.0", "2.12.0a0+5aff392", "vllm-0.34.0+cu130-x.whl")? == "source-build",
        "prefix mismatch: source-build",
    )?;
    check(
        with_facts("2.14.0", "2.14.0a0+x", "none")? == "source-build",
        "no arch asset: source-build",
    )?;
    let requested = Facts {
        requested: Some("wheel".to_owned()),
        ..Facts::default()
    };
    check(
        resolve_text("2.14.0", None, &requested)?.0.decision == "wheel",
        "a named track wins",
    )?;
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
        "[build_track] self-test OK — track 제안(wheel/source) + torch_cuda_arch 결정론 매핑 정상",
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
    let Some(torch_pin) = crate::gate_cli::text(&values, "torch_pin").filter(|pin| !pin.is_empty())
    else {
        let line = "{\"error\": \"--torch-pin 필요 (resolve_torch_pin.sh 의 torch_pin)\"}";
        world.host.err(line)?;
        world.host.err("\n")?;
        return Err(exit_with(2));
    };
    let (sm_arch, sm_source) = if let Some(arch) =
        crate::gate_cli::text(&values, "sm_arch").filter(|arch| !arch.is_empty())
    {
        (Some(arch), Some("--sm-arch".to_owned()))
    } else {
        let mpath = if let Some(manifest) =
            crate::gate_cli::path(&values, "manifest").filter(|path| !path.as_os_str().is_empty())
        {
            manifest
        } else if let Some(topology) = crate::gate_cli::text(&values, "topology") {
            PathBuf::from("output").join(topology).join("manifest.yaml")
        } else {
            PathBuf::from("manifest.yaml")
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
    let facts = Facts {
        ngc_torch: crate::gate_cli::text(&values, "ngc_torch").filter(|text| !text.is_empty()),
        wheel_asset: crate::gate_cli::text(&values, "wheel_asset").filter(|text| !text.is_empty()),
        requested: crate::gate_cli::text(&values, "track"),
    };
    let (track, arch) = resolve_text(&torch_pin, sm_arch.as_deref(), &facts)?;
    let shown = format_proposal(track, arch, sm_arch, sm_source, &facts);
    print(world, &shown)?;
    Ok(Argument::None)
}

fn format_proposal(
    track: TrackProposal,
    arch: Option<String>,
    input: Option<String>,
    source: Option<String>,
    facts: &Facts,
) -> String {
    let missing_arch = arch.is_none();
    let mut report = json!({
        "build_track": {"decision": track.decision, "rationale": track.rationale, "arbiter": "smoke"},
        "source_build": {"torch_cuda_arch": arch, "sm_arch_input": input, "sm_arch_source": source},
    });
    if facts.ngc_torch.is_some() || facts.wheel_asset.is_some() || facts.requested.is_some() {
        report["build_track"]["facts"] = json!({"ngc_torch": facts.ngc_torch, "wheel_asset": facts.wheel_asset, "requested_track": facts.requested});
    }
    if missing_arch {
        report["source_build"]["note"] = json!("torch_cuda_arch 미해소 — --sm-arch 또는 manifest compute_capability 필요 (source-build 트랙이면 TORCH_CUDA_ARCH_LIST 빈값 → 렌더 fail-loud)");
    }
    json::pretty(&report)
}
