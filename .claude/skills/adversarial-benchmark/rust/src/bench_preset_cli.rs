//! Command line of `bench_preset`: `validate`, `default`, `resolve` and `--self-test`.
//!
//! The interface is the original program's `argparse` interface byte for byte (usage, help and error text of the top
//! parser and of each subparser, see [`crate::argv`]); the Rust-only commands live in the separate
//! `bench_preset_api` program ([`crate::bench_preset_api_cli`]).
//!
//! Where the original found its own files (`SKILL_DIR`, `REPO_ROOT`) this program is given them by
//! `BENCH_PRESET_SKILL_DIR` and `BENCH_PRESET_REPO_ROOT` (see [`Runtime`]); a command that needs one without it fails
//! by name. The campaign owner is the Python `campaign_init.py`, reached through the repeat axis's query adapter
//! (`REPEAT_AXIS_CAMPAIGN_ADAPTER`, `REPEAT_AXIS_PYTHON`; default routing in `repeat_owner`).
//!
//! Exit status: 0 success, 2 for a refusal (`PresetError` or an argument error), 1 for a failed self-test or an
//! exception the original does not handle (a traceback marker and the final `Class: message` line).

use crate::argv::{
    self, bench_preset_args as arg, Matches, Spec, BENCH_PRESET, BENCH_PRESET_DEFAULT,
    BENCH_PRESET_RESOLVE, BENCH_PRESET_VALIDATE,
};
use crate::bench_preset::{
    self, load_native_preset, parse_knob_reasons, parse_pins, preset_error, read_serving_caps,
    repo_root_from_environment, resolve_transport, Resolution, ResolveArguments, ResolveValue,
    SkillDir, BINDINGS_REL, DEFAULT_PRESET, FULL_BENCH, KNOB_SPECS, REPEAT_KIND,
};
use crate::bench_preset_selftest::run_self_test;
use crate::campaign_record::CampaignRecord as JsonRecord;
use crate::campaign_record::{record_path, record_text, CampaignField};
use crate::cli::{on_large_stack, write_stderr, PrintFailure, Streams, TRACEBACK_HEADER};
use crate::error::ErrorKind;
use crate::guidellm::Failure;
use crate::pyfs::native as fs;
use crate::repeat_owner::{ConfiguredCampaignOwner, RepoRoot};
use crate::repeat_text::native_text as cat;
use crate::terminal;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::exact::repr_str;
use agent_runtime_support::serde_json::Value;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// What a run is configured with besides its arguments.
#[derive(Clone, Debug)]
pub struct Runtime {
    pub skill_dir: SkillDir,
    pub repo_root: RepoRoot,
    pub owner: ConfiguredCampaignOwner,
}

impl Runtime {
    pub fn from_environment() -> Self {
        Runtime {
            skill_dir: SkillDir::from_environment(),
            repo_root: repo_root_from_environment(),
            owner: ConfiguredCampaignOwner::from_environment(),
        }
    }
}

const SUBCOMMANDS: [(&str, &Spec); 3] = [
    ("validate", &BENCH_PRESET_VALIDATE),
    ("default", &BENCH_PRESET_DEFAULT),
    ("resolve", &BENCH_PRESET_RESOLVE),
];

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[OsString], runtime: &Runtime, io: &mut Streams<'_>) -> i32 {
    let status = dispatch(args, runtime, io);
    io.finish(status)
}

// ── argparse: top parser with subcommands ───────────────────────────────────────

