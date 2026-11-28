//! The gate session: `recipe_memory_api gate-session`, the one bidirectional service of the RAM gate.
//!
//! A caller that gives `gate` its own `log` callable cannot be served by a request/response line: the callable must run at the
//! moment the gate logs, before the gate takes its next step. The session keeps that order across two pipes (one bound request on
//! standard input, events on standard output, acknowledgements on standard input again):
//!
//! ```text
//! request  {"id": ..., "operation": "preload_ram_gate.gate", "args": [...], "kwargs": {...}, "log": DESCRIPTOR}
//! event    {"event": "log",    "seq": N, "message": TEXT}     the caller's callable receives TEXT
//!          {"event": "stderr", "seq": N, "text": TEXT}        the default log: the caller writes TEXT to its standard error
//! ack      {"ack": N, "action": "continue" | "abort"}         before the gate does anything further
//! final    {"id": ..., "kind": "value" | "exception", ...}    the record of `evaluate-jsonl`, or
//!          {"id": ..., "kind": "aborted", "reason": R, "seq": N}
//! ```
//!
//! `DESCRIPTOR` says what the caller's `log` argument is, since no JSON value can say so: `{"kind": "callable"}`,
//! `{"kind": "default"}` (a falsy `log`: the gate's own stderr line) or `{"kind": "noncallable", "type": NAME}` (a truthy object
//! that is not callable: calling it is `TypeError: 'NAME' object is not callable`, raised when the gate logs, with no event). The
//! `log` slot of `args`/`kwargs` holds any placeholder; it is never read when a descriptor is present, and the argument must be
//! supplied (so Python's binding errors, "multiple values for argument 'log'" among them, stay the gate's). Without a descriptor
//! the slot is plain data and `log` is classified like `evaluate-jsonl` does.
//!
//! Events are numbered from 1 in the order the gate emitted them, one at a time: the next machine operation (memory read, cache
//! drop) happens only after the acknowledgement of the event before it. What a callable returns is ignored and is not part of the
//! protocol; an exception it raises stays with the caller, which answers `abort`. An `abort`, an end of input and an
//! acknowledgement that is not exactly the two members above (or that names another `seq`) all stop the gate at once, with no
//! further machine operation, and the service ends with the `aborted` record (`reason`: `abort`, `eof`, `malformed_ack`, or
//! `write` when the event could not be delivered). The service ends after the final record in every case.

use crate::memory::{gate, gate_for_system, DropSystem, Host, LogChoice, MeminfoSource, Provider};
use crate::memory_api::{resolve, response, Environment, GateCall, Machine};
use crate::operation_record::{self, integer, string, text as record_text, Members, ObjectFields};
use crate::memory_system::System;
use crate::pyexpr::Res;
use agent_runtime_support::text::Failure;
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::json::wire::Record;
use num_bigint::BigInt;
use std::io::{BufRead, Write};

/// The failure class that carries a stop request through the gate; it is never a Python exception.
const ABORTED: &str = "SessionAborted";

fn aborted(reason: &str) -> Failure {
    Failure::new(ABORTED, reason)
}

struct Session<'a, M: Machine> {
    machine: &'a mut M,
    input: &'a mut dyn BufRead,
    output: &'a mut dyn Write,
    sequence: u64,
}

impl<M: Machine> Session<'_, M> {
    /// Sends one event and waits for its acknowledgement.
    fn exchange(&mut self, mut event: Members, field: &str, text: &PyStr) -> Res<()> {
        self.sequence += 1;
        let sequence = self.sequence;
        event.set("seq", integer(sequence));
        event.set(field, Record::String(record_text(text)));
        let line = operation_record::render_line(&Record::Object(event))?;
        if writeln!(self.output, "{line}")
            .and_then(|()| self.output.flush())
            .is_err()
        {
            return Err(aborted("write"));
        }
        let mut reply = Vec::new();
        match self.input.read_until(b'\n', &mut reply) {
            Ok(0) | Err(_) => return Err(aborted("eof")),
            Ok(_) => {}
        }
        match acknowledgement(&PyStr::from_surrogateescape(&reply), sequence) {
            Some(Acknowledgement::Continue) => Ok(()),
            Some(Acknowledgement::Abort) => Err(aborted("abort")),
            None => Err(aborted("malformed_ack")),
        }
    }

    fn event(name: &str) -> Members {
        let mut event = Members::new();
        event.set("event", string(name));
        event
    }
}

enum Acknowledgement {
    Continue,
    Abort,
}

