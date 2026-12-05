//! The command line of `escalation_predicate.py` (its `main` and `_self_test`).
//!
//! `escalation_predicate --symptom KIND... [--events PATH]... [--started-utc T --ended-utc T] [--tolerance-s N] [--json]` judges predicate
//! one; `--self-test` runs the nine checks. Exit status 0 = predicate one holds, 1 = it does not (or an exception nothing handles), 2 =
//! argument error. The order is the original's: parse, self-test, the events-need-an-interval guard, load the classifier, read the
//! event files (a file that cannot be opened is a warning and the run goes on; a file that is not UTF-8 is an uncaught exception), then
//! `_utc(start)`, `_utc(end)`, the kill-window call and the judgment (which loads the classifier again), then the report. The classifier
//! is the existing Rust owner reached through its launcher ([`crate::escalation_bridge`]); no Python runs.
//!
//! Standard error and output follow the stdio rules of the memory owner: a `print(file=sys.stderr)` falls back to standard output when
//! standard error was closed at start (and a write failure stops the run), the parser's own writes and the uncaught report do not.

use crate::cli::{emit, Run};
use crate::cliparse::{
    format_usage, parse as parse_arguments, terminal_width, Kind, Opt, Outcome, Spec, Value,
};
use crate::error::{Error, ErrorKind};
use crate::escalation::{
    judge, judge_names, judge_record, Dependency, Judgment, Raised, Vocabulary,
};
use crate::escalation_bridge::Bridge;
use crate::memory::open_text_file;
use crate::memory_cli::{print_to_stream, split_usage, write_real_stderr};
use crate::memory_system::{startup_stdio, StdioAtStart};
use crate::model_cli::Streams;
use crate::model_files::decode_file_text;
use crate::operation_record::{self, string, Members, ObjectFields};
use crate::operation_record::{text as record_text, Layout};
use crate::pyexpr::Res;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use num_bigint::BigInt;
use std::io::Read;

