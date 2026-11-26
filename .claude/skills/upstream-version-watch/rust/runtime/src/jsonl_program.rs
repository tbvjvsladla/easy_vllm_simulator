//! The command line shared by the upstream JSONL and synchronous event programs.
//!
//! `--input-fd FD` only chooses the channel the requests are read from: a readable descriptor the caller passed to this process, above 2;
//! standard input is then left alone. Nothing else selects a file, a program or a provider.

use crate::{api::render, events::read_request};
use agent_runtime_support::failure::Failure;
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::PyValue;
use recipe_runtime::memory_system::{adopt_input_fd, input_fd_option};
use recipe_runtime::stdio::os_failure;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::ExitCode;

const JSONL_USAGE: &str = "evaluate-jsonl [--input-fd FD]";
const EVENT_USAGE: &str =
    "constants | evaluate-jsonl [--input-fd FD] | evaluate-events --input-fd FD";

/// What a program turns the request bytes into: all its response lines, or the failure to render them.
pub type Evaluate = fn(&[u8]) -> Result<Vec<u8>, Failure>;

/// Answers nonblank input lines in order and uses the shared ASCII record format.
pub(crate) fn evaluate_lines(
    input: &[u8],
    answer: &dyn Fn(&PyStr) -> PyValue,
) -> Result<Vec<u8>, Failure> {
    let text = PyStr::from_surrogateescape(input);
    let newline = u32::from('\n');
    let mut out = Vec::new();
    for piece in text.code_points().split(|&point| point == newline) {
        let line = PyStr::from_code_points(piece.to_vec());
        if line.strip().is_empty() {
            continue;
        }
        out.extend_from_slice(render(&answer(&line))?.as_bytes());
        out.push(b'\n');
    }
    Ok(out)
}

fn deliver(program: &str, bytes: &[u8]) -> ExitCode {
    let mut out = std::io::stdout().lock();
    match out.write_all(bytes).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let line = os_failure(&error).line().to_utf8().unwrap_or_default();
            let _ = writeln!(
                std::io::stderr(),
                "{program}: cannot write standard output: {line}"
            );
            ExitCode::from(1)
        }
    }
}

fn usage(program: &str, syntax: &str, problem: &str) -> ExitCode {
    let _ = writeln!(
        std::io::stderr(),
        "{program}: {problem}\nusage: {program} {syntax}"
    );
    ExitCode::from(2)
}

fn failed(program: &str, problem: &str) -> ExitCode {
    let _ = writeln!(std::io::stderr(), "{program}: {problem}");
    ExitCode::from(1)
}

/// Runs `program`'s command line over this process's arguments, standard streams and descriptors.
pub fn run(program: &str, evaluate: Evaluate) -> ExitCode {
    run_channel(program, |bytes| evaluate(&bytes).map_err(failure_line))
}

/// Runs an evaluator whose recursive wire decoder needs a larger stack.
pub fn run_with_stack<E>(program: &str, prepare: impl FnOnce() -> E) -> ExitCode
where
    E: FnOnce(&[u8]) -> Result<Vec<u8>, Failure> + Send + 'static,
{
    run_channel(program, |bytes| {
        let evaluate = prepare();
        std::thread::Builder::new()
            .stack_size(256 * 1024 * 1024)
            .spawn(move || evaluate(&bytes))
            .map_err(|error| error.to_string())?
            .join()
            .map_err(|_| "the evaluation panicked".to_string())?
            .map_err(failure_line)
    })
}

fn failure_line(failure: Failure) -> String {
    failure.line().to_utf8().unwrap_or_default()
}

fn run_channel(
    program: &str,
    evaluate: impl FnOnce(Vec<u8>) -> Result<Vec<u8>, String>,
) -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = arguments.split_first() else {
        return usage(program, JSONL_USAGE, "a command is required");
    };
    if command != "evaluate-jsonl" {
        return usage(program, JSONL_USAGE, "unknown command or arguments");
    }
    evaluate_channel(program, JSONL_USAGE, rest, evaluate)
}

fn evaluate_channel(
    program: &str,
    syntax: &str,
    rest: &[String],
    evaluate: impl FnOnce(Vec<u8>) -> Result<Vec<u8>, String>,
) -> ExitCode {
    let descriptor = match input_fd_option(rest) {
        Ok(descriptor) => descriptor,
        Err(problem) => return usage(program, syntax, &problem),
    };
    let mut bytes = Vec::new();
    let read = match descriptor {
        // SAFETY: `number` was validated by `input_fd_option` (decimal, above 2, so neither standard stream); it is the one
        // descriptor the caller passed as this command's protocol channel (the documented `pass_fds` contract), this is the
        // only adoption in the process, and nothing else wraps it.
        Some(number) => match unsafe { adopt_input_fd(number) } {
            Ok(mut file) => file.read_to_end(&mut bytes),
            Err(problem) => return failed(program, &problem),
        },
        None => std::io::stdin().lock().read_to_end(&mut bytes),
    };
    if let Err(error) = read {
        let line = os_failure(&error).line().to_utf8().unwrap_or_default();
        return failed(program, &format!("cannot read the requests: {line}"));
    }
    match evaluate(bytes) {
        Ok(out) => deliver(program, &out),
        Err(problem) => failed(program, &problem),
    }
}

/// Runs the resolver or layout wire. Event mode owns one inherited descriptor for the request and ACKs.
pub fn run_with_events(
    program: &str,
    constants: impl FnOnce() -> Result<PyValue, String>,
    evaluate: impl FnOnce(&[u8]) -> Result<Vec<u8>, Failure>,
    run_events: impl FnOnce(&PyStr, &mut dyn Write, &mut dyn BufRead) -> Result<(), String>,
) -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = arguments.split_first() else {
        return usage(program, EVENT_USAGE, "a command is required");
    };
    match command.as_str() {
        "constants" if rest.is_empty() => {
            match constants().and_then(|value| render(&value).map_err(failure_line)) {
                Ok(text) => deliver(program, format!("{text}\n").as_bytes()),
                Err(problem) => failed(program, &problem),
            }
        }
        "evaluate-jsonl" => evaluate_channel(program, EVENT_USAGE, rest, |bytes| {
            evaluate(&bytes).map_err(failure_line)
        }),
        "evaluate-events" => {
            let number = match input_fd_option(rest) {
                Ok(Some(number)) => number,
                Ok(None) => {
                    return usage(program, EVENT_USAGE, "evaluate-events needs --input-fd FD")
                }
                Err(problem) => return usage(program, EVENT_USAGE, &problem),
            };
            // SAFETY: the caller transferred this validated protocol descriptor, above 2, for
            // a single adoption by the event command. Standard input remains caller-owned.
            let mut channel = match unsafe { adopt_input_fd(number) } {
                Ok(file) => BufReader::new(file),
                Err(problem) => return failed(program, &problem),
            };
            let request = match read_request(&mut channel) {
                Ok(request) => request,
                Err(problem) => return failed(program, &problem),
            };
            let mut events = std::io::stdout().lock();
            match run_events(&request, &mut events, &mut channel) {
                Ok(()) => ExitCode::SUCCESS,
                Err(problem) => {
                    let _ = writeln!(std::io::stderr(), "{program}: {problem}");
                    ExitCode::from(3)
                }
            }
        }
        _ => usage(program, EVENT_USAGE, "unknown command or arguments"),
    }
}
