//! `main()` of `resolve_ngc_tag.py`: the torch pin becomes its release text, the candidate tags (the explicit list, else the months counted down
//! from `--start`, else the registry's own monthly tags newest first) are probed newest first through `inspect_env`, the first tag whose build version normalizes to the pin is printed as JSON,
//! the tuple-prefix matches are collected on the way, and no match ends with the error JSON on standard error.
//!
//! Exit status: 0 (a match); 2 (argparse); 5 (neither `--candidates` nor `--start`, and the registry tag list is unreadable: fail closed); 1 (the architecture cannot be decided, or an exception nothing
//! handles); 4 (no exact match). The business keeps the original's order: `--arch` is validated after parsing and before anything else, `norm` of
//! the pin runs before the candidates are chosen, a truthy `--candidates` wins over `--start` (even when it holds only separators), and an exception
//! of `gen_candidates` or `inspect_env` ends the run uncaught.
//!
//! Outcomes this port does not decide are named, never disguised (status 70, [`Refusal`]): a month count above [`crate::ngc_tag::MONTHS_LIMIT`] (of a valid start), a non-ASCII
//! message on a strict ASCII standard error, and what the other CLI modules of this package already refuse.

use crate::host::Sink;
use crate::main_cmd::{argument_error, intern, split_usage};
use crate::ngc_inspect::Docker;
use crate::ngc_tag::{
    gen_candidates, inspect_env, norm_text, release_of_text, CandidateRequest, InspectRequest,
    Raised, IMAGE,
};
use crate::ngc_traceback::{frames, print_match, Entry};
use crate::resolver_json::Report;
use crate::runtime_patch::StdioProfile;
use crate::thrown::Done;
use crate::torch_main::Refusal;
use crate::torch_traceback::Site;
use agent_runtime_support::{json, serde_json};
use num_bigint::BigInt;
use recipe_runtime::cliparse::parse;
use recipe_runtime::cliparse::{
    format_usage, terminal_width, Kind, Opt, Outcome, Positional, Spec, Value,
};

pub const PROGRAM: &str = "resolve_ngc_tag.sh";
const ARCHITECTURES: [&str; 2] = ["arm64", "amd64"];
const REGISTRY_UNREADABLE: &str = "NGC 레지스트리 태그 목록 판독 불가 — 베이스 후보를 추정하지 않는다. --candidates 로 사람이 지정하라(HITL)";
const PREFIX_NOTE: &str = "prefix-match — 최종 중재=스모크";
const NO_MATCH: &str = "매칭 NGC 태그 없음(완전일치) — 매칭 베이스 없음 ≠ 빌드 불가 — 후속: NGC release-notes 매트릭스 확인 + 더 새 베이스 승격 검토(라우팅: .claude/rules/workflow.md §실패 라우팅 'NGC base mismatch' — 후보 헤더/로그 증거 → HITL → 해소값 override → S3. 시도-빌드 우회는 .claude/skills/upstream-version-watch/references/source-build.md §3)";

/// What a run is on: the console, `sys.argv`, the terminal width, the stream profile, the Docker boundary and `platform.machine()`.
pub struct NgcWorld<'a> {
    pub host: &'a mut dyn Sink,
    pub argv: &'a [std::ffi::OsString],
    pub columns: Option<&'a str>,
    pub profile: StdioProfile,
    pub docker: &'a dyn Docker,
    /// The registry's monthly tags, newest first ([`crate::ngc_registry::list`]); used when neither `--candidates` nor `--start` is given.
    pub registry: &'a dyn Fn() -> Result<Vec<String>, String>,
    /// `platform.machine()` (`uname -m`).
    pub machine: String,
    /// The frames an uncaught exception shows, innermost first.
    pub frames: Vec<Site>,
}

/// How `main` stopped before returning.
pub enum Stop {
    /// `sys.exit(code)` or the `SystemExit` of argparse.
    Exit(i32),
    /// An exception nothing handles, as its `Class: message` block.
    Uncaught(String),
    Refused(Refusal),
}

type Flow<T> = Result<T, Stop>;

/// The architecture `platform.machine()` selects by default (`None`: no entry for it).
pub fn host_architecture(machine: &str) -> Option<&'static str> {
    Some(match machine {
        "aarch64" | "arm64" => "arm64",
        "x86_64" | "amd64" => "amd64",
        _ => return None,
    })
}

