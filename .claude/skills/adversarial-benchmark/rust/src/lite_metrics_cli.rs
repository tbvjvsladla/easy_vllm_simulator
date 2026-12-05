//! Command line of `lite_metrics`: only the original program's argparse interface ([`crate::argv::LITE_METRICS`]):
//! `--raw-json PATH` (required), `--json`, `--judge`, `-h`. Usage, help and argument-error text is byte-for-byte the
//! original's, including the logical program name `lite_metrics.py`. Nothing Rust-only is added here, so an unknown
//! word is the original's `unrecognized arguments` error; the Rust-only surface is the separate `lite_metrics_api`.
//!
//! Failure timing follows the original:
//!
//! * an unreadable or non-JSON raw reading is `[lite_metrics] raw JSON 로드 실패: PATH` on stderr, status 2;
//! * `build` raising `SystemExit(message)` prints the message and ends with status 1; any other exception ends with
//!   a traceback (of which only the final `Class: message` line is reproduced) and status 1;
//! * `--judge` writes the verdict into the raw reading with `open(PATH + ".tmp", "w")`, `json.dump(..., indent=1)` and
//!   `os.replace` — in that order and incrementally, see [`rewrite_raw_reading`] — and prints the table, a blank
//!   line, the verdict line and one line per reason; the status stays 0 whatever the verdict (the caller derives
//!   the exit code from the stored verdict).
use crate::error::ErrorKind;
use std::ffi::OsString;

use crate::argv::{self, lite_args, Outcome, LITE_METRICS};
use crate::campaign_record::CampaignRecord;
use crate::cli::{
    on_large_stack, os_path_error, path_display, path_repr, print_failed, write_stderr, Streams,
    TRACEBACK_HEADER,
};
use crate::guidellm::Failure;
use crate::json_stream::render_indented;
use crate::lite_metrics::{build_reading, judge_measurement};
use crate::pyfs::os_error_kind;
use crate::terminal;
use agent_runtime_support::encoding::EncodeError as EncodeFailure;
use agent_runtime_support::json::wire::{Record, Text};
use std::io::Write;
use std::path::Path;

/// What the heavy part of a run hands back to the thread that owns the streams: the lines `print` is called with,
/// in order, then the stderr text and the status.
enum Output {
    Lines(Vec<String>),
    Json(Text<'static>),
}

struct Finished {
    output: Output,
    stderr: String,
    exit_code: i32,
}

impl Finished {
    fn fail(exit_code: i32, stderr: String) -> Finished {
        Finished {
            output: Output::Lines(Vec::new()),
            stderr,
            exit_code,
        }
    }

    /// The program ends on an uncaught exception, `SystemExit(message)` apart.
    fn raised(failure: &Failure) -> Finished {
        if let Failure::Exit(status) = failure {
            return Finished::fail(*status, String::new());
        }
        if let Failure::ExitReason(reason) = failure {
            let mut text = reason.clone();
            text.push('\n');
            return Finished::fail(1, text);
        }
        Finished::fail(1, format!("{TRACEBACK_HEADER}{}\n", failure.line()))
    }
}

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let status = run_legacy(args, io);
    io.finish(status)
}

fn run_legacy(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let matches = match argv::parse_with(&LITE_METRICS, args) {
        Outcome::Run(matches) => matches,
        Outcome::Help => {
            io.print_help(LITE_METRICS.help(terminal::columns()));
            return 0;
        }
        Outcome::Error(message) => {
            let mut text = format!(
                "{}{}: error: ",
                LITE_METRICS.usage(terminal::columns()),
                LITE_METRICS.prog
            );
            text.push_str(&message);
            text.push_str("\n");
            write_stderr(io, &text);
            return 2;
        }
    };
    let raw_path = matches
        .path(lite_args::RAW_JSON)
        .expect("argparse enforces --raw-json");
    let as_json = matches.flag(lite_args::JSON);
    let judge = matches.flag(lite_args::JUDGE);
    let finished = on_large_stack(move || process(raw_path, as_json, judge));
    let printed = match &finished.output {
        Output::Lines(lines) => lines.iter().try_for_each(|line| io.print(line)),
        Output::Json(text) => io.print_wire(text),
    };
    if let Err(failure) = printed {
        return print_failed(io, &failure, &finished.stderr);
    }
    write_stderr(io, &finished.stderr);
    finished.exit_code
}

