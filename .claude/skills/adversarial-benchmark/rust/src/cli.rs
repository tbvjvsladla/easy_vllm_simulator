//! Command line of `sweep_stop`.
//!
//! The legacy surface is the original program's argparse interface (see [`crate::argv`]): `--state PATH|-`,
//! `--now-utc TEXT`, `--self-test`, `-h`. Its usage, help and argument-error text is byte-for-byte the original's,
//! including the logical program name `sweep_stop.py`.
//!
//! Rust-only additions are positional subcommands, which the original rejected, so they cannot collide with any
//! legacy invocation or abbreviation; `native-help` lists them:
//!
//! * `report stopped-by|status-line --stop-json PATH`, `report declared-repeats --state PATH`: replacements
//!   for the `python3 -c` snippets in `broad_search.sh`.
//! * `evaluate-jsonl`: differential-test transport (stdin lines in, one ASCII-safe result line out each).
//!
//! Stream encodings follow the interpreter the original ran on: stdin is UTF-8 with `surrogateescape`, stdout is
//! UTF-8 with `surrogateescape`, stderr is UTF-8 with `backslashreplace`. A `--state` *file* is opened with
//! strict UTF-8, as the original opens it.

use crate::argv::{self, LegacyArgs, Parsed, PROG};
use crate::campaign_record::CampaignRecord;
use crate::evaluate::evaluate_record;
use crate::jsonl::evaluate_lines;
use crate::report;
use crate::selftest::run_self_test;
use crate::stdout::{OutputFailure, StdoutModel, StdoutProfile, EXIT_FLUSH_FAILED};
use crate::terminal;
use crate::utc::parse_utc_field;
use crate::wire_text::{WireText, WireTextExt as _};
use agent_runtime_support::encoding::decode_file_utf8;
use agent_runtime_support::encoding::EncodeError as EncodeFailure;
use agent_runtime_support::json::wire::{self, Text};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;

const NATIVE_HELP: &str = "sweep_stop Rust-only commands (the legacy options are unchanged; see -h):\n  sweep_stop report stopped-by --stop-json PATH\n  sweep_stop report status-line --stop-json PATH\n  sweep_stop report declared-repeats --state PATH\n  sweep_stop evaluate-jsonl            JSON lines on stdin: {id, state, now_utc}\n  sweep_stop native-help               this text\n";
/// Parsing a document nested near CPython's limit (about 10 000 levels) recurses deeply; give that work room.
const WORKER_STACK_BYTES: usize = 512 * 1024 * 1024;

/// The three standard streams, injectable so the CLI can be exercised in-process. Output to `stdout` goes through
/// the model of the interpreter's buffering ([`crate::stdout`]), which also decides when a failed write is reported.
pub struct Streams<'a> {
    pub stdin: &'a mut dyn Read,
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
    model: StdoutModel,
}

impl<'a> Streams<'a> {
    pub fn new(
        stdin: &'a mut dyn Read,
        stdout: &'a mut dyn Write,
        stderr: &'a mut dyn Write,
        profile: StdoutProfile,
    ) -> Self {
        Streams {
            stdin,
            stdout,
            stderr,
            model: StdoutModel::new(profile),
        }
    }

    /// `print(text)`: the text, then a newline, as two writes. `text` carries no trailing newline of its own.
    pub(crate) fn print_wire(&mut self, text: &Text<'_>) -> Result<(), PrintFailure> {
        let bytes = text.os_bytes().map_err(PrintFailure::Encode)?;
        self.model
            .write(self.stdout, &bytes)
            .map_err(PrintFailure::Write)?;
        self.model
            .write(self.stdout, b"\n")
            .map_err(PrintFailure::Write)
    }

    /// Print UTF-8 text, then a newline, in two writes.
    pub(crate) fn print(&mut self, text: &str) -> Result<(), PrintFailure> {
        self.print_encoded(text.as_bytes())
    }

