//! `recipe_escalation_api`: `escalation_predicate.judge` as a JSON-lines service, wire-compatible with the other recipe services, and
//! the loader session for a caller that holds the actual Python loader.
//!
//! * `constants`: this owner's own three globals (the kill vocabulary is the classifier's and is not here).
//! * `evaluate-jsonl`: one request per line `{id, operation: "escalation_predicate.judge", args, kwargs, globals?}`, one record per
//!   request: `{id, kind: "value", value, stdout, stderr, args_after, kwargs_after}` or `{id, kind: "exception", type, message,
//!   exception_chain, stdout, stderr, args_after, kwargs_after}`. `globals` is a member of its own (never a business keyword): it
//!   replaces any of `MODEL_PLANE_SYMPTOMS`, `HOST_PLANE_SIGNS`, `REFUTED_BY_KILL`. A request carries no other member.
//! * `judge-session`: the same request, with the classifier loaded by the caller at the original's load point (see [`serve_session`]).

use crate::error::{Error, ErrorKind};
use crate::escalation::{judge, Dependency, Loaded, Raised, Vocabulary, MODULE};
use crate::operation_record::text;
use crate::operation_record::{self, integer, string, Members, ObjectFields};
use crate::operation_record::{bind, request_with, Request};
use agent_runtime_support::json::call::{optional, required, Param, Signature};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use std::io::{BufRead, Write};

fn none_text() -> agent_runtime_support::serde_json::Value {
    agent_runtime_support::serde_json::Value::from("none")
}

const PARAMS: &[Param] = &[
    required("symptoms"),
    required("kill_hits"),
    optional("events_scanned", none_text),
];

/// The module constants: the three globals this owner defines.
pub fn constants() -> Record {
    Vocabulary::canonical().to_value()
}

/// Resolves `escalation_predicate.judge`.
fn resolve(operation: &str) -> Result<(), Raised> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    if module != MODULE {
        return Err(Raised::plain(
            "ModuleNotFoundError",
            &format!("No module named '{module}'"),
        ));
    }
    if name != "judge" {
        return Err(Raised::plain(
            "AttributeError",
            &format!("module '{module}' has no attribute '{name}'"),
        ));
    }
    Ok(())
}

/// Binds `judge`'s arguments as Python does and runs it.
pub fn call_judge(
    dependency: &mut dyn Dependency,
    vocabulary: &Vocabulary,
    args: &[Record],
    kwargs: &Members,
) -> Result<Members, Raised> {
    let signature = Signature {
        name: "judge",
        params: PARAMS,
        rest: false,
    };
    let bound = bind(&signature, args, kwargs).map_err(Raised::from)?;
    judge(dependency, vocabulary, &bound[0], &bound[1], &bound[2])
}

fn record(
    id: Record,
    outcome: Result<Members, Raised>,
    stderr: Text<'static>,
    args: Vec<Record>,
    kwargs: Members,
) -> Record {
    let mut row = Members::new();
    row.set("id", id);
    match outcome {
        Ok(value) => {
            row.set("kind", string("value"));
            row.set("value", Record::Object(value));
        }
        Err(raised) => {
            row.set("kind", string("exception"));
            row.set("type", string(raised.class()));
            row.set("message", Record::String(text(&raised.message)));
            row.set("exception_chain", raised.chain_record());
        }
    }
    row.set("stdout", string(""));
    row.set("stderr", Record::String(text(&stderr)));
    row.set("args_after", Record::Array(args));
    row.set("kwargs_after", Record::Object(kwargs));
    Record::Object(row)
}

fn request_record(id: Record, message: &str) -> Record {
    record(
        id,
        Err(Raised::from(Error::new(ErrorKind::Request, message))),
        Text::default(),
        Vec::new(),
        Members::new(),
    )
}

/// The vocabulary a request names (`globals`), or the canonical one; `Err` is the finished record.
fn vocabulary_of(request: &Request) -> Result<Vocabulary, Record> {
    let mut vocabulary = Vocabulary::canonical();
    if let Some(given) = &request.globals {
        vocabulary
            .replace_from(given)
            .map_err(|problem| request_record(request.id.clone(), &problem))?;
    }
    Ok(vocabulary)
}

/// Answers one request line, the classifier being `dependency`.
pub fn answer(line: &[u8], dependency: &mut dyn Dependency) -> Record {
    let request = match request_with(line, &["globals"]) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let vocabulary = match vocabulary_of(&request) {
        Ok(vocabulary) => vocabulary,
        Err(row) => return row,
    };
    let outcome = resolve(&request.operation)
        .and_then(|()| call_judge(dependency, &vocabulary, &request.args, &request.kwargs));
    let mut stderr = Text::default();
    for text in dependency.take_stderr() {
        stderr.push_text(&text);
    }
    record(request.id, outcome, stderr, request.args, request.kwargs)
}

/// One output line of a record.
pub fn render(row: &Record) -> Result<String, Error> {
    operation_record::render_line(row)
}

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each.
pub fn evaluate_jsonl(input: &[u8], dependency: &mut dyn Dependency) -> Result<Vec<u8>, Error> {
    operation_record::evaluate_jsonl(input, |line| answer(line, dependency))
}