/// The places the command line writes, and the classifier it reaches.
pub trait CliHost: Dependency {
    /// `print(text, file=sys.stderr)`: the text ends with its newline.
    fn print_stderr(&mut self, text: &Text<'static>) -> Res<()>;
    /// `sys.stderr.write(text)` of a transport record's own standard error.
    fn write_stderr(&mut self, text: &Text<'static>) -> Res<()>;
    /// `sys.stdout.write(text)`.
    fn write_stdout(&mut self, text: &Text<'static>);
    /// `print(text)`: the text and then its newline, as two writes.
    fn print_stdout(&mut self, text: &Text<'static>) {
        self.write_stdout(text);
        self.write_stdout(&Text::from("\n"));
    }
    /// `argparse.error()`: usage to `sys.stderr` (to `sys.stdout` when that is `None`), then the message to `sys.stderr`
    /// (dropped when `None`); write failures are suppressed.
    fn parser_error(&mut self, usage: &Text<'static>, message: &Text<'static>);
    /// `print_help()`: standard output, else standard error, else nowhere; failures suppressed.
    fn parser_help(&mut self, help: &Text<'static>);
    /// The interpreter's report of an exception nothing handled: standard error only, a failure to write it ignored.
    fn write_uncaught(&mut self, text: &Text<'static>);
}

fn opt(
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

/// The parser of the original `main`.
pub fn spec() -> Spec {
    Spec {
        prog: "escalation_predicate.sh",
        description: "escalation 술어 ① 판정 (§5.5 · plan_26091108 R7)",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help, None),
            opt(
                &["--symptom"],
                "symptom",
                Kind::TextAppend,
                Some("관측된 증상 kind (반복 가능)"),
            ),
            opt(
                &["--events"],
                "events",
                Kind::TextAppend,
                Some("노드 블랙박스 events jsonl"),
            ),
            opt(&["--started-utc"], "started_utc", Kind::Text, None),
            opt(&["--ended-utc"], "ended_utc", Kind::Text, None),
            opt(&["--tolerance-s"], "tolerance_s", Kind::Int, None),
            opt(&["--json"], "json", Kind::Flag, None),
            opt(&["--self-test"], "self_test", Kind::Flag, None),
        ],
        group_required: false,
        positional: None,
    }
}

fn texts(
    values: &std::collections::BTreeMap<&'static str, Value>,
    dest: &str,
) -> Vec<Text<'static>> {
    match values.get(dest) {
        Some(Value::Texts(list)) => list
            .iter()
            .map(|arg| crate::cliparse::argument_text(arg))
            .collect(),
        _ => Vec::new(),
    }
}

fn text(values: &std::collections::BTreeMap<&'static str, Value>, dest: &str) -> Text<'static> {
    match values.get(dest) {
        Some(Value::Text(text)) => crate::cliparse::argument_text(text),
        _ => Text::default(),
    }
}

/// `open(path, encoding="utf-8").readlines()`: strict UTF-8, universal newlines, each line with its newline.
fn read_lines(path: &Text<'static>) -> Result<Vec<Text<'static>>, Raised> {
    let mut file = crate::model_files::os_path(path)
        .and_then(|path| open_text_file(&path))
        .map_err(Raised::from)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| Raised::from(crate::model_files::os_failure(&error, None)))?;
    let text = decode_file_text(&bytes).map_err(|error| Raised::from(error))?;
    Ok(text
        .split_inclusive('\n')
        .map(|line| line.to_owned().into())
        .collect())
}

/// What the dependency wrote to standard error is written to it as it came.
fn forward_stderr(host: &mut dyn CliHost) -> Result<(), Raised> {
    for piece in host.take_stderr() {
        host.write_stderr(&piece)?;
    }
    Ok(())
}

fn failure(text: &str) -> Text<'static> {
    Text::from(text.to_string())
}

/// How the program ended without an exception: the exit status, and (for an argument that `argparse` could not convert) the exceptions
/// `argparse` was handling, which a `SystemExit` raised then has as its implicit context.
pub struct Exit {
    pub status: i32,
    pub context: Option<Raised>,
}

/// The `argparse` exceptions behind an `invalid int value` usage error: `ArgumentError` raised for the `ValueError` of `int()`.
fn conversion_context(message: &Text<'static>) -> Option<Raised> {
    let text = message.as_str().map(str::to_owned)?;
    let line = text.trim_end_matches('\n');
    let detail = line.rsplit_once(": error: ")?.1;
    let (_, shown) = detail.split_once(": invalid int value: ")?;
    let conversion = Raised::plain(
        "ValueError",
        &format!("invalid literal for int() with base 10: {shown}"),
    );
    let mut argument = Raised::new("ArgumentError", "argparse", Text::from(detail.to_string()));
    argument.cause = Some(Box::new(conversion));
    argument.via_context = true;
    Some(argument)
}

/// `main()`: how it ends, or the exception it ends with.
pub fn execute(
    host: &mut dyn CliHost,
    vocabulary: &Vocabulary,
    args: &[std::ffi::OsString],
    columns: Option<&str>,
) -> Result<Exit, Raised> {
    execute_with(host, Some(vocabulary), args, columns)
}

fn execute_with(
    host: &mut dyn CliHost,
    vocabulary: Option<&Vocabulary>,
    args: &[std::ffi::OsString],
    columns: Option<&str>,
) -> Result<Exit, Raised> {
    let parser = spec();
    let values = match parse_arguments(&parser, args, columns) {
        Outcome::Values(values) => values,
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            if !stdout.is_empty() {
                host.parser_help(&Text::from(stdout));
            }
            if !stderr.is_empty() {
                let usage =
                    Text::from((format_usage(&parser, terminal_width(columns))).to_string());
                let (usage, message) = split_usage(&usage, &stderr);
                host.parser_error(&usage, &message);
            }
            let context = conversion_context(&stderr);
            return Ok(Exit { status, context });
        }
    };
    let done = |status: i32| Exit {
        status,
        context: None,
    };
    if values.contains_key("self_test") {
        return match vocabulary {
            Some(vocabulary) => self_test(host, vocabulary),
            None => self_test(host, &Vocabulary::canonical()),
        }
        .map(done);
    }
    let symptoms = texts(&values, "symptom");
    let events = texts(&values, "events");
    let (started, ended) = (text(&values, "started_utc"), text(&values, "ended_utc"));
    let tolerance = match values.get("tolerance_s") {
        Some(Value::Int(number)) => number.clone(),
        _ => BigInt::from(0),
    };
    let mut hits = Record::Array(Vec::new());
    let mut scanned = Text::from("none");
    if !events.is_empty() {
        if started.is_empty() || ended.is_empty() {
            host.print_stderr(&failure(
                "[escalation] FAIL: --events 를 쓰려면 --started-utc/--ended-utc 가 필요하다 (구간 없는 대조는 전 이력을 이 셀의 사인으로 읽는다)\n",
            ))?;
            return Ok(done(2));
        }
        host.load()?;
        let mut lines: Vec<Text<'static>> = Vec::new();
        for path in &events {
            host.record_event(
                "event_open",
                vec![("path", Record::String(record_text(&path)))],
            );
            match read_lines(path) {
                Ok(read) => lines.extend(read),
                Err(raised) if raised.kind().is_some_and(crate::model_dyn::is_os_error) => {
                    host.record_event(
                        "event_open_error",
                        vec![
                            ("type", string(raised.class())),
                            ("message", Record::String(record_text(&raised.message))),
                        ],
                    );
                    let mut line = Text::from("[escalation] ⚠ events 읽기 실패 ");
                    line.push_text(path);
                    line.push_str(": ");
                    line.push_text(&raised.message);
                    line.push_str("\n");
                    host.print_stderr(&line)?;
                }
                Err(raised) => return Err(raised),
            }
        }
        let started_wire = host.utc(&started, "--started-utc");
        forward_stderr(host)?;
        let started_wire = started_wire?;
        let ended_wire = host.utc(&ended, "--ended-utc");
        forward_stderr(host)?;
        let ended_wire = ended_wire?;
        let found = host.kill_events(&lines, &started_wire, &ended_wire, &tolerance);
        forward_stderr(host)?;
        hits = found?;
        let mut names = Text::default();
        for (position, path) in events.iter().enumerate() {
            if position > 0 {
                names.push_str(",");
            }
            names.push_text(path);
        }
        scanned = names;
    }
    let json = values.contains_key("json");
    let status = match vocabulary {
        Some(vocabulary) => {
            let symptoms = Record::Array(
                symptoms
                    .iter()
                    .map(|value| Record::String(record_text(value)))
                    .collect(),
            );
            let report = judge_record(host, vocabulary, &symptoms, &hits)?;
            present(host, report, scanned, |value| value, json)?
        }
        None => {
            let report = judge_names(host, symptoms, hits)?;
            present(
                host,
                report,
                scanned,
                |value| Record::String(record_text(&value)),
                json,
            )?
        }
    };
    Ok(done(status))
}

fn present<Symptom>(
    host: &mut dyn CliHost,
    report: Judgment<Symptom>,
    source: Text<'static>,
    encode: impl Fn(Symptom) -> Record,
    json: bool,
) -> Result<i32, Raised> {
    let holds = report.holds();
    if json {
        let shown = operation_record::render(
            &Record::Object(report.into_wire(Record::String(record_text(&source)), encode)),
            false,
            Layout::Pretty(2),
        )
        .map_err(Raised::from)?;
        host.print_stdout(&shown);
    } else {
        host.print_stdout(&Text::from(format!(
            "[escalation] 술어 ① = {}",
            if holds { "충족" } else { "미충족" }
        )));
        for reason in report.reasons {
            let mut line = Text::from("  - ");
            line.push_text(&reason);
            host.print_stdout(&line);
        }
    }
    Ok(i32::from(!holds))
}

// ── the self-test ────────────────────────────────────────────────────────────────────────────────

struct Checks<'a> {
    host: &'a mut dyn CliHost,
    failures: usize,
}

impl Checks<'_> {
    fn check(&mut self, name: &str, passed: bool) {
        let mut line = String::from(if passed { "  [PASS] " } else { "  [FAIL] " });
        line.push_str(name);
        if !passed {
            line.push(' ');
            self.failures += 1;
        }
        self.host.print_stdout(&Text::from(line.to_string()));
    }
}