    /// Print a UTF-8 prefix and a filesystem path, using the path's original bytes.
    pub(crate) fn print_path_line(
        &mut self,
        prefix: &str,
        path: &Path,
    ) -> Result<(), PrintFailure> {
        let mut bytes = prefix.as_bytes().to_vec();
        bytes.extend_from_slice(path.as_os_str().as_encoded_bytes());
        self.print_encoded(&bytes)
    }

    /// Write UTF-8 text with no added newline.
    pub(crate) fn write_plain(&mut self, text: &str) -> Result<(), PrintFailure> {
        self.write_encoded(text.as_bytes())
            .map_err(PrintFailure::Write)
    }

    /// `sys.stdout.write(text)`: one write, no newline added.
    pub(crate) fn write_wire(&mut self, text: &Text<'_>) -> Result<(), PrintFailure> {
        let bytes = text.os_bytes().map_err(PrintFailure::Encode)?;
        self.model
            .write(self.stdout, &bytes)
            .map_err(PrintFailure::Write)
    }

    /// `print(text)` for a text the stream's codec already encoded: the encoded text, then a newline, as two writes.
    pub(crate) fn print_encoded(&mut self, encoded: &[u8]) -> Result<(), PrintFailure> {
        self.model
            .write(self.stdout, encoded)
            .map_err(PrintFailure::Write)?;
        self.model
            .write(self.stdout, b"\n")
            .map_err(PrintFailure::Write)
    }

    /// `sys.stdout.write(text)` for a text the stream's codec already encoded: one write, no newline added.
    pub(crate) fn write_encoded(&mut self, encoded: &[u8]) -> Result<(), OutputFailure> {
        self.model.write(self.stdout, encoded)
    }

    /// One `print` of a text whose last character is the newline `print` would add.
    pub(crate) fn print_json_body(&mut self, text: &Text<'_>) -> Result<(), PrintFailure> {
        let mut points: Vec<_> = text.code_points().collect();
        if points.last() == Some(&u32::from('\n')) {
            points.pop();
        }
        self.print_wire(&Text::from_code_points(points))
    }

    /// Print each line of a UTF-8 transcript.
    pub(crate) fn print_lines(&mut self, text: &str) -> Result<(), PrintFailure> {
        for line in text.split_terminator('\n') {
            self.print(line)?;
        }
        Ok(())
    }

    /// `parser.print_help()`: a single write that `argparse` does not let fail the program (it ignores an
    /// `OSError` there), and that goes to stderr when `sys.stdout` is `None`.
    pub(crate) fn print_help(&mut self, text: &str) {
        if self.model.is_absent() {
            write_stderr(self, text);
            return;
        }
        let _ = self.model.write(self.stdout, text.as_bytes());
    }

    /// What a line-buffered `sys.stdout` does after each `print`: when descriptor 1 is a terminal the text goes out
    /// at once (a file or pipe keeps its block buffer until exit, so inherited child output can come first).
    pub(crate) fn flush_if_terminal(&mut self) -> Result<(), PrintFailure> {
        if rustix::termios::isatty(std::io::stdout()) {
            return self.model.flush(self.stdout).map_err(PrintFailure::Write);
        }
        Ok(())
    }

    /// `sys.stdout.flush()`: the text layer's and the buffered layer's pending bytes go out now.
    pub(crate) fn flush_stdout(&mut self) -> Result<(), PrintFailure> {
        self.model.flush(self.stdout).map_err(PrintFailure::Write)
    }

    /// Interpreter exit: flush what is still buffered. A failure replaces the status with 120, as CPython does.
    pub(crate) fn finish(&mut self, status: i32) -> i32 {
        self.finish_with_codec(status, "utf-8")
    }

