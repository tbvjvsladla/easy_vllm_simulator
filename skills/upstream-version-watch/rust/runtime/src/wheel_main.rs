//! `main()` of `resolve_wheel.py` (lines 25-94): the command line, the release lookup, the wheel selection and the report.
//!
//! ```text
//! resolve_wheel.py [-h] [--arch ARCH] [--cuda CUDA] vllm_version
//! ```
//!
//! Exit status: 0 and the JSON of the chosen wheel on standard output; 4 (no wheel asset for the architecture, JSON error on standard error); 6 (with
//! `--base-cuda` and no `--cuda`: no `cuNNN` asset at or below the NGC base CUDA);
//! 5 (an explicit CUDA text without an exact asset, JSON with the neighbours on standard error); 2 (argparse); 1 (an exception nothing handles, as a
//! traceback on standard error). The business keeps the original's order: the arguments are parsed, then the release is fetched, then the names are
//! read, matched and chosen; `--arch` defaults to `platform.machine()` as given (no mapping), and an empty `--cuda` is no request.
//!
//! Outcomes this port does not decide are named, never disguised (status 70, [`Refusal`]): a fetch outside the scope of [`crate::wheel_fetch`], a
//! non-ASCII error report on a strict ASCII standard error, and what the other CLI modules of this package already refuse.

use crate::host::Sink;
use crate::http_direct::PyException;
use crate::main_cmd::{argument_error, intern, split_usage};
use crate::resolver_json::Report;
use crate::runtime_patch::StdioProfile;
use crate::thrown::Done;
use crate::torch_main::Refusal;
use crate::wheel_asset::{select, Candidate, RaiseSite, Raised, Selection};
use crate::wheel_fetch::{FetchError, Origin};
use crate::wheel_traceback::{
    fetch_report, print_report, script_report, Frame, HIGHEST_KEY, MAIN_GET, MAIN_HIGHEST,
    MAIN_ITERATE, MAIN_MATCH, MAIN_NAME, MAIN_NEAREST, MAIN_PRINT_NO_ASSETS, MAIN_PRINT_NO_CUDA,
    MAIN_PRINT_RESULT, MAIN_REQUESTED_MAJOR, MAIN_REQUESTED_MINOR, NEAREST_GENERATOR,
};
use agent_runtime_support::json::wire::Record;
use recipe_runtime::cliparse::{
    format_usage, terminal_width, Kind, Opt, Outcome, Positional, Spec, Value,
};
use std::collections::BTreeMap;

pub const PROGRAM: &str = "resolve_wheel.sh";

/// The release-by-tag endpoint of the original (`API`, a module constant that is never replaced).
pub const API: &str = "https://api.github.com/repos/vllm-project/vllm/releases/tags/v";
const DOWNLOAD_BASE: &str = "https://github.com/vllm-project/vllm/releases/download/v";
const NO_WHEEL_ASSETS: &str = "arch 매칭 wheel 자산 없음(+cu/무접미어 모두) — 자산 명명 스킴 변경 가능성 — vLLM release 페이지를 사람이 재확인";
const FORWARD_COMPAT_NOTE: &str = "CUDA minor 전방호환으로 동작하는 경우 많음 — 사전 기각 금지, 설치 시도 후 스모크/classify_failure 가 중재";

/// The release lookup of one run: `fetch_json(url)`.
pub type ReleaseFetcher<'a> = &'a dyn Fn(&str) -> Result<Record, FetchError>;

/// What a run is on: the console, `sys.argv`, the terminal width, the stream profile, `platform.machine()` and the release lookup.
pub struct WheelWorld<'a> {
    pub host: &'a mut dyn Sink,
    pub argv: crate::gate_cli::Argv<'a>,
    pub columns: Option<&'a str>,
    pub profile: StdioProfile,
    /// `platform.machine()` (`uname -m`).
    pub machine: String,
    pub fetch: ReleaseFetcher<'a>,
}

/// Where the traceback of an uncaught exception comes from.
#[derive(Clone, Debug)]
pub enum Trace {
    /// Raised inside `fetch_json`.
    Fetch(Origin),
    /// Raised by the script's own code; the frames below `main`, innermost first.
    Script(Vec<Frame>),
}

impl Trace {
    /// Whether the exception was raised `from None` (its context is suppressed). Only an exception that came out of `fetch_json` can be:
    /// `main` itself raises nothing with `from None`, and an exception passing through it keeps what it had.
    pub fn suppresses_context(&self) -> bool {
        match self {
            Trace::Fetch(origin) => origin.suppresses_context(),
            Trace::Script(_) => false,
        }
    }
}