enum Command {
    Validate(Matches),
    Default(Matches),
    Resolve(Matches),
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
        .position(|arg| {
            arg == "--" || matches!(argv::is_option_like(&BENCH_PRESET, arg), Ok(false))
        })
        .unwrap_or(args.len());
    let (leading, rest) = args.split_at(split);
    let (self_test, mut extras) = match argv::parse_known_with(&BENCH_PRESET, leading) {
        argv::Known::Help => return Parsed::Help(&BENCH_PRESET),
        argv::Known::Error(message) => return Parsed::Failed(&BENCH_PRESET, message),
        argv::Known::Run(matches, extras) => (matches.flag(arg::SELF_TEST), extras),
    };
    let Some(word) = rest.first() else {
        return if extras.is_empty() {
            Parsed::Run {
                self_test,
                command: None,
            }
        } else {
            Parsed::Failed(&BENCH_PRESET, argv::unrecognized(&extras))
        };
    };
    if word == "--" && rest.len() == 1 {
        extras.push(word.clone());
        return Parsed::Failed(&BENCH_PRESET, argv::unrecognized(&extras));
    }
    let Some(word) = word.to_str() else {
        return Parsed::Failed(
            &BENCH_PRESET,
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
            &BENCH_PRESET,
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
        return Parsed::Failed(&BENCH_PRESET, argv::unrecognized(&extras));
    }
    let command = match *name {
        "validate" => Command::Validate(matches),
        "default" => Command::Default(matches),
        _ => Command::Resolve(matches),
    };
    Parsed::Run {
        self_test,
        command: Some(command),
    }
}

// ── running ─────────────────────────────────────────────────────────────────────

fn print_failed(io: &mut Streams<'_>, failure: &PrintFailure) -> i32 {
    let mut text = TRACEBACK_HEADER.to_owned();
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
            let mut text = spec.usage(terminal::columns()).to_owned();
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
        let report = on_large_stack(|| run_self_test(runtime));
        if let Err(failure) = io.print_lines(&report.stdout) {
            return print_failed(io, &failure);
        }
        write_stderr(io, &report.stderr);
        return report.exit_code;
    }
    let Some(command) = command else {
        io.print_help(BENCH_PRESET.help(terminal::columns()));
        return 2;
    };
    // The output lines are collected while the command runs and printed one by one afterwards; a refusal part way
    // leaves what the command did to the file system, but the original prints only after its last refusal point.
    match on_large_stack(|| execute(&command, runtime)) {
        Ok(lines) => {
            for line in &lines {
                if let Err(failure) = line.print(io) {
                    return print_failed(io, &failure);
                }
            }
            0
        }
        Err(failure @ Failure::Preset(_)) => {
            let mut text = "[bench_preset] ERROR ".to_owned();
            text.push_str(&failure.message());
            text.push_str("\n");
            write_stderr(io, &text);
            2
        }
        Err(failure) => {
            let mut text = TRACEBACK_HEADER.to_owned();
            text.push_str(&traceback_line(&failure));
            text.push_str("\n");
            write_stderr(io, &text);
            1
        }
    }
}

