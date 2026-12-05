//! `recipe_cleanup_api evaluate-events`: one `cleanup_docker` call whose console is the CALLER's, written synchronously (see `ABI.md`, section B).
//!
//! Every real console write of the business code (`print` is two) is announced as a `write` event and acknowledged before the call goes
//! on, so a failure of the caller's real stream is the exception of that write and stops the business code where the original's `print`
//! raised. The program decides nothing about the streams: it announces, waits, and either continues or raises what it was told.
//! A missing or malformed acknowledgement aborts the run: no result and no later effect.
//!
//! Descriptor 0 is never touched; the requests and acknowledgements come from the descriptor the caller passed, the events and the result go
//! to standard output.

use crate::cleanup_api::{answer_on, Defaults};
use crate::cleanup_docker::{parser_write_failure, CleanupConsole, Ctor, Done, Thrown};
use crate::error::ErrorKind;
use crate::escalation::Raised;
use crate::model_dyn::is_os_error;
use crate::operation_record::{object, render_line, string, Members, ObjectFields};
use crate::pyexpr::Res;
use crate::transform_cli::Console;
use agent_runtime_support::json::wire::{self, Record, Text};
use agent_runtime_support::serde_json::{self, Value};
use std::io::{BufRead, Write};

#[derive(Clone, Copy)]
enum Stream {
    Stdout,
    Stderr,
}

impl Stream {
    fn write_event(self, sequence: i64, text: &Text<'static>) -> Text<'static> {
        let stream = match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        };
        let mut line = Text::from(format!(
            "{{\"event\": \"write\", \"sequence\": {sequence}, \"stream\": \"{stream}\", \"text\": "
        ));
        line.push_json_string(text, true);
        line.push_str("}");
        line
    }
}

/// The console of an event run.
pub struct EventConsole<'a> {
    events: &'a mut dyn Write,
    acks: &'a mut dyn BufRead,
    sequence: i64,
    /// Why the run must be abandoned (set once; the business code is stopped by the error returned with it).
    pub fatal: Option<String>,
    /// The first argparse output write that failed with an exception argparse does not swallow.
    parser_failure: Option<Box<Thrown>>,
}

impl<'a> EventConsole<'a> {
    pub fn new(events: &'a mut dyn Write, acks: &'a mut dyn BufRead) -> EventConsole<'a> {
        EventConsole {
            events,
            acks,
            sequence: 0,
            fatal: None,
            parser_failure: None,
        }
    }

    fn abandon(&mut self, why: &str) -> Box<Thrown> {
        if self.fatal.is_none() {
            self.fatal = Some(why.to_string());
        }
        Thrown::plain(Raised::plain("ProtocolError", why))
    }

    /// Announces one write and waits for its acknowledgement: `Ok` when the caller's stream took it, the exception it reported otherwise.
    fn write(&mut self, stream: Stream, text: &Text<'static>) -> Done<()> {
        if let Some(why) = self.fatal.clone() {
            return Err(Thrown::plain(Raised::plain("ProtocolError", &why)));
        }
        let line = stream.write_event(self.sequence, text);
        let line = line.as_str().map(str::to_owned).expect("ASCII write event");
        if let Err(error) = writeln!(self.events, "{line}").and_then(|()| self.events.flush()) {
            return Err(self.abandon(&format!("cannot send a write event: {error}")));
        }
        let mut raw = Vec::new();
        match self.acks.read_until(b'\n', &mut raw) {
            Ok(0) => return Err(self.abandon("the acknowledgement of a write never came")),
            Ok(_) => {}
            Err(error) => {
                return Err(self.abandon(&format!("cannot read an acknowledgement: {error}")))
            }
        }
        let outcome = parse_ack(&raw, self.sequence);
        self.sequence += 1;
        match outcome {
            Ok(None) => Ok(()),
            Ok(Some(thrown)) => Err(thrown),
            Err(why) => Err(self.abandon(&why)),
        }
    }
}