/// How `main` stopped before returning.
pub enum Stop {
    /// `sys.exit(code)` or the `SystemExit` of argparse.
    Exit(i32),
    /// An exception nothing handles, with where its traceback starts.
    Raised {
        error: Box<PyException>,
        trace: Trace,
    },
    /// A report already in its final text: a failed write of a `print` or of argparse's output.
    Rendered(String),
    Refused(Refusal),
}

impl Stop {
    /// The text the interpreter writes to standard error for an uncaught exception (`script` is the path the frames name).
    pub fn report(&self, script: &str) -> Option<String> {
        match self {
            Stop::Raised {
                error,
                trace: Trace::Fetch(origin),
            } => Some(fetch_report(error, *origin, script)),
            Stop::Raised {
                error,
                trace: Trace::Script(frames),
            } => Some(script_report(error, frames, script)),
            Stop::Rendered(text) => Some(text.clone()),
            Stop::Exit(_) | Stop::Refused(_) => None,
        }
    }
}

type Flow<T> = Result<T, Stop>;

pub fn spec(prog: &str) -> Spec {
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
            option(
                &["--arch"],
                "arch",
                Kind::Utf8,
                Some("uname -m 값 (aarch64 | x86_64 · 기본: 이 호스트)"),
            ),
            option(
                &["--cuda"],
                "cuda",
                Kind::Utf8,
                Some("예 129. 미지정 시 자산에서 최고 cuXXX 자동"),
            ),
            option(
                &["--base-cuda"],
                "base_cuda",
                Kind::Utf8,
                Some("선택한 NGC 베이스의 CUDA_VERSION(예 13.2.1.009). 자동 선택을 이 버전 이하 cuXXX 로 한정"),
            ),
        ],
        group_required: false,
        positional: Some(Positional {
            dest: "vllm_version",
            help: Some("예: 0.21.0"),
        }),
    }
}

/// The parsed command line.
struct Arguments {
    vllm_version: String,
    arch: String,
    cuda: Option<String>,
    base_cuda: Option<String>,
}

fn arguments_of(values: &BTreeMap<&'static str, Value>, machine: &str) -> Option<Arguments> {
    Some(Arguments {
        vllm_version: crate::gate_cli::text(values, "vllm_version")?,
        arch: crate::gate_cli::text(values, "arch").unwrap_or_else(|| machine.to_owned()),
        cuda: crate::gate_cli::text(values, "cuda"),
        base_cuda: crate::gate_cli::text(values, "base_cuda").filter(|text| !text.is_empty()),
    })
}

/// The usage and help name the required positional `vllm_version`; the recipe package's `cliparse` can only model an optional one
/// (`[vllm_version]`), whose brackets are removed from every text it formats (the adaptation `ngc_main` makes for its positional).
fn requiring_positional(text: &str) -> String {
    text.replace("[vllm_version]", "vllm_version")
}

/// The arguments the parser's own `unrecognized arguments:` message lists (argparse reports a missing required argument before them).
fn unrecognized_in(message: &str) -> Vec<&str> {
    message
        .split_once("unrecognized arguments: ")
        .map(|(_, list)| list.trim_end().split(' ').collect())
        .unwrap_or_default()
}