    /// [`Streams::finish`] for a stdout whose codec is not UTF-8: the notice names the codec the text layer really has
    /// (`encoding='ascii'` under `PYTHONIOENCODING=ascii`).
    pub(crate) fn finish_with_codec(&mut self, status: i32, codec: &str) -> i32 {
        match self.model.flush(self.stdout) {
            Ok(()) => status,
            Err(failure) => {
                let text = format!(
                    "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' encoding='{codec}'>\n{failure}\n"
                );
                write_stderr(self, &text);
                EXIT_FLUSH_FAILED
            }
        }
    }

    /// Descriptor 1 is not open: `sys.stdout` is `None`.
    pub(crate) fn stdout_is_absent(&self) -> bool {
        self.model.is_absent()
    }

    /// What the interpreter does before it prints the traceback of an UNHANDLED exception (`PyErr_PrintEx` flushes `sys.stdout` and `sys.stderr` first):
    /// the pending stdout bytes are written, and a failure of that flush is discarded (what stays in the buffer fails again at exit).
    pub(crate) fn flush_before_traceback(&mut self) {
        let _ = self.model.flush(self.stdout);
    }
}

/// Why a `print` did not complete.
pub(crate) enum PrintFailure {
    /// A lone surrogate cannot be encoded: `UnicodeEncodeError`, nothing was written.
    Encode(EncodeFailure),
    /// The operating system refused the write that the `print` triggered.
    Write(OutputFailure),
}

impl PrintFailure {
    /// The final traceback line, `Class: message`.
    pub(crate) fn line(&self) -> String {
        match self {
            PrintFailure::Encode(failure) => format!("UnicodeEncodeError: {failure}"),
            PrintFailure::Write(failure) => failure.to_string(),
        }
    }
}

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let status = dispatch(args, io);
    io.finish(status)
}

fn dispatch(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let first = args.first().and_then(|arg| arg.to_str());
    match (first, args.len()) {
        (Some("report"), _) => run_report(&args[1..], io),
        (Some("evaluate-jsonl"), 1) => run_jsonl(io),
        (Some("native-help"), 1) => match io.print_lines(NATIVE_HELP) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure, ""),
        },
        _ => run_legacy(args, io),
    }
}

/// Runs `work` on a thread with a large stack, falling back to the current thread if none can be created.
pub fn on_large_stack<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    let slot = Mutex::new(Some(work));
    let take = || {
        slot.lock()
            .expect("work slot")
            .take()
            .expect("work runs once")
    };
    std::thread::scope(|scope| {
        match std::thread::Builder::new()
            .stack_size(WORKER_STACK_BYTES)
            .spawn_scoped(scope, || take()())
        {
            Ok(handle) => handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(_) => take()(),
        }
    })
}

// ── output ──────────────────────────────────────────────────────────────────────

pub(crate) fn write_stderr(io: &mut Streams<'_>, text: &str) {
    let _ = io.stderr.write_all(text.as_bytes());
}

pub(crate) fn write_stderr_wire(io: &mut Streams<'_>, text: &Text<'_>) {
    write_stderr(io, &text.to_string());
}

/// An `OSError` message: `[Errno N] <strerror>: '<path>'`.
pub(crate) fn os_error_text(error: &std::io::Error, path: &Text<'_>) -> String {
    os_error_text_for_repr(error, &path.repr())
}

pub(crate) fn os_error_text_for_repr(error: &std::io::Error, path_repr: &str) -> String {
    let detail = error.to_string();
    let message = detail.split(" (os error").next().unwrap_or(&detail);
    match error.raw_os_error() {
        Some(errno) => format!("[Errno {errno}] {message}: {path_repr}"),
        None => format!("{message}: {path_repr}"),
    }
}

/// The traceback an uncaught exception ends the program with. Source-language frames are not reproduced; the
/// compatibility contract compares the text before it and the final `Class: message` line.
pub(crate) const TRACEBACK_HEADER: &str =
    "Traceback (most recent call last):\n  (native: Python stack frames are not reproduced)\n";

