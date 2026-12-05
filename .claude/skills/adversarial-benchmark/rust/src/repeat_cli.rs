//! Command line of `repeat_axis`: `resolve`, `record-run`, `aggregate-level` and `--self-test`.
//!
//! The command line is the original program's `argparse` interface byte for byte: usage, help and error text for the
//! top parser and for each subparser (see [`crate::argv`]), the order in which `argparse` meets options before the
//! subcommand word, and the way an "unrecognized arguments" error of a subparser is raised by the top parser. A
//! word the original rejects is rejected here; the Rust-only commands live in the separate `repeat_axis_api`
//! program ([`crate::repeat_api_cli`]) so that they cannot change what this program answers.
//!
//! Exit status: 0 success, 2 for a refusal (`RepeatAxisError` or an argument error), 1 for a failed self-test or an
//! exception the original does not handle (reported as a traceback marker and the final `Class: message` line).

use crate::error::ErrorKind;
use std::ffi::OsString;

use crate::argv::{
    self, repeat_axis_args as arg, Matches, Spec, REPEAT_AXIS, REPEAT_AXIS_AGGREGATE_LEVEL,
    REPEAT_AXIS_RECORD_RUN, REPEAT_AXIS_RESOLVE,
};
use crate::campaign_record::record_text;
use crate::campaign_record::CampaignField;
use crate::cli::{on_large_stack, write_stderr, PrintFailure, Streams, TRACEBACK_HEADER};
use crate::guidellm::Failure;
use crate::repeat_axis::REPEAT_KIND_WARM;
use crate::repeat_fs::{aggregate_level, record_run_from_cli, AggregateRequest, RunBoundary};
use crate::repeat_owner::{resolve_repeats, ConfiguredCampaignOwner, RepoRoot, ResolveRequest};
use crate::repeat_selftest::run_self_test;
use crate::terminal;
use crate::wire_text::{wire_text, WireText};
use agent_runtime_support::json::wire::Record;

/// What a run of the program is configured with besides its arguments.
#[derive(Clone, Debug)]
pub struct Runtime {
    pub repo_root: RepoRoot,
    pub owner: ConfiguredCampaignOwner,
}

impl Runtime {
    pub fn from_environment() -> Self {
        Runtime {
            repo_root: RepoRoot::from_environment(),
            owner: ConfiguredCampaignOwner::from_environment(),
        }
    }
}

const SUBCOMMANDS: [(&str, &Spec); 3] = [
    ("resolve", &REPEAT_AXIS_RESOLVE),
    ("record-run", &REPEAT_AXIS_RECORD_RUN),
    ("aggregate-level", &REPEAT_AXIS_AGGREGATE_LEVEL),
];

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[OsString], runtime: &Runtime, io: &mut Streams<'_>) -> i32 {
    let status = dispatch(args, runtime, io);
    io.finish(status)
}

// ── argparse: top parser with subcommands ───────────────────────────────────────

enum Command {
    Resolve(Matches),
    RecordRun(Matches),
    AggregateLevel(Matches),
}

