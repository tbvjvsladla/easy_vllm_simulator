//! `subprocess.run(cmd, stdout=PIPE, stderr=PIPE, timeout=timeout)` of CPython 3.12 for the `_run` of `cleanup_docker.py`, with the exceptions it raises.
//!
//! The order is the original's: `run` creates the pipes, `Popen._execute_child` normalises the command (`list(args)`: a `str` is one
//! argument, a mapping is its keys; `args[0]` is the executable), tells the audit hook (`process_popen`), converts the executable and every
//! argument as a file-system path (`TypeError`, `ValueError: embedded null byte`), then forks and execs each candidate in turn (the
//! executable itself when it has a `/`, else one per directory of the child's `PATH`); the first error that is not `ENOENT`/`ENOTDIR` (else
//! the last) is the `OSError` named with the original executable. Only then does `communicate(timeout=...)` start: `time + timeout` (a
//! `TypeError` for a timeout that is not a number, raised AFTER the child exists, which `run` then kills and reaps), the `poll` loop that
//! drains both pipes at once in 32 KiB reads, the deadline check after every `poll`, and the wait for the exit with the time left. A
//! timeout kills and reaps the child and is `TimeoutExpired` with the bytes read so far (`None` for a pipe nothing was read from).
//!
//! Standard input is the caller's own (inherited); the environment is the caller's. Not claimed: a closed standard input, signal masks,
//! `ENOEXEC` scripts without an interpreter line, timeouts above about 24 days (the `poll` limit), a descendant that outlives the child
//! and keeps a pipe open (as in Python, only the child is killed and reaped).

use crate::escalation::Raised;
use crate::functional_smoke::Observe;
use crate::model_files::wire_text;
use crate::operation_record::{display, integer, string, text};
use agent_runtime_support::decimal::float_from_int;
use agent_runtime_support::encoding::EncodeError;
use agent_runtime_support::json::wire::{Record, Text};
use std::ffi::OsString;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

extern "C" {
    fn poll(fds: *mut PollFd, count: std::os::raw::c_ulong, timeout: i32) -> i32;
}

const POLLIN: i16 = 0x001;