/// The program dies on a failed `print`: `stderr_so_far` (warnings already written), the traceback, status 1.
pub(crate) fn print_failed(
    io: &mut Streams<'_>,
    failure: &PrintFailure,
    stderr_so_far: &str,
) -> i32 {
    let text = format!("{stderr_so_far}{TRACEBACK_HEADER}{}\n", failure.line());
    write_stderr(io, &text);
    1
}

/// The program dies on an uncaught exception: `stderr_so_far`, the traceback marker, `Class: message`, status 1.
pub(crate) fn raise(
    io: &mut Streams<'_>,
    stderr_so_far: &str,
    error: &agent_runtime_support::decimal::NumberError,
) -> i32 {
    let text = format!("{stderr_so_far}{TRACEBACK_HEADER}{error}\n");
    write_stderr(io, &text);
    1
}

/// Read a file without decoding its filesystem path.
pub(crate) fn read_path(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| os_path_error(&error, path))
}

pub(crate) fn os_path_error(error: &std::io::Error, path: &Path) -> String {
    os_error_text_for_repr(error, &path_repr(path))
}

pub(crate) fn path_repr(path: &Path) -> String {
    let bytes = path.as_os_str().as_encoded_bytes();
    agent_runtime_support::repr_text::exact::repr_code_points(
        agent_runtime_support::encoding::surrogateescaped(bytes),
        bytes.len(),
    )
}

/// Display a path in a diagnostic, escaping any bytes outside UTF-8.
pub(crate) fn path_display(path: &Path) -> String {
    use std::fmt::Write;
    let bytes = path.as_os_str().as_encoded_bytes();
    let mut shown = String::new();
    for point in agent_runtime_support::encoding::surrogateescaped(bytes) {
        if let Some(character) = char::from_u32(point) {
            shown.push(character);
        } else {
            let _ = write!(shown, "\\u{point:04x}");
        }
    }
    shown
}

// ── legacy interface ─────────────────────────────────────────────────────────────

/// What the heavy part of a run hands back to the thread that owns the streams.
struct Finished {
    exit_code: i32,
    stdout: Option<WireText>,
    stderr: String,
}

impl Finished {
    fn failure(exit_code: i32, stderr: String) -> Self {
        Finished {
            exit_code,
            stdout: None,
            stderr,
        }
    }
}

fn run_legacy(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let LegacyArgs {
        state,
        now_utc,
        self_test,
    } = match argv::parse(args) {
        Parsed::Run(parsed) => parsed,
        Parsed::Help => {
            io.print_help(argv::help(terminal::columns()));
            return 0;
        }
        Parsed::Error(message) => {
            let mut text = format!("{}{PROG}: error: ", argv::usage(terminal::columns()));
            text.push_str(&message);
            text.push_str("\n");
            write_stderr(io, &text);
            return 2;
        }
    };
    if self_test {
        let report = run_self_test();
        if let Err(failure) = io.print_lines(&report.stdout) {
            return print_failed(io, &failure, "");
        }
        write_stderr(io, &report.stderr);
        return report.exit_code;
    }
    let (Some(state), Some(now_utc)) = (
        state.filter(|path| !path.as_os_str().is_empty()),
        now_utc.filter(|s| !s.is_empty()),
    ) else {
        write_stderr(
            io,
            "[sweep_stop] ERROR --state 와 --now-utc 는 필수다(--self-test 제외)\n",
        );
        return 2;
    };

    let from_stdin = state.as_os_str() == "-";
    let raw = if from_stdin {
        let mut bytes = Vec::new();
        io.stdin
            .read_to_end(&mut bytes)
            .map(|_| bytes)
            .map_err(|error| error.to_string())
    } else {
        read_path(&state)
    };
    let bytes = match raw {
        Ok(bytes) => bytes,
        Err(message) => {
            write_stderr(
                io,
                &format!("[sweep_stop] ERROR 상태를 읽을 수 없다: {message}\n"),
            );
            return 2;
        }
    };

    let finished = on_large_stack(move || judge(&bytes, from_stdin, now_utc));
    if let Some(output) = &finished.stdout {
        if let Err(failure) = io.print_json_body(output) {
            return print_failed(io, &failure, &finished.stderr);
        }
    }
    write_stderr(io, &finished.stderr);
    finished.exit_code
}