enum Parsed {
    /// `-h` was reached first: print that parser's help, exit 0.
    Help(&'static Spec),
    /// `parser.error(message)` of that parser: its usage and the message on stderr, exit 2.
    Failed(&'static Spec, String),
    Run {
        self_test: bool,
        command: Option<Command>,
    },
}

/// Parse the options before the subcommand, then the selected command’s options.
fn parse_command_line(args: &[OsString]) -> Parsed {
    let split = args
        .iter()
        .position(|arg| arg == "--" || matches!(argv::is_option_like(&REPEAT_AXIS, arg), Ok(false)))
        .unwrap_or(args.len());
    let (leading, rest) = args.split_at(split);
    let (self_test, mut extras) = match argv::parse_known_with(&REPEAT_AXIS, leading) {
        argv::Known::Help => return Parsed::Help(&REPEAT_AXIS),
        argv::Known::Error(message) => return Parsed::Failed(&REPEAT_AXIS, message),
        argv::Known::Run(matches, extras) => (matches.flag(arg::SELF_TEST), extras),
    };
    let Some(word) = rest.first() else {
        return if extras.is_empty() {
            Parsed::Run {
                self_test,
                command: None,
            }
        } else {
            Parsed::Failed(&REPEAT_AXIS, argv::unrecognized(&extras))
        };
    };
    if word == "--" && rest.len() == 1 {
        extras.push(word.clone());
        return Parsed::Failed(&REPEAT_AXIS, argv::unrecognized(&extras));
    }
    let Some(word) = word.to_str() else {
        return Parsed::Failed(
            &REPEAT_AXIS,
            "argument cmd: value is not valid UTF-8".to_owned(),
        );
    };
    let Some((name, spec)) = SUBCOMMANDS.iter().find(|(name, _)| *name == word) else {
        let choices: Vec<_> = SUBCOMMANDS
            .iter()
            .map(|(name, _)| agent_runtime_support::repr_text::exact::repr_str(name))
            .collect();
        let shown = agent_runtime_support::repr_text::exact::repr_str(word);
        return Parsed::Failed(
            &REPEAT_AXIS,
            format!(
                "argument cmd: invalid choice: {shown} (choose from {})",
                choices.join(", ")
            ),
        );
    };
    let matches = match argv::parse_known_with(spec, &rest[1..]) {
        argv::Known::Help => return Parsed::Help(spec),
        argv::Known::Error(message) => return Parsed::Failed(spec, message),
        argv::Known::Run(matches, more) => {
            extras.extend(more);
            matches
        }
    };
    if !extras.is_empty() {
        return Parsed::Failed(&REPEAT_AXIS, argv::unrecognized(&extras));
    }
    let command = match *name {
        "resolve" => Command::Resolve(matches),
        "record-run" => Command::RecordRun(matches),
        _ => Command::AggregateLevel(matches),
    };
    Parsed::Run {
        self_test,
        command: Some(command),
    }
}

// ── running ─────────────────────────────────────────────────────────────────────

fn print_failed(io: &mut Streams<'_>, failure: &PrintFailure) -> i32 {
    let mut text = wire_text(TRACEBACK_HEADER);
    text.push_str(&failure.line());
    text.push_str("\n");
    write_stderr(io, &text);
    1
}

fn dispatch(args: &[OsString], runtime: &Runtime, io: &mut Streams<'_>) -> i32 {
    let (self_test, command) = match parse_command_line(args) {
        Parsed::Help(spec) => {
            io.print_help(spec.help(terminal::columns()));
            return 0;
        }
        Parsed::Failed(spec, message) => {
            let mut text = wire_text(spec.usage(terminal::columns()));
            text.push_str(spec.prog);
            text.push_str(": error: ");
            text.push_str(&message);
            text.push_str("\n");
            write_stderr(io, &text);
            return 2;
        }
        Parsed::Run { self_test, command } => (self_test, command),
    };
    if self_test {
        let report = on_large_stack(|| run_self_test(&runtime.repo_root, &runtime.owner));
        if let Err(failure) = io.print_lines(&wire_text(&report.stdout)) {
            return print_failed(io, &failure);
        }
        write_stderr(io, &wire_text(&report.stderr));
        return report.exit_code;
    }
    let Some(command) = command else {
        io.print_help(REPEAT_AXIS.help(terminal::columns()));
        return 2;
    };
    match on_large_stack(|| execute(&command, runtime)) {
        Ok(line) => match io.print(&line) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure),
        },
        Err(failure @ Failure::RepeatAxis(_)) => {
            let mut text = wire_text("[repeat_axis] ERROR ");
            text.push_text(&crate::wire_text::wire_text(&failure.message()));
            text.push_str("\n");
            write_stderr(io, &text);
            2
        }
        Err(failure) => {
            let mut text = wire_text(TRACEBACK_HEADER);
            text.push_text(&traceback_line(&failure));
            text.push_str("\n");
            write_stderr(io, &text);
            1
        }
    }
}