fn hit(kind: &str, stamp: &str) -> Record {
    let mut row = Members::new();
    row.set("kind", string(kind));
    row.set("ts", string(stamp));
    row.set("mode", string("armed"));
    Record::Object(row)
}

fn names(items: &[&str]) -> Record {
    Record::Array(items.iter().map(|name| string(name)).collect())
}

fn field<'a>(row: &'a Members, key: &str) -> &'a Record {
    row.field(key).expect("the verdict has every field")
}

fn is_false(row: &Members) -> bool {
    matches!(field(row, "predicate_1"), Record::Bool(false))
}

fn is_true(row: &Members) -> bool {
    matches!(field(row, "predicate_1"), Record::Bool(true))
}

fn same_names(value: &Record, expected: &[&str]) -> bool {
    matches!(value, Record::Array(items)
        if items.len() == expected.len()
            && items.iter().zip(expected).all(|(item, name)| matches!(item, Record::String(text) if text.as_str() == Some(*name))))
}

fn self_test(host: &mut dyn CliHost, vocabulary: &Vocabulary) -> Result<i32, Raised> {
    let none = string("none");
    let kill = Record::Array(vec![hit("watchdog_kill_ack", "2026-09-10T05:20:54Z")]);
    let trip_only = Record::Array(vec![hit("watchdog_trip", "2026-09-10T05:20:53Z")]);
    let empty = Record::Array(Vec::new());
    let mut checks = Checks { host, failures: 0 };
    let r = judge(
        checks.host,
        vocabulary,
        &names(&["watchdog_kill_ack"]),
        &kill,
        &none,
    )?;
    checks.check(
        "E1 호스트 사인 단독은 ① 을 만들지 못한다",
        is_false(&r) && same_names(field(&r, "host_plane_ignored"), &["watchdog_kill_ack"]),
    );
    let r = judge(
        checks.host,
        vocabulary,
        &names(&["serve_init_immediate_death"]),
        &kill,
        &none,
    )?;
    checks.check(
        "E2 사살이 관측되면 '즉사' 는 반증된다",
        is_false(&r)
            && same_names(
                field(&r, "model_plane_refuted"),
                &["serve_init_immediate_death"],
            ),
    );
    let r = judge(
        checks.host,
        vocabulary,
        &names(&["serve_init_immediate_death"]),
        &empty,
        &none,
    )?;
    checks.check(
        "E3 사살이 없으면 '즉사' 는 ① 을 만든다(과잉차단 ✗)",
        is_true(&r),
    );
    let r = judge(
        checks.host,
        vocabulary,
        &names(&["serve_init_immediate_death"]),
        &trip_only,
        &none,
    )?;
    checks.check(
        "E4 trip 만으로는 반증하지 않는다(집행된 사살만 반증한다)",
        is_true(&r),
    );
    let r = judge(
        checks.host,
        vocabulary,
        &names(&["config_arch_unsupported"]),
        &kill,
        &none,
    )?;
    checks.check(
        "E5 사살이 있어도 arch 미지원은 독립으로 ① 을 만든다",
        is_true(&r),
    );
    let r = judge(
        checks.host,
        vocabulary,
        &names(&["fused_moe_fp8_config_absent"]),
        &empty,
        &none,
    )?;
    checks.check(
        "E6 닫힌 목록 밖 증상은 조용히 통과하지 않는다",
        is_false(&r)
            && same_names(
                field(&r, "unknown_symptoms"),
                &["fused_moe_fp8_config_absent"],
            ),
    );
    let r = judge(checks.host, vocabulary, &empty, &empty, &none)?;
    checks.check("E7 증상 부재는 미충족이다(부재 ≠ 충족)", is_false(&r));
    let r = judge(
        checks.host,
        vocabulary,
        &names(&["config_arch_unsupported", "watchdog_kill_ack"]),
        &kill,
        &none,
    )?;
    checks.check(
        "E8 호스트 사인이 섞여도 모델 평면 증상이 서면 ① 은 선다",
        is_true(&r) && same_names(field(&r, "host_plane_ignored"), &["watchdog_kill_ack"]),
    );
    // The negative control: a host sign put into the model list must still not make predicate one.
    let mut injected = vocabulary.clone();
    injected
        .model
        .set("watchdog_kill_ack", string("(음성대조 주입)"));
    let r = judge(
        checks.host,
        &injected,
        &names(&["watchdog_kill_ack"]),
        &kill,
        &none,
    )?;
    checks.check(
        "★E9 음성대조: 호스트 사인을 모델 평면에 넣어도 ① 은 서지 않는다(호스트 우선은 코드다)",
        is_false(&r),
    );
    let flagged = matches!(field(&r, "reasons"), Record::Array(reasons)
        if reasons.iter().any(|reason| matches!(reason, Record::String(text) if text.as_str().is_some_and(|text| text.contains("배선 오류")))));
    checks.check(
        "★E9b 그 겹침을 배선 오류로 지목한다(조용한 통과 ✗)",
        same_names(field(&r, "vocabulary_collisions"), &["watchdog_kill_ack"]) && flagged,
    );
    let verdict = if checks.failures == 0 {
        String::from("PASS")
    } else {
        format!("FAIL ({})", checks.failures)
    };
    checks
        .host
        .print_stdout(&Text::from(format!("[escalation_predicate] {verdict}")));
    Ok(i32::from(checks.failures != 0))
}