// ── the loader session ───────────────────────────────────────────────────────────────────────────

const ABORTED: &str = "SessionAborted";

/// The dependency of a session: the load is the caller's (an event, then the acknowledgement that carries its result).
struct SessionLoader<'a> {
    input: &'a mut dyn BufRead,
    output: &'a mut dyn Write,
    sequence: u64,
}

fn aborted(reason: &str) -> Raised {
    Raised::plain(ABORTED, reason)
}

impl Dependency for SessionLoader<'_> {
    fn load(&mut self) -> Result<Loaded, Raised> {
        self.sequence += 1;
        let sequence = self.sequence;
        let mut event = Members::new();
        event.set("event", string("load"));
        event.set("seq", integer(sequence));
        let line = operation_record::render_line(&Record::Object(event)).map_err(Raised::from)?;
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
        let malformed = || aborted("malformed_ack");
        let Record::Object(ack) =
            operation_record::parse(&Text::from_os_bytes(&reply).into_owned())
                .map_err(|_| malformed())?
        else {
            return Err(malformed());
        };
        if !matches!(ack.field("ack"), Some(Record::Integer(number)) if number.parse::<u64>() == Ok(sequence))
        {
            return Err(malformed());
        }
        match (ack.field("action"), ack.len()) {
            (Some(Record::String(action)), 2) if action.as_str() == Some("abort") => {
                Err(aborted("abort"))
            }
            (Some(Record::String(action)), 3) if action.as_str() == Some("loaded") => {
                match ack.field("kill_event_kinds") {
                    Some(Record::Array(kinds)) => Ok(Loaded {
                        kill_event_kinds: Some(kinds.clone()),
                    }),
                    _ => Err(malformed()),
                }
            }
            (Some(Record::String(action)), 3) if action.as_str() == Some("raise") => ack
                .field("error")
                .and_then(Raised::from_chain_record)
                .map_or_else(|| Err(malformed()), Err),
            _ => Err(malformed()),
        }
    }

    fn utc(&mut self, _value: &Text<'static>, _field: &str) -> Result<Record, Raised> {
        Err(Raised::plain(
            "RuntimeError",
            "a loader session serves judge only",
        ))
    }

    fn kill_events(
        &mut self,
        _lines: &[Text<'static>],
        _started: &Record,
        _ended: &Record,
        _tolerance_s: &num_bigint::BigInt,
    ) -> Result<Record, Raised> {
        Err(Raised::plain(
            "RuntimeError",
            "a loader session serves judge only",
        ))
    }
}

fn write_final(output: &mut dyn Write, row: &Record) -> std::io::Result<()> {
    let line = operation_record::render_line(row)
        .map_err(|error| std::io::Error::other(error.line().into_utf8().unwrap_or_default()))?;
    writeln!(output, "{line}")?;
    output.flush()
}

/// Serves one `judge-session` on `input`/`output`: the request is bound and its lists converted first (an invalid one fails with no
/// event); at the original's load point one event `{"event": "load", "seq": 1}` is written and the acknowledgement is read:
/// `{"ack": 1, "action": "loaded", "kill_event_kinds": [...]}` (the caller's actual module's tuple; the judgment continues),
/// `{"ack": 1, "action": "raise", "error": EXCEPTION_CHAIN}` (the actual loader raised; the call's exception), or
/// `{"ack": 1, "action": "abort"}`. An abort, an end of input or any other acknowledgement ends the call with
/// `{"id", "kind": "aborted", "reason": "abort" | "eof" | "malformed_ack" | "write", "seq": 1}`. The final record is that of
/// `evaluate-jsonl`.
pub fn serve_session(input: &mut dyn BufRead, output: &mut dyn Write) -> std::io::Result<()> {
    let mut first = Vec::new();
    let request = match input.read_until(b'\n', &mut first)? {
        0 => Err(request_record(Record::Null, "no request")),
        _ => request_with(&first, &["globals"]),
    };
    let request = match request {
        Ok(request) => request,
        Err(row) => return write_final(output, &row),
    };
    let vocabulary = match vocabulary_of(&request) {
        Ok(vocabulary) => vocabulary,
        Err(row) => return write_final(output, &row),
    };
    let mut loader = SessionLoader {
        input: &mut *input,
        output: &mut *output,
        sequence: 0,
    };
    let outcome = resolve(&request.operation)
        .and_then(|()| call_judge(&mut loader, &vocabulary, &request.args, &request.kwargs));
    let sequence = loader.sequence;
    let row = match outcome {
        Err(raised) if raised.kind() == Some(ErrorKind::SessionAborted) => {
            let mut row = Members::new();
            row.set("id", request.id);
            row.set("kind", string("aborted"));
            row.set("reason", Record::String(text(&raised.message)));
            row.set("seq", integer(sequence));
            Record::Object(row)
        }
        other => record(
            request.id,
            other,
            Text::default(),
            request.args,
            request.kwargs,
        ),
    };
    write_final(output, &row)
}