/// The last line of the traceback of an uncaught exception: `Class: message`. For the `SyntaxError` family
/// (an owner whose source does not compile) the traceback shows the bare `msg`, while `str(exception)` - what the
/// owner adapter relays - appends ` (file, line N)`; the suffix is dropped again here.
fn traceback_line(failure: &Failure) -> WireText {
    if !matches!(
        failure,
        Failure::Builtin(
            ErrorKind::SyntaxError | ErrorKind::IndentationError | ErrorKind::TabError,
            _
        )
    ) {
        return failure.line().into();
    }
    let message = failure.message();
    let shown = message
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once(" ("))
        .filter(|(_, location)| {
            let line = location
                .rsplit_once(", line ")
                .map_or(*location, |(_, line)| line);
            let line = line.strip_prefix("line ").unwrap_or(line);
            !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit())
        })
        .map_or(message.as_str(), |(msg, _)| msg);
    let mut text = wire_text(failure.class());
    if !shown.is_empty() {
        text.push_str(": ");
        text.push_str(shown);
    }
    text
}

fn text_value(matches: &Matches, action: usize) -> Record {
    matches
        .path(action)
        .map(crate::campaign_record::record_path)
        .unwrap_or_else(|| matches.value(action).map_or(Record::Null, record_text))
}

fn int_value(matches: &Matches, action: usize) -> Record {
    Record::Integer(
        matches
            .int(action)
            .map_or_else(|| "0".into(), ToString::to_string),
    )
}

/// The line the command prints.
fn execute(command: &Command, runtime: &Runtime) -> Result<WireText, Failure> {
    match command {
        Command::Resolve(matches) => {
            use arg::resolve as option;
            let request = ResolveRequest {
                argv_value: text_value(matches, option::REPEATS),
                argv_source: text_value(matches, option::REPEATS_SOURCE),
                campaign_id: text_value(matches, option::CAMPAIGN_ID),
                preset_default: text_value(matches, option::PRESET_DEFAULT),
                preset_source: text_value(matches, option::PRESET_SOURCE),
            };
            let resolved = resolve_repeats(&request, &runtime.repo_root, &runtime.owner)?;
            let mut line = wire_text(&resolved.count.to_string());
            line.push_str("\u{1f}");
            let source: Vec<u32> = resolved
                .source
                .code_points()
                .collect::<Vec<_>>()
                .iter()
                .map(|&point| if point == 0x1F { u32::from(' ') } else { point })
                .collect();
            line.push_text(&WireText::from_code_points(source));
            line.push_str("\u{1f}");
            line.push_str(REPEAT_KIND_WARM);
            Ok(line)
        }
        Command::RecordRun(matches) => {
            use arg::record_run as option;
            let boundary = RunBoundary {
                level: int_value(matches, option::LEVEL),
                run: int_value(matches, option::RUN),
                started_utc: text_value(matches, option::STARTED_UTC),
                ended_utc: text_value(matches, option::ENDED_UTC),
                run_bench_rc: int_value(matches, option::RUN_BENCH_RC),
                parse_rc: int_value(matches, option::PARSE_RC),
            };
            record_run_from_cli(
                matches
                    .path(option::RUN_DIR)
                    .map(crate::wire_text::path_text)
                    .as_ref()
                    .expect("required run directory"),
                &boundary,
            )
        }
        Command::AggregateLevel(matches) => {
            use arg::aggregate_level as option;
            let kind = matches
                .value(option::KIND)
                .map_or_else(|| record_text(REPEAT_KIND_WARM), record_text);
            let requested = int_value(matches, option::REQUESTED);
            let document = aggregate_level(
                &text_value(matches, option::LEVEL_DIR),
                &AggregateRequest {
                    requested: &requested,
                    requested_source: &text_value(matches, option::REQUESTED_SOURCE),
                    kind: &kind,
                },
            )?;
            let field = |key: &str| {
                document.get(key).map_or_else(
                    || wire_text("None"),
                    |value| CampaignField::Open(value).display_text().into(),
                )
            };
            let mut line = wire_text("[repeat_axis] ");
            line.push_text(
                &matches
                    .path(option::LEVEL_DIR)
                    .map(crate::wire_text::path_text)
                    .unwrap_or_default(),
            );
            line.push_str(" 완주 ");
            line.push_text(&field("repeats_completed"));
            line.push_str("/");
            line.push_text(&crate::wire_text::wire_text(
                &CampaignField::Open(&requested).display_text(),
            ));
            line.push_str(" · 밴드 ");
            line.push_text(&field("repro_band_pct"));
            line.push_str(" (");
            line.push_text(&field("repro_band_source"));
            line.push_str(")");
            Ok(line)
        }
    }
}