fn int_member(map: &Members, key: &str) -> Option<i64> {
    match map.field(key) {
        Some(Record::Integer(number)) => number.parse().ok(),
        _ => None,
    }
}

fn text_member(map: &Members, key: &str) -> Option<Text<'static>> {
    match map.field(key) {
        Some(Record::String(text)) => Some((text).clone().into_owned()),
        _ => None,
    }
}

fn index_member(map: &Members, key: &str) -> Option<usize> {
    int_member(map, key).and_then(|number| usize::try_from(number).ok())
}

/// The constructor DTO of an acknowledged exception (`unicode_encode` / `unicode_decode`).
fn constructor_of(value: &Record) -> Result<Ctor, String> {
    let bad = || "an acknowledgement has an invalid constructor".to_string();
    let Record::Object(map) = value else {
        return Err(bad());
    };
    let utf8 = |key: &str| text_member(map, key).and_then(|text| text.as_str().map(str::to_owned));
    let (kind, encoding, reason) = (utf8("kind"), utf8("encoding"), utf8("reason"));
    let (Some(kind), Some(encoding), Some(reason)) = (kind, encoding, reason) else {
        return Err(bad());
    };
    let (Some(start), Some(end)) = (index_member(map, "start"), index_member(map, "end")) else {
        return Err(bad());
    };
    let names = |expected: &[&str]| {
        map.len() == expected.len() && expected.iter().all(|name| map.field(name).is_some())
    };
    match kind.as_str() {
        "unicode_encode" if names(&["kind", "encoding", "object", "start", "end", "reason"]) => {
            let object = text_member(map, "object").ok_or_else(bad)?;
            Ok(Ctor::Encode {
                encoding,
                object,
                start,
                end,
                reason,
            })
        }
        "unicode_decode"
            if names(&["kind", "encoding", "object_hex", "start", "end", "reason"]) =>
        {
            let hex = utf8("object_hex").ok_or_else(bad)?;
            if hex.len() % 2 != 0 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(bad());
            }
            let object = (0..hex.len() / 2)
                .map(|at| u8::from_str_radix(&hex[2 * at..2 * at + 2], 16).map_err(|_| bad()))
                .collect::<Result<Vec<u8>, String>>()?;
            Ok(Ctor::Unicode {
                encoding,
                object,
                start,
                end,
                reason,
            })
        }
        _ => Err(bad()),
    }
}