fn process(raw_path: &Path, as_json: bool, judge: bool) -> Finished {
    let raw = match CampaignRecord::load_path(raw_path) {
        Ok(Some(raw)) => raw,
        Ok(None) => {
            return Finished::fail(
                2,
                format!(
                    "[lite_metrics] raw JSON 로드 실패: {}\n",
                    path_display(raw_path)
                ),
            );
        }
        Err(failure) => return Finished::raised(&failure),
    };
    let metrics = match build_reading(raw.value()) {
        Ok(metrics) => metrics,
        Err(failure) => return Finished::raised(&failure),
    };
    let ok = |output| Finished {
        output,
        stderr: String::new(),
        exit_code: 0,
    };
    if judge {
        let judgement = match judge_measurement(raw.value(), &metrics) {
            Ok(judgement) => judgement,
            Err(failure) => return Finished::raised(&failure),
        };
        let mut raw = raw.into_open();
        if let (Record::Object(fields), Record::Object(verdict)) = (&mut raw, judgement.to_value())
        {
            for (key, value) in verdict {
                if let Some((_, current)) = fields.iter_mut().find(|(field, _)| field == &key) {
                    *current = value;
                } else {
                    fields.push((key, value));
                }
            }
        }
        if let Err(failure) = rewrite_raw_reading(raw_path, &raw) {
            return Finished::raised(&failure);
        }
        let mut prints = vec![metrics.table.clone(), String::new()];
        prints.push(format!(
            "lite_verdict: {} (exit {})",
            judgement.verdict.label(),
            judgement.verdict.exit_code()
        ));
        prints.extend(
            judgement
                .reasons
                .iter()
                .map(|reason| format!("  - {reason}")),
        );
        return ok(Output::Lines(prints));
    }
    if as_json {
        return match render_indented(&metrics.to_value(), 2) {
            Ok(text) => ok(Output::Json(text)),
            Err(failure) => Finished::raised(&with_class_in_message(failure)),
        };
    }
    ok(Output::Lines(vec![metrics.table]))
}

fn with_class_in_message(failure: Failure) -> Failure {
    let line = failure.line();
    failure.with_diagnostic(line)
}

fn os_failure(error: &std::io::Error, path: &Path) -> Failure {
    Failure::Builtin(os_error_kind(error), os_path_error(error, path))
}

fn is_surrogate(code_point: u32) -> bool {
    (0xD800..=0xDFFF).contains(&code_point)
}

/// Where `json.dump` stops when the document holds a lone surrogate: every string (key or value) is one chunk
/// that `TextIOWrapper.write` encodes whole, so the file keeps everything before the opening quote of the first
/// string that cannot be encoded. Returns that offset and the failure (positions are within the chunk).
pub(crate) fn unencodable_chunk(points: &[u32]) -> Option<(usize, EncodeFailure)> {
    let surrogate = points.iter().position(|&point| is_surrogate(point))?;
    let quote = u32::from('"');
    let backslash = u32::from('\\');
    let chunk_start = (0..surrogate)
        .rev()
        .find(|&index| {
            points[index] == quote
                && points[..index]
                    .iter()
                    .rev()
                    .take_while(|&&point| point == backslash)
                    .count()
                    % 2
                    == 0
        })
        .unwrap_or(0);
    let run = points[surrogate..]
        .iter()
        .take_while(|&&point| is_surrogate(point))
        .count();
    Some((
        chunk_start,
        EncodeFailure {
            start: surrogate - chunk_start,
            end: surrogate - chunk_start + run,
            first: points[surrogate],
        },
    ))
}

/// ```python
/// tmp = args.raw_json + ".tmp"
/// with open(tmp, "w", encoding="utf-8") as f:
///     json.dump(raw, f, ensure_ascii=False, indent=1)
/// os.replace(tmp, args.raw_json)
/// ```
///
/// The file is opened (created or truncated, following a symlink) before anything is encoded; the document is
/// written chunk by chunk, so a string that cannot be encoded leaves the text before it in the temporary file and
/// no replacement happens. `os.replace` moves the temporary name itself (a symlink moves as a symlink).
fn rewrite_raw_reading(raw_path: &Path, raw: &Record) -> Result<(), Failure> {
    let mut temporary = raw_path.as_os_str().to_os_string();
    temporary.push(".tmp");
    let temporary = Path::new(&temporary);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(temporary)
        .map_err(|error| os_failure(&error, temporary))?;
    let text = render_indented(raw, 1).map_err(with_class_in_message)?;
    let points = text.code_points().collect::<Vec<_>>();
    let (writable, encoding_failure) = match unencodable_chunk(&points) {
        Some((chunk_start, failure)) => (&points[..chunk_start], Some(failure)),
        None => (points.as_slice(), None),
    };
    let bytes: String = writable
        .iter()
        .map(|&point| char::from_u32(point).expect("text before the first surrogate is UTF-8"))
        .collect();
    let written = file.write_all(bytes.as_bytes());
    drop(file);
    written.map_err(|error| os_failure(&error, temporary))?;
    if let Some(failure) = encoding_failure {
        return Err(Failure::builtin(
            ErrorKind::UnicodeEncodeError,
            &failure.to_string(),
        ));
    }
    std::fs::rename(temporary, raw_path).map_err(|error| {
        let message = format!(
            "{} -> {}",
            os_path_error(&error, temporary),
            path_repr(raw_path)
        );
        Failure::Builtin(os_error_kind(&error), message)
    })
}