/// Only accepts an acknowledgement for the emitted sequence.
fn acknowledgement(line: &PyStr, sequence: u64) -> Option<Acknowledgement> {
    let Record::Object(members) = operation_record::parse(line).ok()? else {
        return None;
    };
    if members.len() != 2 {
        return None;
    }
    let numbered =
        matches!(members.field("ack"), Some(Record::Integer(number)) if number.parse::<u64>() == Ok(sequence));
    match members.field("action") {
        Some(Record::String(action)) if numbered && action.as_str() == Some("continue") => {
            Some(Acknowledgement::Continue)
        }
        Some(Record::String(action)) if numbered && action.as_str() == Some("abort") => {
            Some(Acknowledgement::Abort)
        }
        _ => None,
    }
}

impl<M: Machine> Provider for Session<'_, M> {
    fn mem_available_mib(&mut self) -> Res<Record> {
        self.machine.mem_available_mib()
    }

    fn try_drop_caches(&mut self) -> Res<bool> {
        self.machine.try_drop_caches()
    }

    fn available_mib(&mut self) -> Res<Option<BigInt>> {
        self.machine.available_mib()
    }
}

impl<M: Machine> Host for Session<'_, M> {
    fn write_stderr(&mut self, text: &PyStr) -> Res<()> {
        self.exchange(Self::event("stderr"), "text", text)
    }

    fn call_log(&mut self, message: &PyStr) -> Res<()> {
        self.exchange(Self::event("log"), "message", message)
    }
}

impl<M: Machine> Environment for Session<'_, M> {
    fn meminfo(&mut self) -> &mut dyn MeminfoSource {
        self.machine
    }

    fn drops(&mut self) -> &mut dyn DropSystem {
        self.machine
    }
}

/// The caller's description of its `log` argument; `None` when the request has none.
fn descriptor(members: &Members) -> Result<Option<LogChoice>, Failure> {
    let refused = || Failure::new("RequestError", "log must be a descriptor object");
    let Some(given) = members.field("log") else {
        return Ok(None);
    };
    let Record::Object(parts) = given else {
        return Err(refused());
    };
    let kind = match parts.field("kind") {
        Some(Record::String(kind)) => kind.as_str().unwrap_or_default(),
        _ => return Err(refused()),
    };
    match (kind, parts.len(), parts.field("type")) {
        ("callable", 1, None) => Ok(Some(LogChoice::Callback)),
        ("default", 1, None) => Ok(Some(LogChoice::Default)),
        ("noncallable", 2, Some(Record::String(name))) => Ok(Some(LogChoice::NotCallable(
            name.as_str().map(str::to_owned).ok_or_else(refused)?,
        ))),
        _ => Err(refused()),
    }
}

fn write_final(output: &mut dyn Write, row: &Record) -> std::io::Result<()> {
    let line = operation_record::render_line(row)
        .map_err(|error| std::io::Error::other(error.line().to_utf8().unwrap_or_default()))?;
    writeln!(output, "{line}")?;
    output.flush()
}

/// Serves one gate session on `input`/`output` against `machine`. An `Err` is a final record that could not be written.
pub fn serve<M: Machine>(
    machine: &mut M,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> std::io::Result<()> {
    serve_with(machine, input, output, gate)
}

/// Serves the installed gate session using the system memory provider.
pub fn serve_system(input: &mut dyn BufRead, output: &mut dyn Write) -> std::io::Result<()> {
    serve_with(&mut System::new(), input, output, gate_for_system)
}

fn serve_with<M: Machine>(
    machine: &mut M,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    run_gate: GateCall,
) -> std::io::Result<()> {
    let mut first = Vec::new();
    let request = match input.read_until(b'\n', &mut first)? {
        0 => Err(response(
            Record::Null,
            Err(Failure::new("RequestError", "no request")),
            &PyStr::default(),
            Vec::new(),
            Members::new(),
        )),
        _ => operation_record::request_with(&PyStr::from_surrogateescape(&first), &["log"]),
    };
    let mut request = match request {
        Ok(request) => request,
        Err(row) => return write_final(output, &row),
    };
    let mut session = Session {
        machine,
        input,
        output,
        sequence: 0,
    };
    let outcome = descriptor(&request.extras).and_then(|log| {
        let function = resolve(&request.operation)?;
        if function.name != "gate" {
            return Err(Failure::new(
                "RequestError",
                "the session serves preload_ram_gate.gate only",
            ));
        }
        function.call_with(
            &mut request.args,
            &mut request.kwargs,
            &mut session,
            log,
            run_gate,
        )
    });
    let sequence = session.sequence;
    let row = match outcome {
        Err(failure) if failure.class == ABORTED => {
            let mut row = Members::new();
            row.set("id", request.id);
            row.set("kind", string("aborted"));
            row.set("reason", Record::String(record_text(&failure.message)));
            row.set("seq", integer(sequence));
            Record::Object(row)
        }
        other => response(request.id, other, &PyStr::default(), request.args, request.kwargs),
    };
    write_final(output, &row)
}