/// One acknowledgement line: `Ok(None)` for success, `Ok(Some(error))` for the exception it reports, `Err` for an acknowledgement that
/// is not valid (the run is abandoned).
fn parse_ack(raw: &[u8], sequence: i64) -> Result<Option<Box<Thrown>>, String> {
    if let Ok(Value::Object(ack)) = serde_json::from_slice(raw) {
        if ack.len() == 3
            && ack.get("event").and_then(Value::as_str) == Some("write_ack")
            && ack.get("sequence").and_then(Value::as_i64) == Some(sequence)
            && ack.get("kind").and_then(Value::as_str) == Some("ok")
        {
            return Ok(None);
        }
    }
    // The wire also accepts integer -0 and exception messages or objects with lone surrogates.
    // Diagnose all other acknowledgements in the original validation order.
    let invalid = |why: &str| format!("invalid acknowledgement: {why}");
    let document = wire::from_stdin(raw).map_err(|_| invalid("not JSON"))?;
    let Record::Object(ack) = Record::decode(document.root()) else {
        return Err(invalid("not an object"));
    };
    if text_member(&ack, "event").is_none_or(|event| !event.as_str().eq(&Some("write_ack"))) {
        return Err(invalid("not a write_ack"));
    }
    if int_member(&ack, "sequence") != Some(sequence) {
        return Err(invalid("out of sequence"));
    }
    let Some(kind) = text_member(&ack, "kind") else {
        return Err(invalid("no kind"));
    };
    let names = |expected: &[&str]| {
        ack.len() == expected.len() && expected.iter().all(|name| ack.field(name).is_some())
    };
    if kind.as_str().eq(&Some("ok")) {
        return if names(&["event", "sequence", "kind"]) {
            Ok(None)
        } else {
            Err(invalid("members of an ok acknowledgement"))
        };
    }
    if !kind.as_str().eq(&Some("exception")) {
        return Err(invalid("unknown kind"));
    }
    let with_constructor = ack.field("constructor").is_some();
    let expected: &[&str] = if with_constructor {
        &[
            "event",
            "sequence",
            "kind",
            "type",
            "module",
            "message",
            "builtin_bases",
            "constructor",
        ]
    } else {
        &[
            "event",
            "sequence",
            "kind",
            "type",
            "module",
            "message",
            "builtin_bases",
        ]
    };
    if !names(expected) {
        return Err(invalid("members of an exception acknowledgement"));
    }
    let (Some(class), Some(module), Some(message)) = (
        text_member(&ack, "type").and_then(|text| text.as_str().map(str::to_owned)),
        text_member(&ack, "module").and_then(|text| text.as_str().map(str::to_owned)),
        text_member(&ack, "message"),
    ) else {
        return Err(invalid("type, module and message are text"));
    };
    let bases = bases_of(ack.field("builtin_bases"))?;
    // a constructor belongs to exactly the exceptions that ARE a `UnicodeEncodeError` or a `UnicodeDecodeError` (by their real ancestry)
    let is_encode = bases.contains(&ErrorKind::TextEncode);
    let is_decode = bases.contains(&ErrorKind::TextDecode);
    if (is_encode || is_decode) != with_constructor {
        return Err(invalid(
            "a constructor belongs to exactly the two Unicode classes",
        ));
    }
    let ctor = match ack.field("constructor") {
        Some(value) => Some(constructor_of(value)?),
        None => None,
    };
    if let Some(found) = &ctor {
        if matches!(found, Ctor::Encode { .. }) != is_encode {
            return Err(invalid("the constructor does not belong to the class"));
        }
    }
    Ok(Some(Box::new(Thrown {
        raised: Raised::new(&class, &module, message),
        ctors: vec![ctor],
        bases: Some(bases),
    })))
}

/// The `builtin_bases` descriptor of an exception acknowledgement: the canonical builtin classes of the real MRO, in order. It must be a
/// non-empty list of distinct non-empty names that ends with `BaseException` (or `BaseException`, `object`: the builtin `object` every MRO
/// ends in, which has no exception meaning). The immediate `type` and `module` are descriptive strings, never proof of a canonical identity
/// (`type("OSError", (Exception,), {"__module__": "builtins"})` is a valid class whose canonical ancestry is `Exception`): the constraints on
/// the hierarchy are read from the canonical names PRESENT in the list. Known exception labels are decoded to kinds after the
/// descriptor's names and terminal entries have been validated.
fn bases_of(value: Option<&Record>) -> Result<Vec<ErrorKind>, String> {
    let bad = |why: &str| format!("invalid acknowledgement: builtin_bases {why}");
    let Some(Record::Array(rows)) = value else {
        return Err(bad("is not a list"));
    };
    let mut bases: Vec<String> = Vec::new();
    for row in rows {
        let Some(name) = (match row {
            Record::String(text) => text
                .as_str()
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
            _ => None,
        }) else {
            return Err(bad("holds a name that is not non-empty text"));
        };
        if bases.contains(&name) {
            return Err(bad("holds a duplicate"));
        }
        bases.push(name);
    }
    let terminal_ok = match bases.as_slice() {
        [.., last] if last == "BaseException" => true,
        [.., last, object] => last == "BaseException" && object == "object",
        _ => false,
    };
    if !terminal_ok
        || bases
            .iter()
            .take(bases.len().saturating_sub(1))
            .any(|base| base == "object")
    {
        return Err(bad("does not end with BaseException"));
    }
    let kinds: Vec<_> = bases
        .iter()
        .filter_map(|base| ErrorKind::from_class(base))
        .collect();
    if kinds
        .iter()
        .any(|&kind| is_os_error(kind) || kind == ErrorKind::Connection)
        && !kinds.contains(&ErrorKind::Io)
    {
        return Err(bad("names an OSError-family class without OSError"));
    }
    if (kinds.contains(&ErrorKind::TextEncode) || kinds.contains(&ErrorKind::TextDecode))
        && !(kinds.contains(&ErrorKind::Unicode) && kinds.contains(&ErrorKind::Value))
    {
        return Err(bad("lacks UnicodeError and ValueError for a Unicode class"));
    }
    Ok(kinds)
}