pub fn spec(prog: &str, host: Option<&str>) -> Spec {
    let host_text = host.unwrap_or("None");
    let arch_help: &'static str =
        Box::leak(format!("arm64 | amd64 (기본: 이 호스트 = {host_text})").into_boxed_str());
    let option = |flags: &'static [&'static str], dest, kind, help| Opt {
        flags,
        dest,
        kind,
        help,
        required: false,
        group: None,
    };
    Spec {
        prog: intern(prog),
        description: "",
        options: vec![
            option(&["-h", "--help"], "help", Kind::Help, None),
            option(&["--arch"], "arch", Kind::Utf8, Some(arch_help)),
            option(
                &["--start"],
                "start",
                Kind::Utf8,
                Some("YY.MM (가장 최신 후보). newest→oldest 프로빙"),
            ),
            option(
                &["--months"],
                "months",
                Kind::Int,
                Some("프로빙할 최대 태그 수(--start 부터 거슬러 · 또는 레지스트리 최신부터)"),
            ),
            option(
                &["--candidates"],
                "candidates",
                Kind::Utf8,
                Some("명시 태그 목록(쉼표, newest-first)"),
            ),
        ],
        group_required: false,
        positional: Some(Positional {
            dest: "torch_pin",
            help: Some("예: 2.11.0"),
        }),
    }
}

/// The parsed command line.
struct Arguments {
    torch_pin: String,
    arch: Option<String>,
    start: Option<String>,
    months: BigInt,
    candidates: Option<String>,
}

fn arguments_of(
    values: &std::collections::BTreeMap<&'static str, Value>,
    host: Option<&str>,
) -> Option<Arguments> {
    let months = match values.get("months") {
        Some(Value::Int(number)) => number.clone(),
        _ => BigInt::from(18),
    };
    Some(Arguments {
        torch_pin: crate::gate_cli::text(values, "torch_pin")?,
        arch: crate::gate_cli::text(values, "arch").or_else(|| host.map(str::to_owned)),
        start: crate::gate_cli::text(values, "start"),
        months,
        candidates: crate::gate_cli::text(values, "candidates"),
    })
}

/// The usage and help name the required positional `torch_pin`; the recipe package's `cliparse` can only model an optional one (`[torch_pin]`),
/// whose brackets are removed from every text it formats (the same adaptation the `resolve_torch_pin` command makes).
fn requiring_positional(text: &str) -> String {
    text.replace("[torch_pin]", "torch_pin")
}

/// The arguments the parser's own `unrecognized arguments:` message lists (argparse reports a missing required argument before them).
fn unrecognized_in(message: &str) -> Vec<&str> {
    message
        .split_once("unrecognized arguments: ")
        .map(|(_, list)| list.trim_end().split(' ').collect())
        .unwrap_or_default()
}

fn parse_arguments(world: &mut NgcWorld<'_>) -> Flow<Arguments> {
    let program = world.argv.first().map_or_else(
        || PROGRAM.to_string(),
        |path| crate::gate_cli::program_name(path),
    );
    let host = host_architecture(&world.machine);
    let spec = spec(&program, host);
    let width = terminal_width(world.columns);
    let usage = requiring_positional(&format_usage(&spec, width).to_owned());
    let required_error =
        || format!("{program}: error: the following arguments are required: torch_pin\n");
    let (status, stdout, stderr, head, rest) = match crate::gate_cli::validate_text_positional(
        parse(&spec, &world.argv[1..], world.columns),
        &spec,
        world.columns,
    ) {
        Outcome::Values(values) => match arguments_of(&values, host) {
            Some(arguments) => return Ok(arguments),
            None => (
                2,
                String::default(),
                String::default(),
                usage.clone(),
                required_error(),
            ),
        },
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            let stdout = crate::gate_cli::compact_help(&stdout);
            let stderr = stderr.to_string();
            let (head, rest) = split_usage(&usage, &requiring_positional(&stderr));
            let unrecognized = unrecognized_in(&rest);
            let remaining: Vec<std::ffi::OsString> = world.argv[1..]
                .iter()
                .filter(|argument| !unrecognized.iter().any(|word| *argument == *word))
                .cloned()
                .collect();
            let missing = !unrecognized.is_empty()
                && matches!(parse(&spec, &remaining, world.columns),
                    Outcome::Values(values) if arguments_of(&values, host).is_none());
            if missing {
                (
                    2,
                    String::default(),
                    String::default(),
                    usage.clone(),
                    required_error(),
                )
            } else {
                (status, requiring_positional(&stdout), stderr, head, rest)
            }
        }
    };
    let mut message = None;
    if !stdout.is_empty() {
        world.host.parser_help(&stdout);
    }
    if !stderr.is_empty() || !rest.is_empty() {
        world.host.parser_error(&head, &rest);
        message = Some(rest);
    }
    if let Some(mut failure) = world.host.take_parser_failure() {
        if failure.raised.cause.is_none() {
            if let Some(context) = message.as_deref().and_then(argument_error) {
                failure.raised.cause = Some(Box::new(context));
                failure.raised.via_context = true;
            }
        }
        return Err(Stop::Uncaught(failure.raised.report().to_string()));
    }
    Err(Stop::Exit(status))
}