/// `main()` as a process runs it: an exception nothing handles is reported (a `SystemExit` with text prints the text) and ends
/// with status 1.
pub fn run(
    host: &mut dyn CliHost,
    vocabulary: &Vocabulary,
    args: &[std::ffi::OsString],
    columns: Option<&str>,
) -> i32 {
    run_with(host, Some(vocabulary), args, columns)
}

fn run_with(
    host: &mut dyn CliHost,
    vocabulary: Option<&Vocabulary>,
    args: &[std::ffi::OsString],
    columns: Option<&str>,
) -> i32 {
    match execute_with(host, vocabulary, args, columns) {
        Ok(exit) => exit.status,
        Err(raised) => {
            let report = if raised.exit_status().is_some() {
                let mut text = raised.message.clone();
                text.push_str("\n");
                text
            } else {
                raised.report()
            };
            host.write_uncaught(&report);
            1
        }
    }
}

// ── the production host ──────────────────────────────────────────────────────────────────────────

/// The program's own host: standard error live, standard output kept for the end.
pub struct ProcessHost {
    bridge: Bridge,
    streams: Streams,
    start: StdioAtStart,
}

impl ProcessHost {
    pub fn new(bridge: Bridge) -> ProcessHost {
        ProcessHost {
            bridge,
            streams: Streams::default(),
            start: startup_stdio(),
        }
    }
}