impl CleanupConsole for EventConsole<'_> {
    fn out(&mut self, text: &Text<'static>) -> Done<()> {
        self.write(Stream::Stdout, text)
    }

    fn err(&mut self, text: &Text<'static>) -> Done<()> {
        self.write(Stream::Stderr, text)
    }

    fn take_parser_failure(&mut self) -> Option<Box<Thrown>> {
        self.parser_failure.take()
    }
}

impl Console for EventConsole<'_> {
    fn print_stderr(&mut self, text: &Text<'static>) -> Res<()> {
        let _ = self.write(Stream::Stderr, text);
        Ok(())
    }

    fn write_stdout(&mut self, text: &Text<'static>) {
        let _ = self.write(Stream::Stdout, text);
    }

    /// argparse's usage and error writes (`_print_message`): announced one after the other; an `AttributeError` or `OSError` of the caller's
    /// stream is swallowed and the next write follows, any other exception stops the parser at that write.
    fn parser_error(&mut self, usage: &Text<'static>, message: &Text<'static>) {
        for text in [usage, message].into_iter().filter(|text| !text.is_empty()) {
            let outcome = self.write(Stream::Stderr, text);
            if let Some(failure) = parser_write_failure(outcome) {
                self.parser_failure = Some(failure);
                return;
            }
        }
    }

    fn parser_help(&mut self, help: &Text<'static>) {
        let outcome = self.write(Stream::Stdout, help);
        if let Some(failure) = parser_write_failure(outcome) {
            self.parser_failure = Some(failure);
        }
    }

    fn write_uncaught(&mut self, _text: &Text<'static>) {}

    fn read_stdin(&mut self) -> Result<Text<'static>, Raised> {
        Ok(Text::default())
    }
}

/// Reads the one request line (without its line end) from the caller's descriptor.
pub fn read_request(acks: &mut dyn BufRead) -> Result<Vec<u8>, String> {
    let mut raw = Vec::new();
    acks.read_until(b'\n', &mut raw)
        .map_err(|error| format!("cannot read the request: {error}"))?;
    if raw.last() == Some(&b'\n') {
        raw.pop();
    }
    Ok(raw)
}

/// One event run: the request, the call with its synchronous writes, the result event. `Err` is a transport failure (no result was sent).
pub fn run_events(
    request: &[u8],
    defaults: &Defaults,
    events: &mut dyn Write,
    acks: &mut dyn BufRead,
) -> Result<(), String> {
    let mut console = EventConsole::new(&mut *events, &mut *acks);
    let record = answer_on(request, defaults, &mut console);
    if let Some(why) = console.fatal.take() {
        return Err(why);
    }
    let result = object([("event", string("result")), ("record", record)]);
    let line = render_line(&result).map_err(|error| {
        format!(
            "cannot encode the result: {}",
            error.wire_message().into_utf8().unwrap_or_default()
        )
    })?;
    writeln!(events, "{line}")
        .and_then(|()| events.flush())
        .map_err(|error| format!("cannot send the result: {error}"))
}