/// The position and characters of the first non-ASCII run in `text` as `UnicodeEncodeError('ascii', ...)` words them.
fn ascii_encode_error(text: &str) -> Option<String> {
    let points = text.chars().map(u32::from).collect::<Vec<_>>();
    let start = points.iter().position(|point| *point > 127)?;
    let end = start
        + points[start..]
            .iter()
            .take_while(|point| **point > 127)
            .count();
    let escaped = |point: u32| match point {
        0..=0xff => format!("\\x{point:02x}"),
        0x100..=0xffff => format!("\\u{point:04x}"),
        _ => format!("\\U{point:08x}"),
    };
    let subject = if end == start + 1 {
        format!("character '{}' in position {start}", escaped(points[start]))
    } else {
        format!("characters in position {start}-{}", end - 1)
    };
    Some(format!(
        "UnicodeEncodeError: 'ascii' codec can't encode {subject}: ordinal not in range(128)\n"
    ))
}

fn exception_report(error: Raised, entry: Entry, world: &mut NgcWorld<'_>) -> Stop {
    match error {
        Raised::Exception(row) => {
            world.frames = frames(entry, row.at);
            let mut report = format!("{}: ", row.kind.class());
            report.push_str(&row.message);
            report.push('\n');
            Stop::Uncaught(report)
        }
        Raised::Limit(detail) => Stop::Refused(Refusal {
            boundary: "months_limit",
            detail,
        }),
    }
}

/// `print(text)` on standard output: the text, then the line end.
fn print(world: &mut NgcWorld<'_>, text: &str) -> Flow<()> {
    if world.profile == StdioProfile::AsciiStrict {
        if let Some(report) = ascii_encode_error(text) {
            world.frames = print_match();
            return Err(Stop::Uncaught(report));
        }
    }
    let written: Done<()> = world.host.out(text).and_then(|()| world.host.out("\n"));
    written.map_err(|failure| {
        world.frames = print_match();
        Stop::Uncaught(failure.raised.report().to_string())
    })
}

/// `print(..., file=sys.stderr)`.
fn print_error(world: &mut NgcWorld<'_>, text: &str) -> Flow<()> {
    if world.profile == StdioProfile::AsciiStrict && ascii_encode_error(text).is_some() {
        return Err(Stop::Refused(Refusal {
            boundary: "ascii_stream_message",
            detail:
                "the message holds a non-ASCII character that a strict ASCII standard error refuses"
                    .to_string(),
        }));
    }
    world
        .host
        .err(text)
        .and_then(|()| world.host.err("\n"))
        .map_err(|failure| Stop::Uncaught(failure.raised.report().to_string()))
}