/// Decodes and parses the state, evaluates it and renders the verdict; all of the original's `main` after the
/// argument checks. Runs on the large-stack thread because the parsed state may be deeply nested.
fn judge(bytes: &[u8], from_stdin: bool, now_utc: String) -> Finished {
    let state = if from_stdin {
        CampaignRecord::parse_stdin(bytes)
    } else {
        CampaignRecord::parse_file(bytes)
    };
    let state = match state {
        Ok(state) => state,
        Err(error @ wire::Error::TooDeep { .. }) => {
            return Finished::failure(1, format!("{error}\n"))
        }
        Err(error) => {
            return Finished::failure(
                2,
                format!("[sweep_stop] ERROR 상태를 읽을 수 없다: {error}\n"),
            );
        }
    };
    let verdict = parse_utc_field(
        CampaignRecord::Native(agent_runtime_support::serde_json::Value::String(now_utc)).value(),
        "--now-utc",
    )
    .and_then(|now| evaluate_record(state.value(), &now));
    match verdict {
        Ok(evaluation) => match evaluation.to_record().dumps_cli_pretty() {
            Ok(mut json) => {
                json.push_str("\n");
                Finished {
                    exit_code: evaluation.exit_code(),
                    stdout: Some(json),
                    stderr: String::new(),
                }
            }
            Err(error) => Finished::failure(
                1,
                format!("{}\n", crate::campaign_record::encode_error_text(error)),
            ),
        },
        Err(error) if error.is_declaration_error() => {
            Finished::failure(2, format!("[sweep_stop] ERROR {error}\n"))
        }
        Err(error) => Finished::failure(1, format!("{}: {error}\n", error.python_type())),
    }
}

// ── Rust-only subcommands ────────────────────────────────────────────────────────

fn run_report(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let usage = "usage: sweep_stop report (stopped-by|status-line) --stop-json PATH | report declared-repeats --state PATH\n";
    let [kind, flag, path] = args else {
        write_stderr(io, usage);
        return 2;
    };
    let (Some(kind), Some(flag)) = (kind.to_str(), flag.to_str()) else {
        write_stderr(io, "report operation and option must be valid UTF-8\n");
        return 2;
    };
    let path = Path::new(path);
    let line = match (kind, flag) {
        ("stopped-by", "--stop-json") => on_large_stack(|| report::stopped_by_line(path)),
        ("status-line", "--stop-json") => on_large_stack(|| report::status_line(path)),
        ("declared-repeats", "--state") => on_large_stack(|| report::declared_repeats_line(path)),
        _ => {
            write_stderr(io, usage);
            return 2;
        }
    };
    match line {
        Ok(line) => match io.print_encoded(line.as_bytes()) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure, ""),
        },
        Err(error) => {
            write_stderr(io, &format!("[sweep_stop] ERROR report {kind}: {error}\n"));
            1
        }
    }
}

fn run_jsonl(io: &mut Streams<'_>) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(io, &format!("[sweep_stop] ERROR stdin: {error}\n"));
        return 2;
    }
    // The transport is deliberately strict UTF-8 in and ASCII out; it is not the legacy stream behaviour.
    let text = match decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(io, &format!("[sweep_stop] ERROR stdin: {error}\n"));
            return 2;
        }
    };
    let output = on_large_stack(|| evaluate_lines(&text));
    match io.print_lines(&output) {
        Ok(()) => 0,
        Err(failure) => print_failed(io, &failure, ""),
    }
}