/// What `subprocess.run` returned.
pub struct Completed {
    pub returncode: i64,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// The bytes a `TimeoutExpired` carries: `(stdout, stderr)`, each `None` when nothing was read from that pipe.
pub type Partial = (Option<Vec<u8>>, Option<Vec<u8>>);

/// What `subprocess.run` raised: the exception, and for `TimeoutExpired` the bytes it carries (both boxed: the failure is a small `Err`).
pub struct RunFailure {
    pub raised: Box<Raised>,
    /// `Some` only for `TimeoutExpired`.
    pub output: Option<Box<Partial>>,
}

fn failure(raised: Raised) -> RunFailure {
    RunFailure {
        raised: Box::new(raised),
        output: None,
    }
}

fn plain(class: &str, message: &str) -> RunFailure {
    failure(Raised::plain(class, message))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn optional_hex(bytes: &Option<Vec<u8>>) -> Record {
    bytes
        .as_ref()
        .map_or(Record::Null, |bytes| string(&hex(bytes)))
}

enum CommandLine<'a> {
    Native(&'a [CommandArg<'a>]),
    External(&'a Record),
}

impl CommandLine<'_> {
    fn display(&self) -> Text<'static> {
        match self {
            Self::Native(args) => Text::from(format!(
                "[{}]",
                args.iter()
                    .map(|arg| arg.repr())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            Self::External(cmd) => display(cmd),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum CommandArg<'a> {
    Utf8(&'a str),
    Text(&'a Text<'static>),
    WireText(&'a Text<'static>),
    NonPath(&'a Record),
}

impl<'a> CommandArg<'a> {
    fn from_external(value: &'a Record) -> Self {
        match value {
            Record::String(text) => Self::WireText(text),
            other => Self::NonPath(other),
        }
    }

    fn encode(self) -> Result<OsString, ArgumentError> {
        match self {
            Self::Utf8(text) => Ok(OsString::from(text)),
            Self::Text(text) => text
                .to_os_bytes()
                .map(std::borrow::Cow::into_owned)
                .map(OsString::from_vec)
                .map_err(ArgumentError::Encoding),
            Self::WireText(text) => wire_text(text)
                .to_os_bytes()
                .map(std::borrow::Cow::into_owned)
                .map(OsString::from_vec)
                .map_err(ArgumentError::Encoding),
            Self::NonPath(value) => Err(ArgumentError::Type(value.type_name())),
        }
    }

    fn repr(self) -> String {
        match self {
            Self::Utf8(text) => Text::from(text.to_string()).repr(),
            Self::Text(text) => text.repr(),
            Self::WireText(text) => wire_text(text).repr(),
            Self::NonPath(value) => value.repr(),
        }
    }

    fn trace(self) -> Record {
        match self {
            Self::Utf8(text) => string(text),
            Self::Text(value) => Record::String(text(value)),
            Self::WireText(value) => Record::String(value.clone()),
            Self::NonPath(value) => value.clone(),
        }
    }

    fn display(self) -> Text<'static> {
        match self {
            Self::Utf8(text) => Text::from(text.to_string()),
            Self::Text(text) => text.clone(),
            Self::WireText(text) => wire_text(text),
            Self::NonPath(value) => display(value),
        }
    }
}

enum ArgumentError {
    Type(&'static str),
    Encoding(EncodeError),
    EmbeddedNull,
}

impl From<ArgumentError> for RunFailure {
    fn from(error: ArgumentError) -> Self {
        match error {
            ArgumentError::Type(type_name) => plain(
                "TypeError",
                &format!("expected str, bytes or os.PathLike object, not {type_name}"),
            ),
            ArgumentError::Encoding(error) => plain("UnicodeEncodeError", &error.to_string()),
            ArgumentError::EmbeddedNull => plain("ValueError", "embedded null byte"),
        }
    }
}

fn trace_args(args: &[CommandArg<'_>]) -> Record {
    Record::Array(args.iter().map(|arg| arg.trace()).collect())
}

enum Timeout<'a> {
    Seconds(u64),
    External(&'a Record),
}

impl Timeout<'_> {
    fn display(&self) -> Text<'static> {
        match self {
            Self::Seconds(seconds) => Text::from(seconds.to_string()),
            Self::External(timeout) => display(timeout),
        }
    }
}

/// `list(args)` of `_execute_child`.
fn normalise(cmd: &Record) -> Result<Vec<Record>, RunFailure> {
    match cmd {
        Record::String(_) => Ok(vec![cmd.clone()]),
        Record::Array(items) => Ok(items.clone()),
        Record::Object(map) => Ok(map
            .iter()
            .map(|(key, _)| Record::String(key.clone()))
            .collect()),
        other => Err(plain(
            "TypeError",
            &format!("'{}' object is not iterable", other.type_name()),
        )),
    }
}

/// `os.get_exec_path()` joined with the executable: one candidate per directory of `PATH` (`os.defpath` when it is not set).
fn candidates(executable: &[u8]) -> Vec<Vec<u8>> {
    if executable.contains(&b'/') {
        return vec![executable.to_vec()];
    }
    let path = std::env::var_os("PATH")
        .map(|value| value.as_bytes().to_vec())
        .unwrap_or_else(|| b"/bin:/usr/bin".to_vec());
    path.split(|&byte| byte == b':')
        .map(|directory| {
            let mut joined = directory.to_vec();
            if !joined.is_empty() && !joined.ends_with(b"/") {
                joined.push(b'/');
            }
            joined.extend_from_slice(executable);
            joined
        })
        .collect()
}

/// The `fork_exec` attempts: the child is created by the first candidate that executes; otherwise the `errno` Python reports.
fn spawn(candidates: &[Vec<u8>], arguments: &[OsString]) -> Result<Child, i32> {
    let (mut saved, mut last) = (0, 0);
    for candidate in candidates {
        let mut program = candidate.clone();
        if !program.contains(&b'/') {
            let mut relative = b"./".to_vec();
            relative.extend_from_slice(&program);
            program = relative;
        }
        let mut command = Command::new(std::ffi::OsStr::from_bytes(&program));
        command
            .arg0(&arguments[0])
            .args(&arguments[1..])
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match command.spawn() {
            Ok(child) => return Ok(child),
            Err(error) => {
                let errno = error.raw_os_error().unwrap_or(0);
                last = errno;
                if errno != 2 && errno != 20 && saved == 0 {
                    saved = errno;
                }
            }
        }
    }
    Err(if saved != 0 { saved } else { last })
}

/// A pipe being drained.
struct Pipe<R: Read + AsRawFd> {
    reader: Option<R>,
    chunks: Vec<Vec<u8>>,
}

impl<R: Read + AsRawFd> Pipe<R> {
    fn bytes(&self) -> Option<Vec<u8>> {
        if self.chunks.is_empty() {
            None
        } else {
            Some(self.chunks.concat())
        }
    }
}

fn expired(
    cmd: &CommandLine<'_>,
    timeout: &Text<'_>,
    stdout: Option<Vec<u8>>,
    stderr: Option<Vec<u8>>,
) -> RunFailure {
    let mut message = Text::from("Command '");
    message.push_text(&cmd.display());
    message.push_str("' timed out after ");
    message.push_text(timeout);
    message.push_str(" seconds");
    RunFailure {
        raised: Box::new(Raised::new("TimeoutExpired", "subprocess", message)),
        output: Some(Box::new((stdout, stderr))),
    }
}

/// The timeout as the number `time + timeout` makes of it (`None` is no deadline).
fn deadline_of(timeout: &Timeout<'_>) -> Result<Option<f64>, RunFailure> {
    let timeout = match timeout {
        Timeout::Seconds(seconds) => return Ok(Some(*seconds as f64)),
        Timeout::External(timeout) => timeout,
    };
    match timeout {
        Record::Null => Ok(None),
        Record::Bool(flag) => Ok(Some(f64::from(u8::from(*flag)))),
        Record::Integer(number) => float_from_int(&number.parse().expect("validated integer"))
            .map(Some)
            .map_err(|_| plain("OverflowError", "int too large to convert to float")),
        Record::Float(number) => Ok(Some(*number)),
        other => Err(plain(
            "TypeError",
            &format!(
                "unsupported operand type(s) for +: 'float' and '{}'",
                other.type_name()
            ),
        )),
    }
}

fn io_failure(error: &std::io::Error) -> RunFailure {
    failure(Raised::from(crate::model_files::os_failure(error, None)))
}

/// `subprocess.run` after the child exists: drain, wait, and kill and reap on any failure.
fn communicate(
    mut child: Child,
    cmd: &CommandLine<'_>,
    timeout: &Timeout<'_>,
) -> Result<Completed, RunFailure> {
    let outcome = communicate_inner(&mut child, cmd, timeout);
    if outcome.is_err() {
        // `process.kill()`, then `Popen.__exit__` waits: the child is reaped whatever failed.
        let _ = child.kill();
        let _ = child.wait();
    }
    outcome
}

fn communicate_inner(
    child: &mut Child,
    cmd: &CommandLine<'_>,
    timeout: &Timeout<'_>,
) -> Result<Completed, RunFailure> {
    let deadline = deadline_of(timeout)?;
    let started = Instant::now();
    let mut out = Pipe {
        reader: child.stdout.take(),
        chunks: Vec::new(),
    };
    let mut err = Pipe {
        reader: child.stderr.take(),
        chunks: Vec::new(),
    };
    let remaining =
        |deadline: Option<f64>| deadline.map(|limit| limit - started.elapsed().as_secs_f64());
    while out.reader.is_some() || err.reader.is_some() {
        let left = remaining(deadline);
        if left.is_some_and(|seconds| seconds < 0.0) {
            return Err(expired(cmd, &timeout.display(), out.bytes(), err.bytes()));
        }
        let wait_ms = match left {
            None => -1,
            Some(seconds) if seconds.is_nan() => {
                return Err(plain("ValueError", "cannot convert float NaN to integer"))
            }
            Some(seconds) if seconds.is_infinite() => {
                return Err(plain(
                    "OverflowError",
                    "cannot convert float infinity to integer",
                ))
            }
            Some(seconds) if seconds <= 0.0 => 0,
            Some(seconds) => (seconds * 1e3).ceil().min(f64::from(i32::MAX)) as i32,
        };
        let mut fds: Vec<PollFd> = Vec::new();
        let mut which: Vec<bool> = Vec::new(); // true = stdout
        if let Some(reader) = &out.reader {
            fds.push(PollFd {
                fd: reader.as_raw_fd(),
                events: POLLIN,
                revents: 0,
            });
            which.push(true);
        }
        if let Some(reader) = &err.reader {
            fds.push(PollFd {
                fd: reader.as_raw_fd(),
                events: POLLIN,
                revents: 0,
            });
            which.push(false);
        }
        loop {
            // SAFETY: `fds` is a live array of `count` initialised `pollfd` records for descriptors owned by the pipes above.
            let ready = unsafe {
                poll(
                    fds.as_mut_ptr(),
                    fds.len() as std::os::raw::c_ulong,
                    wait_ms,
                )
            };
            if ready >= 0 {
                break;
            }
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(io_failure(&error));
            }
        }
        if let Some(limit) = deadline {
            if started.elapsed().as_secs_f64() > limit {
                return Err(expired(cmd, &timeout.display(), out.bytes(), err.bytes()));
            }
        }
        for (entry, is_out) in fds.iter().zip(&which) {
            if entry.revents == 0 {
                continue;
            }
            let mut buffer = vec![0u8; 32768];
            let read = if *is_out {
                out.reader.as_mut().map(|reader| reader.read(&mut buffer))
            } else {
                err.reader.as_mut().map(|reader| reader.read(&mut buffer))
            };
            let Some(read) = read else { continue };
            let count = match read {
                Ok(count) => count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(io_failure(&error)),
            };
            buffer.truncate(count);
            if *is_out {
                if count == 0 {
                    out.reader = None;
                }
                out.chunks.push(buffer);
            } else {
                if count == 0 {
                    err.reader = None;
                }
                err.chunks.push(buffer);
            }
        }
    }
    // `self.wait(timeout=remaining)`
    let status = match remaining(deadline) {
        None => child.wait().map_err(|error| io_failure(&error))?,
        Some(left) => {
            let mut delay = 0.0005_f64;
            let end = started.elapsed().as_secs_f64() + left;
            loop {
                if let Some(status) = child.try_wait().map_err(|error| io_failure(&error))? {
                    break status;
                }
                let now_left = end - started.elapsed().as_secs_f64();
                if now_left <= 0.0 {
                    let shown = agent_runtime_support::repr_text::exact::float_repr(left);
                    return Err(expired(cmd, &Text::from(shown.to_string()), None, None));
                }
                delay = (delay * 2.0).min(now_left).min(0.05);
                std::thread::sleep(Duration::from_secs_f64(delay));
            }
        }
    };
    let returncode = status
        .code()
        .map(i64::from)
        .or_else(|| status.signal().map(|signal| -i64::from(signal)))
        .unwrap_or(0);
    Ok(Completed {
        returncode,
        stdout: out.chunks.concat(),
        stderr: err.chunks.concat(),
    })
}

fn note_popen(observer: &mut dyn Observe, executable: Record, args: Record) {
    observer.record_wire(
        "process_popen",
        vec![
            ("executable", executable),
            ("args", args),
            ("cwd", Record::Null),
            ("env", Record::Null),
        ],
    );
}

fn launch(executable: CommandArg<'_>, arguments: &[OsString]) -> Result<Child, RunFailure> {
    if arguments
        .iter()
        .any(|argument| argument.as_bytes().contains(&0))
    {
        return Err(ArgumentError::EmbeddedNull.into());
    }
    let list = candidates(arguments[0].as_bytes());
    spawn(&list, arguments).map_err(|errno| {
        failure(Raised::from(crate::model_files::os_failure(
            &std::io::Error::from_raw_os_error(errno),
            Some(&executable.display()),
        )))
    })
}

fn start(observer: &mut dyn Observe, cmd: &CommandLine<'_>) -> Result<Child, RunFailure> {
    let empty = || plain("IndexError", "list index out of range");
    match cmd {
        CommandLine::Native(args) => {
            let executable = *args.first().ok_or_else(empty)?;
            if observer.enabled() {
                note_popen(observer, executable.trace(), trace_args(args));
            }
            let arguments = args
                .iter()
                .map(|arg| arg.encode())
                .collect::<Result<Vec<_>, _>>()?;
            launch(executable, &arguments)
        }
        CommandLine::External(cmd) => {
            let args = normalise(cmd)?;
            let executable = args.first().ok_or_else(empty)?;
            if observer.enabled() {
                note_popen(observer, executable.clone(), Record::Array(args.clone()));
            }
            let arguments = args
                .iter()
                .map(|arg| CommandArg::from_external(arg).encode())
                .collect::<Result<Vec<_>, _>>()?;
            launch(CommandArg::from_external(executable), &arguments)
        }
    }
}

fn run_command_line(
    observer: &mut dyn Observe,
    cmd: CommandLine<'_>,
    timeout: Timeout<'_>,
) -> Result<Completed, RunFailure> {
    if observer.enabled() {
        let command = match &cmd {
            CommandLine::Native(args) => trace_args(args),
            CommandLine::External(value) => (*value).clone(),
        };
        let limit = match &timeout {
            Timeout::Seconds(seconds) => integer(*seconds),
            Timeout::External(value) => (*value).clone(),
        };
        observer.record_wire(
            "process_run",
            vec![
                ("cmd", command),
                ("timeout", limit),
                ("stdout", string("PIPE")),
                ("stderr", string("PIPE")),
            ],
        );
    }
    let outcome = start(observer, &cmd).and_then(|child| communicate(child, &cmd, &timeout));
    if !observer.enabled() {
        return outcome;
    }
    match &outcome {
        Ok(done) => observer.record_wire(
            "process_return",
            vec![
                ("returncode", integer(done.returncode)),
                ("stdout_hex", string(&hex(&done.stdout))),
                ("stderr_hex", string(&hex(&done.stderr))),
            ],
        ),
        Err(failed) => {
            let mut fields = vec![
                ("type", string(failed.raised.class())),
                ("module", string(&failed.raised.module)),
                ("message", Record::String(text(&failed.raised.message))),
            ];
            if let Some(partial) = &failed.output {
                let (stdout, stderr) = &**partial;
                fields.push(("stdout_hex", optional_hex(stdout)));
                fields.push(("stderr_hex", optional_hex(stderr)));
            }
            observer.record_wire("process_error", fields);
        }
    }
    outcome
}

/// Runs an external command request, retaining its argument and timeout forms in the observer and errors.
pub fn run(
    observer: &mut dyn Observe,
    cmd: &Record,
    timeout: &Record,
) -> Result<Completed, RunFailure> {
    let args = match cmd {
        Record::Array(items) => items
            .iter()
            .map(|item| match item {
                Record::String(text) => Some(CommandArg::WireText(text)),
                _ => None,
            })
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    let cmd = args
        .as_deref()
        .map_or(CommandLine::External(cmd), CommandLine::Native);
    let timeout = match timeout {
        Record::Integer(seconds) => seconds
            .parse()
            .map_or(Timeout::External(timeout), Timeout::Seconds),
        _ => Timeout::External(timeout),
    };
    run_command_line(observer, cmd, timeout)
}

pub(crate) fn run_command(
    observer: &mut dyn Observe,
    args: &[CommandArg<'_>],
    timeout_seconds: u64,
) -> (i64, Text<'static>) {
    subprocess_text(run_command_line(
        observer,
        CommandLine::Native(args),
        Timeout::Seconds(timeout_seconds),
    ))
}

/// The `_run` of the original: `(returncode, stdout decoded as UTF-8 with replacement)`, or `(1, str(error))` for any ordinary exception.
pub fn run_text(
    observer: &mut dyn Observe,
    cmd: &Record,
    timeout: &Record,
) -> (i64, Text<'static>) {
    subprocess_text(run(observer, cmd, timeout))
}

fn subprocess_text(result: Result<Completed, RunFailure>) -> (i64, Text<'static>) {
    match result {
        Ok(done) => (
            done.returncode,
            Text::from(String::from_utf8_lossy(&done.stdout).to_string()),
        ),
        Err(failed) => (1, failed.raised.message),
    }
}