impl Dependency for ProcessHost {
    fn load(&mut self) -> Result<crate::escalation::Loaded, Raised> {
        self.bridge.load()
    }

    fn utc(&mut self, value: &Text<'static>, field: &str) -> Result<Record, Raised> {
        self.bridge.utc(value, field)
    }

    fn kill_events(
        &mut self,
        lines: &[Text<'static>],
        started: &Record,
        ended: &Record,
        tolerance_s: &BigInt,
    ) -> Result<Record, Raised> {
        self.bridge.kill_events(lines, started, ended, tolerance_s)
    }

    fn take_stderr(&mut self) -> Vec<Text<'static>> {
        self.bridge.take_stderr()
    }
}

impl CliHost for ProcessHost {
    fn print_stderr(&mut self, text: &Text<'static>) -> Res<()> {
        if self.start.stderr_open {
            write_real_stderr(text)
        } else {
            if self.start.stdout_open {
                print_to_stream(&mut self.streams, text);
            }
            Ok(())
        }
    }

    fn write_stderr(&mut self, text: &Text<'static>) -> Res<()> {
        if self.start.stderr_open {
            write_real_stderr(text)
        } else {
            Err(Error::new(
                ErrorKind::Attribute,
                "'NoneType' object has no attribute 'write'",
            ))
        }
    }

    fn write_stdout(&mut self, text: &Text<'static>) {
        self.streams.write(text);
    }

    fn parser_error(&mut self, usage: &Text<'static>, message: &Text<'static>) {
        if self.start.stderr_open {
            for text in [usage, message].into_iter().filter(|text| !text.is_empty()) {
                let _ = write_real_stderr(text);
            }
        } else if self.start.stdout_open && !usage.is_empty() {
            self.streams.write(usage);
        }
    }

    fn parser_help(&mut self, help: &Text<'static>) {
        if self.start.stdout_open {
            self.streams.write(help);
        } else if self.start.stderr_open {
            let _ = write_real_stderr(help);
        }
    }

    fn write_uncaught(&mut self, text: &Text<'static>) {
        if self.start.stderr_open {
            let _ = write_real_stderr(text);
        }
    }
}

/// Runs the program against its installed classifier and hands what it printed to standard output; the final exit status (a
/// standard output that cannot be written changes it, as it does in Python).
pub fn run_process(
    skill_root: &std::path::Path,
    args: &[std::ffi::OsString],
    columns: Option<&str>,
) -> i32 {
    let mut host = ProcessHost::new(Bridge::installed(skill_root));
    let status = run_with(&mut host, None, args, columns);
    let run: Run = host.streams.finish(status);
    emit(&run)
}