/// The last line of the traceback of an uncaught exception: `Class: message`. For the `SyntaxError` family
/// the traceback shows the bare `msg` while `str(exception)` appends ` (file, line N)`; the suffix is dropped.
fn traceback_line(failure: &Failure) -> String {
    // An exception class of another module is printed with its module: the original's `repeat_axis.RepeatAxisError`
    // (a `PresetError` is defined in the program itself, `__main__`, and is never printed bare because it is caught).
    if matches!(failure, Failure::RepeatAxis(_)) {
        let mut text = String::from("repeat_axis.RepeatAxisError");
        if !failure.message().is_empty() {
            text.push_str(": ");
            text.push_str(&failure.message());
        }
        return text;
    }
    if !matches!(
        failure,
        Failure::Builtin(
            ErrorKind::SyntaxError | ErrorKind::IndentationError | ErrorKind::TabError,
            _
        )
    ) {
        return failure.line();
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
    let mut text = String::from(failure.class());
    if !shown.is_empty() {
        text.push_str(": ");
        text.push_str(shown);
    }
    text
}

fn text_value(matches: &Matches, action: usize) -> Record {
    matches
        .path(action)
        .map(record_path)
        .unwrap_or_else(|| matches.value(action).map_or(Record::Null, record_text))
}

fn texts_value(matches: &Matches, action: usize) -> Record {
    Record::Array(matches.values_of(action).map(record_text).collect())
}

enum OutputLine {
    Text(String),
    Path { prefix: String, path: PathBuf },
}

impl OutputLine {
    fn print(&self, io: &mut Streams<'_>) -> Result<(), PrintFailure> {
        match self {
            Self::Text(line) => io.print(line),
            Self::Path { prefix, path } => io.print_path_line(prefix, path),
        }
    }
}

/// What the command prints (one `print` per line); the file side effects have happened by then.
fn execute(command: &Command, runtime: &Runtime) -> Result<Vec<OutputLine>, Failure> {
    match command {
        Command::Validate(matches) => {
            let preset = text_value(matches, arg::validate::PRESET);
            let loaded = load_native_preset(&preset, &runtime.skill_dir)?;
            Ok(vec![OutputLine::Path {
                prefix: "[bench_preset] OK — ".into(),
                path: loaded.path,
            }])
        }
        Command::Default(matches) => default_line(matches, runtime),
        Command::Resolve(matches) => resolve_lines(matches, runtime),
    }
}

fn default_line(matches: &Matches, runtime: &Runtime) -> Result<Vec<OutputLine>, Failure> {
    let preset = text_value(matches, arg::default::PRESET);
    let loaded = load_native_preset(&preset, &runtime.skill_dir)?;
    let knob = matches.value(arg::default::KNOB).unwrap_or_default();
    let knob_map = loaded.document["knobs"]
        .as_object()
        .expect("validated knobs");
    let Some(knob_doc) = knob_map.get(knob) else {
        let mut names: Vec<_> = knob_map.keys().collect();
        names.sort_unstable();
        let names = names.into_iter().map(|name| record_text(name)).collect();
        return Err(preset_error(cat!(
            "knob ",
            repr_str(knob),
            " 를 모른다(",
            Record::Array(names).repr(),
            ")"
        )));
    };
    let default = &knob_doc["default"];
    if default.is_null() {
        return Err(preset_error(cat!(
            "knob ",
            repr_str(knob),
            " 는 기본값이 없다(기본값 없음 결정)"
        )));
    }
    let shown = default.shell_text();
    let prefix = format!("{shown}\u{1f}");
    let line = match matches.path(arg::default::PRESET) {
        Some(path) if !path.as_os_str().is_empty() => OutputLine::Path {
            prefix,
            path: path.to_path_buf(),
        },
        _ => OutputLine::Text(format!("{prefix}{DEFAULT_PRESET}")),
    };
    Ok(vec![line])
}

/// A relative filesystem path for a preset inside the repository.
fn relative_to(path: &Path, root: &Path) -> Option<PathBuf> {
    let path = fs::normalize(path);
    let root = fs::normalize(root);
    path.strip_prefix(root).ok().map(fs::normalize)
}

fn resolve_lines(matches: &Matches, runtime: &Runtime) -> Result<Vec<OutputLine>, Failure> {
    use arg::resolve as option;
    let blank = |value: &Record| {
        CampaignField::Open(value)
            .text()
            .is_some_and(|text| text.trim().is_empty())
    };
    let pinned_by = text_value(matches, option::PINNED_BY);
    if blank(&pinned_by) {
        return Err(preset_error(
            "--pinned-by 는 사람 발화의 전사다 — 빈 값은 귀속이 아니다",
        ));
    }
    let approved_by = text_value(matches, option::APPROVED_BY);
    if blank(&approved_by) {
        return Err(preset_error(
            "--approved-by 는 사람 발화의 전사다 — 빈 값은 승인이 아니다",
        ));
    }
    let preset = text_value(matches, option::PRESET);
    let loaded = load_native_preset(&preset, &runtime.skill_dir)?;
    let name = if preset.is_truthy() {
        preset.clone()
    } else {
        record_text(DEFAULT_PRESET)
    };
    let mut cli = Record::Object(Vec::new());
    for spec in &KNOB_SPECS {
        let action = match spec.name {
            "levels" => Some(option::LEVELS),
            "input_len" => Some(option::INPUT_LEN),
            "output_len" => Some(option::OUTPUT_LEN),
            "num_prompts" => Some(option::NUM_PROMPTS),
            "warmups" => Some(option::WARMUPS),
            "repeats" => Some(option::REPEATS),
            "backend" => Some(option::BACKEND),
            "bench_budget_mib" => Some(option::BENCH_BUDGET_MIB),
            _ => None,
        };
        cli.set(
            spec.name,
            action.map_or(Record::Null, |action| text_value(matches, action)),
        );
    }
    let dry_run = matches.flag(option::DRY_RUN);
    let serving =
        read_serving_caps(&text_value(matches, option::SERVING_YAML), dry_run)?.into_record();
    let dry_run = Record::Bool(dry_run);
    let pins = parse_pins(&texts_value(matches, option::PIN))?;
    let reasons = parse_knob_reasons(&texts_value(matches, option::KNOB_REASON))?;
    let (tool, campaign_id, repeats_source) = (
        text_value(matches, option::TOOL),
        text_value(matches, option::CAMPAIGN_ID),
        text_value(matches, option::REPEATS_SOURCE),
    );
    resolve_transport(
        &ResolveArguments {
            preset_doc: &loaded.document,
            preset_name: &name,
            tool: &tool,
            cli: &cli,
            cli_pins: &pins,
            pinned_by: &pinned_by,
            knob_reasons: &reasons,
            approved_by: &approved_by,
            campaign_id: &campaign_id,
            serving: &serving,
            repo_root: &runtime.repo_root,
            repeats_source: &repeats_source,
            dry_run: &dry_run,
        },
        &runtime.owner,
        |resolution| write_resolution(matches, runtime, &loaded, resolution),
        |resolution| write_resolution(matches, runtime, &loaded, resolution),
    )
}

fn write_resolution<V: ResolveValue>(
    matches: &Matches,
    runtime: &Runtime,
    loaded: &bench_preset::LoadedPreset<Value>,
    resolution: Resolution<V>,
) -> Result<Vec<OutputLine>, Failure> {
    use arg::resolve as option;
    let mut output_record = resolution.block.clone().into_record();
    let relative = relative_to(&loaded.path, runtime.repo_root.get()?);
    let shown_path = relative.unwrap_or_else(|| loaded.path.clone());
    output_record.set_record(
        "preset_path",
        JsonRecord::Open(record_path(&shown_path)).into_native_if_lossless(),
    );
    let bound = loaded.bindings[FULL_BENCH]
        .as_str()
        .expect("validated binding");
    output_record.set(
        "binding",
        Value::String(cat!(
            FULL_BENCH,
            " → config/",
            bound,
            "/ (",
            BINDINGS_REL,
            ")"
        )),
    );
    let record_out = fs::normalize(
        matches
            .path(option::RECORD_OUT)
            .unwrap_or_else(|| Path::new("")),
    );
    fs::mkdir_parents_exist_ok(fs::parent(&record_out).as_path())?;
    let mut text = crate::json_stream::render_indented(&output_record.into_open(), 2)?;
    text.push_str("\n");
    fs::write_json_text(&record_out, &text)?;
    let mut lines = Vec::new();
    for spec in &KNOB_SPECS {
        if let Some(shell_key) = spec.shell_key {
            let value = resolution
                .values
                .field(spec.name)
                .map_or_else(String::new, ResolveValue::shell_text);
            lines.push(OutputLine::Text(cat!(shell_key, "\u{1f}", value)));
        }
    }
    let repeats_source_text = resolution
        .block
        .field("knobs")
        .and_then(|knobs| knobs.field("repeats"))
        .and_then(|record| record.field("repeats_source"))
        .map_or_else(String::new, ResolveValue::display_text);
    let cleaned = repeats_source_text.replace('\u{1f}', " ");
    lines.push(OutputLine::Text(cat!("REPEATS_SOURCE\u{1f}", cleaned)));
    lines.push(OutputLine::Text(cat!("REPEAT_KIND\u{1f}", REPEAT_KIND)));
    lines.push(OutputLine::Path {
        prefix: "PRESET_PATH\u{1f}".into(),
        path: shown_path,
    });
    lines.push(OutputLine::Text(cat!(
        "DATASET_KIND\u{1f}",
        resolution
            .values
            .field("dataset_kind")
            .map_or("None".into(), ResolveValue::display_text)
    )));
    Ok(lines)
}
