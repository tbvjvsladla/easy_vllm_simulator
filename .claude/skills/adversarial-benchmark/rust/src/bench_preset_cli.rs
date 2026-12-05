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
    self, bench_preset_args as arg, Matches, Outcome, Spec, BENCH_PRESET, BENCH_PRESET_DEFAULT,
    BENCH_PRESET_RESOLVE, BENCH_PRESET_VALIDATE,
};
use crate::bench_preset::{
    self, load_native_preset, parse_knob_reasons, parse_pins, preset_error, read_serving_caps,
    repo_root_from_environment, resolve_transport, Resolution, ResolveArguments, ResolveValue,
    SkillDir, BINDINGS_REL, DEFAULT_PRESET, FULL_BENCH, KNOB_SPECS, REPEAT_KIND,
};
use crate::bench_preset_selftest::run_self_test;
use crate::campaign_record::CampaignRecord as JsonRecord;
use crate::campaign_record::{record_points, record_text, CampaignField};
use crate::cli::{on_large_stack, write_stderr, PrintFailure, Streams, TRACEBACK_HEADER};
use crate::guidellm::Failure;
use crate::pyfs;
use crate::repeat_owner::{ConfiguredCampaignOwner, RepoRoot};
use crate::repeat_text::cat;
use crate::terminal;
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::decimal;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::serde_json::Value;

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
const UNRECOGNIZED: &str = "unrecognized arguments: ";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[Text<'_>], runtime: &Runtime, io: &mut Streams<'_>) -> i32 {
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
    Failed(&'static Spec, WireText),
    Run {
        self_test: bool,
        command: Option<Command>,
    },
}

fn points(text: &str) -> Vec<u32> {
    text.chars().map(u32::from).collect()
}

/// `^-\d+$|^-\d*\.\d+$` with Unicode digits; `$` also matches before one trailing newline.
fn looks_like_negative_number(arg: &[u32]) -> bool {
    let candidates = [arg, arg.strip_suffix(&[0x0A]).unwrap_or(arg)];
    candidates.iter().any(|body| {
        let Some(rest) = body.strip_prefix(&[u32::from('-')]) else {
            return false;
        };
        let digits = |slice: &[u32]| {
            slice
                .iter()
                .all(|&c| char::from_u32(c).is_some_and(decimal::is_decimal))
        };
        match rest.iter().position(|&c| c == u32::from('.')) {
            None => !rest.is_empty() && digits(rest),
            Some(dot) => {
                digits(&rest[..dot]) && !rest[dot + 1..].is_empty() && digits(&rest[dot + 1..])
            }
        }
    })
}

/// Whether the top parser classifies `arg` as an option rather than a positional (`_parse_optional` against the
/// options `-h`, `--help` and `--self-test`).
fn top_parser_sees_option(arg: &[u32]) -> bool {
    let dash = u32::from('-');
    if arg.first() != Some(&dash) || arg == [dash, dash] {
        return false;
    }
    let known: Vec<Vec<u32>> = ["-h", "--help", "--self-test"]
        .iter()
        .map(|o| points(o))
        .collect();
    if known.iter().any(|option| option == arg) {
        return true;
    }
    if arg.len() == 1 {
        return false;
    }
    if let Some(at) = arg.iter().position(|&c| c == u32::from('=')) {
        if known.iter().any(|option| option == &arg[..at]) {
            return true;
        }
    }
    let prefix_matches = if arg[1] == dash {
        let prefix = match arg.iter().position(|&c| c == u32::from('=')) {
            Some(at) => &arg[..at],
            None => arg,
        };
        known.iter().any(|option| option.starts_with(prefix))
    } else {
        known
            .iter()
            .any(|option| option.as_slice() == &arg[..2] || option.starts_with(arg))
    };
    if prefix_matches {
        return true;
    }
    !(looks_like_negative_number(arg) || arg.contains(&u32::from(' ')))
}

fn unrecognized_tail(message: &WireText) -> Option<WireText> {
    let prefix = points(UNRECOGNIZED);
    message
        .code_points()
        .collect::<Vec<_>>()
        .strip_prefix(prefix.as_slice())
        .map(|tail| WireText::from_code_points(tail.to_vec()))
}

fn unrecognized(tail: &WireText) -> WireText {
    let mut message = wire_text(UNRECOGNIZED);
    message.push_text(tail);
    message
}

fn join_extras(first: Option<WireText>, second: WireText) -> WireText {
    match first {
        Some(mut text) => {
            text.push_str(" ");
            text.push_text(&second);
            text
        }
        None => second,
    }
}

/// `ArgumentParser.parse_args` of the original: options of the top parser, then the subcommand word and the
/// subparser's arguments. Unrecognized arguments of either are reported together by the top parser after the
/// subparser has finished (so a subparser error or `-h` wins over them).
fn parse_command_line(args: &[Text<'_>]) -> Parsed {
    let split = args
        .iter()
        .position(|arg| !top_parser_sees_option(&arg.code_points().collect::<Vec<_>>()))
        .unwrap_or(args.len());
    let (leading, rest) = args.split_at(split);

    let mut self_test = false;
    let mut leftover: Option<WireText> = None;
    match argv::parse_with(&BENCH_PRESET, leading) {
        Outcome::Help => return Parsed::Help(&BENCH_PRESET),
        Outcome::Error(message) => match unrecognized_tail(&message) {
            Some(tail) => leftover = Some(tail),
            None => return Parsed::Failed(&BENCH_PRESET, message),
        },
        Outcome::Run(matches) => self_test = matches.flag(arg::SELF_TEST),
    }

    let Some(word) = rest.first() else {
        return match leftover {
            Some(tail) => Parsed::Failed(&BENCH_PRESET, unrecognized(&tail)),
            None => Parsed::Run {
                self_test,
                command: None,
            },
        };
    };
    if word.matches_text("--") && rest.len() == 1 {
        return Parsed::Failed(
            &BENCH_PRESET,
            unrecognized(&join_extras(leftover, wire_text("--"))),
        );
    }
    let Some((name, spec)) = SUBCOMMANDS.iter().find(|(name, _)| word.matches_text(name)) else {
        let choices: Vec<String> = SUBCOMMANDS
            .iter()
            .map(|(name, _)| wire_text(name).repr())
            .collect();
        let mut message = wire_text("argument cmd: invalid choice: ");
        message.push_str(&word.repr());
        message.push_str(&format!(" (choose from {})", choices.join(", ")));
        return Parsed::Failed(&BENCH_PRESET, message);
    };
    let matches = match argv::parse_with(spec, &rest[1..]) {
        Outcome::Help => return Parsed::Help(spec),
        Outcome::Error(message) => match unrecognized_tail(&message) {
            Some(tail) => {
                return Parsed::Failed(&BENCH_PRESET, unrecognized(&join_extras(leftover, tail)))
            }
            None => return Parsed::Failed(spec, message),
        },
        Outcome::Run(matches) => matches,
    };
    if let Some(tail) = leftover {
        return Parsed::Failed(&BENCH_PRESET, unrecognized(&tail));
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
    let mut text = wire_text(TRACEBACK_HEADER);
    text.push_str(&failure.line());
    text.push_str("\n");
    write_stderr(io, &text);
    1
}

fn dispatch(args: &[Text<'_>], runtime: &Runtime, io: &mut Streams<'_>) -> i32 {
    let (self_test, command) = match parse_command_line(args) {
        Parsed::Help(spec) => {
            io.print_help(spec.help(terminal::columns()));
            return 0;
        }
        Parsed::Failed(spec, message) => {
            let mut text = wire_text(spec.usage(terminal::columns()));
            text.push_str(spec.prog);
            text.push_str(": error: ");
            text.push_text(&message);
            text.push_str("\n");
            write_stderr(io, &text);
            return 2;
        }
        Parsed::Run { self_test, command } => (self_test, command),
    };
    if self_test {
        let report = on_large_stack(|| run_self_test(runtime));
        if let Err(failure) = io.print_lines(&wire_text(&report.stdout)) {
            return print_failed(io, &failure);
        }
        write_stderr(io, &wire_text(&report.stderr));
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
                if let Err(failure) = io.print(line) {
                    return print_failed(io, &failure);
                }
            }
            0
        }
        Err(failure @ Failure::Preset(_)) => {
            let mut text = wire_text("[bench_preset] ERROR ");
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
/// the traceback shows the bare `msg` while `str(exception)` appends ` (file, line N)`; the suffix is dropped.
fn traceback_line(failure: &Failure) -> WireText {
    // An exception class of another module is printed with its module: the original's `repeat_axis.RepeatAxisError`
    // (a `PresetError` is defined in the program itself, `__main__`, and is never printed bare because it is caught).
    if matches!(failure, Failure::RepeatAxis(_)) {
        let mut text = wire_text("repeat_axis.RepeatAxisError");
        if !failure.message().is_empty() {
            text.push_str(": ");
            text.push_text(&crate::wire_text::wire_text(&failure.message()));
        }
        return text;
    }
    if !matches!(
        failure.class(),
        "SyntaxError" | "IndentationError" | "TabError"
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
        .value(action)
        .map_or(Record::Null, |text| record_points(text.clone()))
}

fn texts_value(matches: &Matches, action: usize) -> Record {
    Record::Array(
        matches
            .values_of(action)
            .iter()
            .cloned()
            .map(record_points)
            .collect(),
    )
}

/// What the command prints (one `print` per line); the file side effects have happened by then.
fn execute(command: &Command, runtime: &Runtime) -> Result<Vec<WireText>, Failure> {
    match command {
        Command::Validate(matches) => {
            let preset = text_value(matches, arg::validate::PRESET);
            let loaded = load_native_preset(&preset, &runtime.skill_dir)?;
            Ok(vec![cat!("[bench_preset] OK — ", loaded.path)])
        }
        Command::Default(matches) => default_line(matches, runtime),
        Command::Resolve(matches) => resolve_lines(matches, runtime),
    }
}

fn default_line(matches: &Matches, runtime: &Runtime) -> Result<Vec<WireText>, Failure> {
    let preset = text_value(matches, arg::default::PRESET);
    let loaded = load_native_preset(&preset, &runtime.skill_dir)?;
    let knob = matches
        .value(arg::default::KNOB)
        .cloned()
        .unwrap_or_default();
    let knob_map = loaded.document["knobs"]
        .as_object()
        .expect("validated knobs");
    let Some(knob_doc) = knob.to_utf8().and_then(|name| knob_map.get(&name)) else {
        let mut names: Vec<_> = knob_map.keys().collect();
        names.sort_unstable();
        let names = names.into_iter().map(|name| record_text(name)).collect();
        return Err(preset_error(cat!(
            "knob ",
            knob.repr(),
            " 를 모른다(",
            Record::Array(names).repr(),
            ")"
        )));
    };
    let default = &knob_doc["default"];
    if default.is_null() {
        return Err(preset_error(cat!(
            "knob ",
            knob.repr(),
            " 는 기본값이 없다(기본값 없음 결정)"
        )));
    }
    let shown = default.shell_text();
    let name = if preset.is_truthy() {
        CampaignField::Open(&preset).display_text()
    } else {
        wire_text(DEFAULT_PRESET)
    };
    Ok(vec![cat!(shown, "\u{1f}", name)])
}

/// `str(path.relative_to(root))`, or `None` when `path` is not under `root`.
fn relative_to(path: &WireText, root: &WireText) -> Option<WireText> {
    let path = pyfs::normalize(path);
    let root = pyfs::normalize(root);
    if path == root {
        return Some(wire_text("."));
    }
    let mut prefix = root.clone();
    if !prefix.ends_with_code_point(u32::from('/')) {
        prefix.push_str("/");
    }
    path.code_points()
        .collect::<Vec<_>>()
        .strip_prefix(prefix.code_points().collect::<Vec<_>>().as_slice())
        .map(|rest| WireText::from_code_points(rest.to_vec()))
}

fn resolve_lines(matches: &Matches, runtime: &Runtime) -> Result<Vec<WireText>, Failure> {
    use arg::resolve as option;
    let blank = |value: &Record| {
        CampaignField::Open(value)
            .text_points()
            .is_some_and(|text| text.strip().is_empty())
    };
    let pinned_by = text_value(matches, option::PINNED_BY);
    if blank(&pinned_by) {
        return Err(preset_error(wire_text(
            "--pinned-by 는 사람 발화의 전사다 — 빈 값은 귀속이 아니다",
        )));
    }
    let approved_by = text_value(matches, option::APPROVED_BY);
    if blank(&approved_by) {
        return Err(preset_error(wire_text(
            "--approved-by 는 사람 발화의 전사다 — 빈 값은 승인이 아니다",
        )));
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
) -> Result<Vec<WireText>, Failure> {
    use arg::resolve as option;
    let mut output_record = resolution.block.clone().into_record();
    let relative = relative_to(&loaded.path, runtime.repo_root.get()?);
    let shown_path = relative.unwrap_or_else(|| loaded.path.clone());
    output_record.set_record("preset_path", JsonRecord::from_text(shown_path.clone()));
    let bound = loaded.bindings[FULL_BENCH]
        .as_str()
        .expect("validated binding");
    output_record.set_record(
        "binding",
        JsonRecord::from_text(cat!(
            FULL_BENCH,
            " → config/",
            bound,
            "/ (",
            BINDINGS_REL,
            ")"
        )),
    );
    let record_out = crate::pyfs::normalize(
        &matches
            .value(option::RECORD_OUT)
            .cloned()
            .unwrap_or_default(),
    );
    pyfs::mkdir_parents_exist_ok(&pyfs::parent(&record_out))?;
    let mut text = crate::json_stream::render_indented(&output_record.into_open(), 2)?;
    text.push_str("\n");
    pyfs::write_text(&record_out, &text)?;
    let mut lines = Vec::new();
    for spec in &KNOB_SPECS {
        if let Some(shell_key) = spec.shell_key {
            let value = resolution
                .values
                .field(spec.name)
                .map_or_else(WireText::default, ResolveValue::shell_text);
            lines.push(cat!(shell_key, "\u{1f}", value));
        }
    }
    let repeats_source_text = resolution
        .block
        .field("knobs")
        .and_then(|knobs| knobs.field("repeats"))
        .and_then(|record| record.field("repeats_source"))
        .map_or_else(WireText::default, ResolveValue::display_text);
    let cleaned: Vec<u32> = repeats_source_text
        .code_points()
        .collect::<Vec<_>>()
        .iter()
        .map(|&p| if p == 0x1F { u32::from(' ') } else { p })
        .collect();
    lines.push(cat!(
        "REPEATS_SOURCE\u{1f}",
        WireText::from_code_points(cleaned)
    ));
    lines.push(cat!("REPEAT_KIND\u{1f}", REPEAT_KIND));
    lines.push(cat!("PRESET_PATH\u{1f}", shown_path));
    lines.push(cat!(
        "DATASET_KIND\u{1f}",
        resolution
            .values
            .field("dataset_kind")
            .map_or(wire_text("None"), ResolveValue::display_text)
    ));
    Ok(lines)
}