fn parse_arguments(world: &mut WheelWorld<'_>) -> Flow<Arguments> {
    let program = world
        .argv
        .program_name()
        .unwrap_or_else(|| PROGRAM.to_owned());
    let spec = spec(&program);
    let width = terminal_width(world.columns);
    let usage = requiring_positional(&format_usage(&spec, width).to_owned());
    let required_error =
        || format!("{program}: error: the following arguments are required: vllm_version\n");
    let (status, stdout, stderr, head, rest) = match crate::gate_cli::validate_text_positional(
        world.argv.parse(&spec, world.columns),
        &spec,
        world.columns,
    ) {
        Outcome::Values(values) => match arguments_of(&values, &world.machine) {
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
            let missing = !unrecognized.is_empty()
                && matches!(world.argv.parse_excluding(&spec, world.columns, &unrecognized),
                    Outcome::Values(values) if arguments_of(&values, &world.machine).is_none());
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
        return Err(Stop::Rendered(failure.raised.report().to_string()));
    }
    Err(Stop::Exit(status))
}

/// The path the traceback frames name for the script: `argv[0]` when it ends in the script's name (made absolute against the working
/// directory when it is relative and has a directory part), else the canonical name.
pub fn script_file(argv0: Option<&std::ffi::OsStr>) -> std::ffi::OsString {
    crate::gate_cli::script_path(argv0, PROGRAM, false)
}

/// The position and characters of the first non-ASCII run in `text` as `UnicodeEncodeError('ascii', ...)` words them.
pub(crate) fn ascii_encode_error(points: impl Iterator<Item = u32>) -> Option<String> {
    let points = points.collect::<Vec<_>>();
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

fn refusal(boundary: &'static str, detail: impl Into<String>) -> Stop {
    Stop::Refused(Refusal {
        boundary,
        detail: detail.into(),
    })
}

/// The frames of an exception the script's own code raised, innermost first.
fn raise_frames(site: RaiseSite) -> Vec<Frame> {
    match site {
        RaiseSite::ReleaseGet => vec![MAIN_GET],
        RaiseSite::AssetsIteration => vec![MAIN_ITERATE],
        RaiseSite::AssetName => vec![MAIN_NAME],
        RaiseSite::NameMatch => vec![MAIN_MATCH],
        RaiseSite::RequestedMajor => vec![MAIN_REQUESTED_MAJOR],
        RaiseSite::RequestedMinor => vec![MAIN_REQUESTED_MINOR],
        RaiseSite::NearestGenerator => vec![NEAREST_GENERATOR, MAIN_NEAREST],
        RaiseSite::HighestKey => vec![HIGHEST_KEY, MAIN_HIGHEST],
    }
}

/// `print(text)` on standard output at line 89: the text, then the line end.
fn print_result(world: &mut WheelWorld<'_>, text: &str, script: &str) -> Flow<()> {
    if world.profile == StdioProfile::AsciiStrict {
        if let Some(block) = ascii_encode_error(text.chars().map(u32::from)) {
            return Err(Stop::Rendered(print_report(
                MAIN_PRINT_RESULT,
                &block,
                script,
            )));
        }
    }
    let written: Done<()> = world.host.out(text).and_then(|()| world.host.out("\n"));
    written.map_err(|failure| {
        Stop::Rendered(print_report(
            MAIN_PRINT_RESULT,
            &failure.raised.report().to_string(),
            script,
        ))
    })
}

/// `print(..., file=sys.stderr)` of an error report, from the `print` at `frame`.
fn print_error(world: &mut WheelWorld<'_>, text: &str, frame: Frame, script: &str) -> Flow<()> {
    if world.profile == StdioProfile::AsciiStrict
        && ascii_encode_error(text.chars().map(u32::from)).is_some()
    {
        return Err(refusal(
            "ascii_stream_message",
            "the message holds a non-ASCII character that a strict ASCII standard error refuses",
        ));
    }
    world
        .host
        .err(text)
        .and_then(|()| world.host.err("\n"))
        .map_err(|failure| {
            Stop::Rendered(print_report(
                frame,
                &failure.raised.report().to_string(),
                script,
            ))
        })
}

fn candidates_report(candidates: &[Candidate]) -> Report {
    Report::Array(candidates.iter().map(Candidate::report).collect())
}

fn script_failure(error: Raised) -> Stop {
    Stop::Raised {
        error: error.error,
        trace: Trace::Script(raise_frames(error.site)),
    }
}

fn fetch_failure(error: FetchError) -> Stop {
    match error {
        FetchError::Raised { error, origin } => Stop::Raised {
            error,
            trace: Trace::Fetch(origin),
        },
        FetchError::OutOfScope(scope) => refusal(
            "fetch_json",
            format!("{}: {}", scope.boundary, scope.detail),
        ),
        FetchError::Transport(transport) => refusal(
            "fetch_transport",
            format!(
                "{} failed: {} (its Python spelling was not captured)",
                transport.phase, transport.detail
            ),
        ),
    }
}

pub fn main(world: &mut WheelWorld<'_>) -> Flow<()> {
    let script = crate::gate_cli::display_path(std::path::Path::new(&script_file(
        world.argv.program_path(),
    )));
    let arguments = parse_arguments(world)?;
    let mut url = (API).to_owned();
    url.push_str(&arguments.vllm_version);
    let release = (world.fetch)(&url).map_err(fetch_failure)?;
    let selection = select(
        &release,
        &arguments.vllm_version,
        &arguments.arch,
        arguments.cuda.as_deref(),
    )
    .map_err(script_failure)?;
    match selection {
        Selection::NoWheelAssets { assets } => {
            let report = Report::Object(vec![
                ("error", Report::Utf8(NO_WHEEL_ASSETS)),
                ("arch", Report::Text(arguments.arch)),
                (
                    "assets",
                    Report::Array(assets.into_iter().map(Report::Text).collect()),
                ),
            ]);
            let text = report.pretty();
            print_error(world, &text, MAIN_PRINT_NO_ASSETS, &script)?;
            Err(Stop::Exit(4))
        }
        Selection::NoExactCuda {
            requested,
            available,
            default_variants,
            nearest,
        } => {
            let mut error = ("cu").to_owned();
            error.push_str(&requested);
            error.push_str(" 정확일치 자산 없음");
            let report = Report::Object(vec![
                ("error", Report::Text(error)),
                ("available", candidates_report(&available)),
                ("default_variants", candidates_report(&default_variants)),
                (
                    "forward_compat_hint",
                    Report::Object(vec![
                        ("nearest_cu_candidates", candidates_report(&nearest)),
                        ("note", Report::Utf8(FORWARD_COMPAT_NOTE)),
                    ]),
                ),
            ]);
            let text = report.pretty();
            print_error(world, &text, MAIN_PRINT_NO_CUDA, &script)?;
            Err(Stop::Exit(5))
        }
        Selection::Chosen {
            chosen,
            candidates,
            default_variants,
        } => {
            let explicit = arguments.cuda.as_deref().is_some_and(|text| !text.is_empty());
            let chosen = match (arguments.base_cuda.as_deref(), explicit, chosen.cuda.is_some()) {
                (Some(base), false, true) => {
                    let Some(ceiling) = base_cuda_digits(base) else {
                        print_error(world, &format!("{{\"error\": \"--base-cuda {base:?} 를 CUDA major.minor 로 읽을 수 없다\"}}"), MAIN_PRINT_NO_CUDA, &script)?;
                        return Err(Stop::Exit(2));
                    };
                    match at_or_below(&candidates, ceiling) {
                        Some(fit) => fit,
                        None => {
                            let report = Report::Object(vec![
                                ("error", Report::Text(format!("NGC 베이스 CUDA {base} (cu{ceiling}) 이하의 cuXXX wheel 자산 없음 — 베이스보다 새 CUDA 로 빌드된 wheel 은 이 베이스에서 쓰지 않는다; source-build 제안(HITL ①)"))),
                                ("available", candidates_report(&candidates)),
                                ("default_variants", candidates_report(&default_variants)),
                            ]);
                            let text = report.pretty();
                            print_error(world, &text, MAIN_PRINT_NO_CUDA, &script)?;
                            return Err(Stop::Exit(6));
                        }
                    }
                }
                _ => chosen,
            };
            let mut wheel_url = (DOWNLOAD_BASE).to_owned();
            wheel_url.push_str(&arguments.vllm_version);
            wheel_url.push('/');
            wheel_url.push_str(&chosen.name);
            let report = Report::Object(vec![
                ("vllm_version", Report::Text(arguments.vllm_version)),
                ("arch", Report::Text(arguments.arch)),
                ("cuda_version", Report::optional(chosen.cuda)),
                ("manylinux", Report::Text(chosen.manylinux)),
                ("asset_name", Report::Text(chosen.name)),
                ("wheel_url", Report::Text(wheel_url)),
                ("all_arch_assets", candidates_report(&candidates)),
                ("default_variants", candidates_report(&default_variants)),
            ]);
            let text = report.pretty();
            print_result(world, &text, &script)
        }
    }
}

/// `13.2.1.009` / `13.2` / `132` → the `cuNNN` number of that CUDA (`132`).
fn base_cuda_digits(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.bytes().all(|b| b.is_ascii_digit()) {
        return text.parse().ok();
    }
    let mut parts = text.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next()?.parse().ok()?;
    (minor < 10).then_some(major * 10 + minor)
}

/// The candidate with the greatest `cuNNN` not above `ceiling` (the last of equals, as the automatic choice takes it).
fn at_or_below(candidates: &[Candidate], ceiling: u32) -> Option<Candidate> {
    candidates
        .iter()
        .filter_map(|candidate| {
            let digits: u32 = candidate.cuda.as_deref()?.parse().ok()?;
            (digits <= ceiling).then_some((digits, candidate))
        })
        .fold(None, |best: Option<(u32, &Candidate)>, (digits, candidate)| match best {
            Some((held, _)) if held > digits => best,
            _ => Some((digits, candidate)),
        })
        .map(|(_, candidate)| candidate.clone())
}

#[cfg(test)]
mod base_cuda_tests {
    use super::*;

    fn candidate(cuda: &str) -> Candidate {
        Candidate {
            name: format!("vllm-0.34.0+cu{cuda}-cp38-abi3-manylinux_2_35_aarch64.whl"),
            cuda: Some(cuda.to_owned()),
            manylinux: "manylinux_2_35".to_owned(),
            variant: None,
        }
    }

    #[test]
    fn the_automatic_pick_stays_at_or_below_the_base_cuda() {
        assert_eq!(base_cuda_digits("13.2.1.009"), Some(132));
        assert_eq!(base_cuda_digits("12.9"), Some(129));
        assert_eq!(base_cuda_digits("130"), Some(130));
        assert_eq!(base_cuda_digits("x"), None);
        let candidates = [candidate("129"), candidate("130"), candidate("133")];
        assert_eq!(at_or_below(&candidates, 132).unwrap().cuda.as_deref(), Some("130"));
        assert_eq!(at_or_below(&candidates, 129).unwrap().cuda.as_deref(), Some("129"));
        assert!(at_or_below(&candidates, 128).is_none());
    }
}