fn tuple_is_prefix(a: Option<&[BigInt]>, b: Option<&[BigInt]>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    if a == b {
        return false;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short.len() < long.len() && long[..short.len()] == *short
}

pub fn main(world: &mut NgcWorld<'_>) -> Flow<()> {
    let arguments = parse_arguments(world)?;
    let architecture = arguments.arch.as_ref().and_then(|arch| {
        ARCHITECTURES
            .into_iter()
            .find(|known| arch == known)
            .map(|name| (arch, name))
    });
    let Some((architecture, architecture_name)) = architecture else {
        let mut message = ("[ngc] FAIL: --arch 를 정할 수 없다(호스트 ").to_owned();
        message.push_str(&agent_runtime_support::repr_text::exact::repr_str(
            &world.machine,
        ));
        message.push_str(") — arm64 | amd64 를 명시하라");
        print_error(world, &message)?;
        return Err(Stop::Exit(1));
    };
    let target = norm_text(&arguments.torch_pin)
        .map_err(|error| exception_report(error, Entry::Target, world))?;
    let candidates: Vec<String> = match (&arguments.candidates, &arguments.start) {
        (Some(list), _) if !list.is_empty() => list
            .split(',')
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned)
            .collect(),
        // The candidate generator validates `start` (line 68 of the original) before it sizes `range(months)` (line 70) and only then names the month cap, so
        // a malformed start ends in the original's immediate `ValueError` however large `--months` is.
        (_, Some(start)) if !start.is_empty() => gen_candidates(CandidateRequest {
            start,
            months: &arguments.months,
        })
        .map_err(|error| exception_report(error, Entry::Candidates, world))?,
        // Neither: the registry's own list, newest first, at most `--months` tags (no fixed starting month).
        _ => match (world.registry)() {
            Ok(tags) => {
                let limit = usize::try_from(&arguments.months).unwrap_or(0);
                tags.into_iter().take(limit).collect()
            }
            Err(detail) => {
                let report = serde_json::json!({ "error": REGISTRY_UNREADABLE, "detail": detail });
                print_error(world, &json::python_default(&report).to_owned())?;
                return Err(Stop::Exit(5));
            }
        },
    };
    let target_tuple = release_of_text(&arguments.torch_pin).ok().flatten();
    let mut probed = Vec::new();
    let mut prefix_candidates = Vec::new();
    for tag in candidates {
        let probe = inspect_env(
            world.docker,
            InspectRequest {
                tag: &tag,
                arch: architecture,
            },
        )
        .map_err(|error| exception_report(error, Entry::Probe, world))?;
        let Some(env) = probe else {
            probed.push(Report::Object(vec![
                ("tag", Report::Text(tag)),
                ("status", Report::Utf8("UNAVAILABLE")),
            ]));
            continue;
        };
        let build_version = env
            .get("PYTORCH_BUILD_VERSION")
            .filter(|value| !value.is_empty())
            .or_else(|| env.get("PYTORCH_VERSION"));
        let build_text = build_version.filter(|value| !value.is_empty());
        let prefix = match build_text {
            Some(text) => Some(
                norm_text(text).map_err(|error| exception_report(error, Entry::Prefix, world))?,
            ),
            None => None,
        };
        let shown_build = || Report::optional(build_version.map(str::to_owned));
        probed.push(Report::Object(vec![
            ("tag", Report::Text(tag.clone())),
            ("build_version", shown_build()),
            ("prefix", Report::optional(prefix.clone())),
        ]));
        if prefix.as_ref() == Some(&target) {
            let mut image = format!("{IMAGE}:");
            image.push_str(&tag);
            let report = Report::Object(vec![
                ("torch_pin", Report::Text(arguments.torch_pin)),
                ("torch_prefix", Report::Text(target)),
                ("matched_tag", Report::Text(tag)),
                ("build_version", shown_build()),
                (
                    "cuda_version",
                    Report::optional(env.get("CUDA_VERSION").map(str::to_owned)),
                ),
                ("image", Report::Text(image)),
                ("arch", Report::Utf8(architecture_name)),
                ("probed", Report::Array(probed)),
                ("prefix_candidates", Report::Array(prefix_candidates)),
            ]);
            let text = report.pretty();
            return print(world, &text);
        }
        let build_release = match build_text {
            Some(text) => release_of_text(text).ok().flatten(),
            None => None,
        };
        if tuple_is_prefix(target_tuple.as_deref(), build_release.as_deref()) {
            prefix_candidates.push(Report::Object(vec![
                ("tag", Report::Text(tag)),
                ("build_version", shown_build()),
                ("note", Report::Utf8(PREFIX_NOTE)),
            ]));
        }
    }
    let report = Report::Object(vec![
        ("error", Report::Utf8(NO_MATCH)),
        ("torch_prefix", Report::Text(target)),
        ("prefix_candidates", Report::Array(prefix_candidates)),
        ("probed", Report::Array(probed)),
    ]);
    let text = report.pretty();
    print_error(world, &text)?;
    Err(Stop::Exit(4))
}
