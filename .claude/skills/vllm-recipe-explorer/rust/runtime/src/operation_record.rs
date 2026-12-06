//! Ordered JSON at the recipe operation and fixture boundaries.

use crate::error::{Error, ErrorKind};
use crate::pyexpr::{exception, Res};
use agent_runtime_support::decimal::{float_from_int, int_from_float};
use agent_runtime_support::encoding::EncodeError;
use agent_runtime_support::json::call::{Signature, Source};
use agent_runtime_support::json::wire::{self, Record, Text};
use agent_runtime_support::repr_text::exact::float_repr;
use num_bigint::BigInt;
use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::fmt::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

pub type Members = Vec<(Text<'static>, Record)>;

pub trait ObjectFields {
    fn field(&self, key: &str) -> Option<&Record>;
    fn set(&mut self, key: &str, value: Record);
}

impl ObjectFields for Members {
    fn field(&self, key: &str) -> Option<&Record> {
        self.iter()
            .find(|(name, _)| name.as_str() == Some(key))
            .map(|(_, value)| value)
    }

    fn set(&mut self, key: &str, value: Record) {
        crate::model_files::set_record_field(self, key, value);
    }
}

pub fn string(value: &str) -> Record {
    Record::String(value.to_owned().into())
}

pub fn text(value: &Text<'static>) -> Text<'static> {
    value.clone()
}

pub(crate) fn code_text(value: &str) -> Record {
    string(value)
}

pub fn integer(value: impl ToString) -> Record {
    Record::Integer(value.to_string())
}

pub fn object<const N: usize>(fields: [(&str, Record); N]) -> Record {
    Record::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned().into(), value))
            .collect(),
    )
}

pub fn parse_str(input: &str) -> Result<Record, Error> {
    let document = wire::from_str(input).map_err(crate::model_files::wire_failure)?;
    Ok(Record::decode(document.root()))
}

pub fn parse_bytes(input: &[u8]) -> Result<Record, Error> {
    let document = wire::from_stdin(input).map_err(crate::model_files::wire_failure)?;
    Ok(Record::decode(document.root()))
}

/// Encode an OS operand only where a record carries it as a JSON string.
pub fn os_value(value: impl AsRef<OsStr>) -> Record {
    Record::String(Text::from_os_bytes(value.as_ref().as_bytes()).into_owned())
}

pub(crate) fn os_operand_raw(
    value: &Record,
) -> Result<Option<OsString>, agent_runtime_support::encoding::EncodeError> {
    value
        .text()
        .map(|text| {
            text.to_os_bytes()
                .map(|bytes| OsString::from_vec(bytes.into_owned()))
        })
        .transpose()
}

pub(crate) fn os_operand(value: &Record) -> Result<Option<OsString>, Error> {
    os_operand_raw(value).map_err(|error| Error::new(ErrorKind::TextEncode, error.to_string()))
}

pub(crate) fn path_value(path: &Path) -> Record {
    os_value(path.as_os_str())
}

pub(crate) fn argument_list(values: &[Record]) -> Result<Vec<OsString>, Error> {
    values
        .iter()
        .map(|value| {
            os_operand(value)?
                .ok_or_else(|| Error::new(ErrorKind::Type, "argv must contain strings"))
        })
        .collect()
}

#[cfg(feature = "fixture")]
pub(crate) fn rebase_records(value: &Record, markers: &[(&str, &OsStr)]) -> Record {
    match value {
        Record::String(text) => {
            let mut current = text.clone();
            for (marker, replacement) in markers {
                let marker: Vec<_> = marker.chars().map(u32::from).collect();
                let replacement =
                    agent_runtime_support::encoding::surrogateescaped(replacement.as_bytes());
                let points: Vec<_> = current.code_points().collect();
                let mut remaining = points.as_slice();
                let mut out = Vec::with_capacity(points.len());
                while let Some((&point, tail)) = remaining.split_first() {
                    if let Some(rest) = remaining.strip_prefix(marker.as_slice()) {
                        out.extend(replacement.clone());
                        remaining = rest;
                    } else {
                        out.push(point);
                        remaining = tail;
                    }
                }
                current = Text::from_code_points(out);
            }
            Record::String(current)
        }
        Record::Array(items) => Record::Array(
            items
                .iter()
                .map(|item| rebase_records(item, markers))
                .collect(),
        ),
        Record::Object(fields) => Record::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), rebase_records(item, markers)))
                .collect(),
        ),
        other => other.clone(),
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ModelString<'a> {
    Native(&'a str),
    Wire(&'a Text<'static>),
}

impl<'a> ModelString<'a> {
    pub(crate) fn as_str(self) -> Option<&'a str> {
        match self {
            Self::Native(text) => Some(text),
            Self::Wire(text) => text.as_str(),
        }
    }

    pub(crate) fn points(self) -> Vec<u32> {
        match self {
            Self::Native(text) => text.chars().map(u32::from).collect(),
            Self::Wire(text) => text.code_points().collect(),
        }
    }

    pub(crate) fn contains_lower(self, needle: &str) -> bool {
        self.as_str()
            .is_some_and(|text| text.to_lowercase().contains(needle))
    }
}

impl std::fmt::Display for ModelString<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Native(text) => fmt.write_str(text),
            Self::Wire(text) => text.fmt(fmt),
        }
    }
}

impl From<ModelString<'_>> for String {
    fn from(value: ModelString<'_>) -> Self {
        value.to_string()
    }
}

pub(crate) fn decode_json_document(
    bytes: &[u8],
    unique: bool,
    read: impl FnOnce(&str) -> Res<crate::model_files::ModelJson>,
) -> Res<crate::model_files::ModelJson> {
    let encoding = detect_encoding(bytes);
    let utf8 = match encoding {
        "utf-8" => Some(bytes),
        "utf-8-sig" => Some(&bytes[3..]),
        _ => None,
    };
    if let Some(text) = utf8.and_then(|bytes| std::str::from_utf8(bytes).ok()) {
        return read(text);
    }
    let text = decode_surrogatepass(bytes, encoding)
        .map_err(|message| Error::new(ErrorKind::TextDecode, message))?;
    if let Some(text) = text.as_str() {
        read(text)
    } else {
        wire::from_code_points(text.code_points(), unique)
            .map(crate::model_files::ModelJson::Wire)
            .map_err(wire_failure)
    }
}

pub(crate) fn wire_failure(error: wire::Error) -> Error {
    match error {
        wire::Error::DuplicateKey(key) => {
            let mut message = Text::from(DUPLICATE_KEY_PREFIX);
            message.push_text(&key.clone().into_owned());
            Error::from_wire(ErrorKind::Value, message)
        }
        wire::Error::Encoding(error) => Error::new(ErrorKind::TextDecode, error.to_string()),
        wire::Error::IntegerTooLong { .. } => Error::new(ErrorKind::Value, error.to_string()),
        wire::Error::TooDeep { container } => Error::new(
            ErrorKind::RecursionLimit,
            format!("maximum recursion depth exceeded while decoding a JSON {container} from a unicode string"),
        ),
        wire::Error::Syntax { .. } => Error::new(ErrorKind::JsonDecode, error.to_string()),
    }
}

/// The exception a repeated key raises in the model scripts' `unique_keys` hook.
pub const DUPLICATE_KEY_PREFIX: &str = "MXFP4_HEADER_LAYOUT_UNSUPPORTED: JSON 중복 키: ";

/// The text `bytes.decode(encoding, "surrogatepass")` gives, or the `UnicodeDecodeError` message.
fn decode_surrogatepass(bytes: &[u8], encoding: &str) -> Result<Text<'static>, String> {
    match encoding {
        "utf-8" => decode_utf8_surrogatepass(bytes, 0),
        "utf-8-sig" => decode_utf8_surrogatepass(&bytes[3..], 0),
        "utf-16" | "utf-16-le" | "utf-16-be" => decode_utf16(bytes, encoding),
        _ => decode_utf32(bytes, encoding),
    }
}

fn decode_utf8_surrogatepass(bytes: &[u8], _offset: usize) -> Result<Text<'static>, String> {
    let mut points: Vec<u32> = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match std::str::from_utf8(&bytes[at..]) {
            Ok(rest) => {
                points.extend(rest.chars().map(u32::from));
                break;
            }
            Err(error) => {
                let good = at + error.valid_up_to();
                // SAFETY-free: the prefix was validated by `from_utf8`.
                if let Ok(prefix) = std::str::from_utf8(&bytes[at..good]) {
                    points.extend(prefix.chars().map(u32::from));
                }
                let b = &bytes[good..];
                if b.len() >= 3
                    && b[0] == 0xED
                    && (0xA0..=0xBF).contains(&b[1])
                    && (0x80..=0xBF).contains(&b[2])
                {
                    points.push(0xD000 | (u32::from(b[1] & 0x3F) << 6) | u32::from(b[2] & 0x3F));
                    at = good + 3;
                    continue;
                }
                let (length, reason) = match error.error_len() {
                    None => (bytes.len() - good, "unexpected end of data"),
                    Some(length) if (0xC2..=0xF4).contains(&bytes[good]) => {
                        (length, "invalid continuation byte")
                    }
                    Some(length) => (length, "invalid start byte"),
                };
                let subject = if length == 1 {
                    format!("byte 0x{:02x} in position {good}", bytes[good])
                } else {
                    format!("bytes in position {good}-{}", good + length - 1)
                };
                return Err(format!("'utf-8' codec can't decode {subject}: {reason}"));
            }
        }
    }
    Ok(Text::from_code_points(points))
}

fn decode_utf16(bytes: &[u8], encoding: &str) -> Result<Text<'static>, String> {
    // With a byte-order mark the codec picks the order from it (and names itself `utf-16-le` / `utf-16-be`).
    let (little, data) = match encoding {
        "utf-16-le" => (true, bytes),
        "utf-16-be" => (false, bytes),
        _ => (bytes.starts_with(&[0xFF, 0xFE]), &bytes[2..]),
    };
    let name = if little { "utf-16-le" } else { "utf-16-be" };
    let mut points = Vec::with_capacity(data.len() / 2);
    let units: Vec<u32> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            if little {
                u32::from(pair[0]) | (u32::from(pair[1]) << 8)
            } else {
                u32::from(pair[1]) | (u32::from(pair[0]) << 8)
            }
        })
        .collect();
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        if (0xD800..0xDC00).contains(&unit)
            && index + 1 < units.len()
            && (0xDC00..0xE000).contains(&units[index + 1])
        {
            points.push(0x10000 + ((unit - 0xD800) << 10) + (units[index + 1] - 0xDC00));
            index += 2;
        } else {
            points.push(unit);
            index += 1;
        }
    }
    if !data.len().is_multiple_of(2) {
        let position = bytes.len() - 1;
        return Err(format!(
            "'{name}' codec can't decode byte 0x{:02x} in position {position}: truncated data",
            bytes[position]
        ));
    }
    Ok(Text::from_code_points(points))
}

fn decode_utf32(bytes: &[u8], encoding: &str) -> Result<Text<'static>, String> {
    let (little, skip) = match encoding {
        "utf-32-le" => (true, 0),
        "utf-32-be" => (false, 0),
        _ => (bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]), 4),
    };
    let name = if little { "utf-32-le" } else { "utf-32-be" };
    let data = &bytes[skip..];
    let mut points = Vec::with_capacity(data.len() / 4);
    for (index, quad) in data.as_chunks::<4>().0.iter().enumerate() {
        let value = if little {
            u32::from_le_bytes(*quad)
        } else {
            u32::from_be_bytes(*quad)
        };
        if value > 0x10FFFF {
            let start = skip + index * 4;
            return Err(format!(
                "'{name}' codec can't decode bytes in position {start}-{}: code point not in range(0x110000)",
                start + 3
            ));
        }
        points.push(value);
    }
    if !data.len().is_multiple_of(4) {
        let start = skip + data.len() / 4 * 4;
        let end = bytes.len() - 1;
        let subject = if start == end {
            format!("byte 0x{:02x} in position {start}", bytes[start])
        } else {
            format!("bytes in position {start}-{end}")
        };
        return Err(format!(
            "'{name}' codec can't decode {subject}: truncated data"
        ));
    }
    Ok(Text::from_code_points(points))
}

/// `json.detect_encoding(bytes)`.
fn detect_encoding(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) || bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF])
    {
        return "utf-32";
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return "utf-16";
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return "utf-8-sig";
    }
    if bytes.len() >= 4 {
        if bytes[0] == 0 {
            return if bytes[1] != 0 {
                "utf-16-be"
            } else {
                "utf-32-be"
            };
        }
        if bytes[1] == 0 {
            return if bytes[2] != 0 || bytes[3] != 0 {
                "utf-16-le"
            } else {
                "utf-32-le"
            };
        }
    } else if bytes.len() == 2 {
        if bytes[0] == 0 {
            return "utf-16-be";
        }
        if bytes[1] == 0 {
            return "utf-16-le";
        }
    }
    "utf-8"
}

/// `json.loads(bytes)` (encoding detected, decoded with `surrogatepass`).
pub fn loads_bytes(bytes: &[u8]) -> Res<Record> {
    let text = decode_surrogatepass(bytes, detect_encoding(bytes))
        .map_err(|message| Error::new(ErrorKind::TextDecode, &message))?;
    wire::from_code_points(text.code_points(), false).map_err(wire_failure)
}

pub fn truthy(value: &Record) -> bool {
    match value {
        Record::Null => false,
        Record::Bool(flag) => *flag,
        Record::Integer(digits) => digits != "0",
        Record::Float(number) => *number != 0.0,
        Record::String(text) => text.code_points().next().is_some(),
        Record::Array(items) => !items.is_empty(),
        Record::Object(fields) => !fields.is_empty(),
    }
}

/// Bind an already-decoded call without copying supplied arguments.
pub fn bind<'a>(
    signature: &Signature,
    args: &'a [Record],
    kwargs: &'a Members,
) -> Result<Vec<Cow<'a, Record>>, Error> {
    let sources = signature
        .sources(args.len(), kwargs.iter().map(|(name, _)| name))
        .map_err(|error| {
            Error::from_wire(
                ErrorKind::Type,
                Text::from_code_points(error.message_points()),
            )
        })?;
    Ok(signature
        .params
        .iter()
        .zip(sources)
        .map(|(param, source)| match source {
            Source::Positional(index) => Cow::Borrowed(&args[index]),
            Source::Keyword(index) => Cow::Borrowed(&kwargs[index].1),
            Source::Default => Cow::Owned(Record::from(param.default.expect("bound default")())),
        })
        .collect())
}

#[derive(Clone, Copy)]
pub enum Layout {
    Compact,
    Tight,
    Pretty(usize),
}

/// JSONL uses ASCII escapes, while CLI text can carry original code points.
pub fn render_wire(value: &Record, ascii: bool, layout: Layout) -> Result<Text<'static>, Error> {
    fn newline(out: &mut Text<'_>, depth: usize, indent: usize) {
        out.push_str("\n");
        out.push_str(&" ".repeat(depth * indent));
    }

    fn sequence<T>(
        out: &mut Text<'_>,
        items: &[T],
        delimiters: (&str, &str),
        depth: usize,
        layout: Layout,
        mut item: impl FnMut(&mut Text<'_>, &T) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if matches!(layout, Layout::Pretty(_)) && depth >= 995 {
            return Err(too_deep());
        }
        out.push_str(delimiters.0);
        for (index, value) in items.iter().enumerate() {
            if index > 0 {
                out.push_str(if matches!(layout, Layout::Compact) {
                    ", "
                } else {
                    ","
                });
            }
            if let Layout::Pretty(width) = layout {
                newline(out, depth + 1, width);
            }
            item(out, value)?;
        }
        if let Layout::Pretty(width) = layout {
            if !items.is_empty() {
                newline(out, depth, width);
            }
        }
        out.push_str(delimiters.1);
        Ok(())
    }

    fn too_deep() -> Error {
        Error::new(
            ErrorKind::RecursionLimit,
            "RecursionError: maximum recursion depth exceeded",
        )
    }

    fn format(
        out: &mut Text<'_>,
        value: &Record,
        ascii: bool,
        layout: Layout,
        depth: usize,
    ) -> Result<(), Error> {
        match value {
            Record::Null => out.push_str("null"),
            Record::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
            Record::Integer(digits) => {
                let count = digits.trim_start_matches('-').len();
                if count > 4300 {
                    return Err(Error::new(
                        ErrorKind::Value,
                        "ValueError: Exceeds the limit (4300 digits) for integer string conversion; use sys.set_int_max_str_digits() to increase the limit",
                    ));
                }
                out.push_str(if digits == "-0" { "0" } else { digits });
            }
            Record::Float(_) if matches!(layout, Layout::Pretty(_)) && depth >= 995 => {
                return Err(too_deep());
            }
            Record::Float(number) if number.is_nan() => out.push_str("NaN"),
            Record::Float(number) if *number == f64::INFINITY => out.push_str("Infinity"),
            Record::Float(number) if *number == f64::NEG_INFINITY => out.push_str("-Infinity"),
            Record::Float(number) => out.push_str(&float_repr(*number)),
            Record::String(text) => out.push_json_string(text, ascii),
            Record::Array(items) => {
                sequence(out, items, ("[", "]"), depth, layout, |out, item| {
                    format(out, item, ascii, layout, depth + 1)
                })?
            }
            Record::Object(fields) => sequence(
                out,
                fields,
                ("{", "}"),
                depth,
                layout,
                |out, (name, value)| {
                    out.push_json_string(name, ascii);
                    out.push_str(if matches!(layout, Layout::Tight) {
                        ":"
                    } else {
                        ": "
                    });
                    format(out, value, ascii, layout, depth + 1)
                },
            )?,
        }
        Ok(())
    }

    let mut output = Text::from(String::new());
    format(&mut output, value, ascii, layout, 0)?;
    Ok(output)
}

pub struct Request {
    pub id: Record,
    pub operation: String,
    pub args: Vec<Record>,
    pub kwargs: Members,
    pub globals: Option<Record>,
    pub extras: Members,
}

pub fn request(line: &[u8]) -> Result<Request, Record> {
    request_with(line, &["globals"])
}

pub fn request_with(line: &[u8], extras: &[&str]) -> Result<Request, Record> {
    use crate::api::{read_request, WireRequest};
    let document = read_request(line).map_err(|message| request_error(Record::Null, &message))?;
    let request = WireRequest::parse(&document, Some(extras)).map_err(|(id, message)| {
        request_error(id.map_or(Record::Null, Record::decode), &message)
    })?;
    Ok(Request {
        id: Record::decode(request.id),
        operation: request.operation.to_owned(),
        args: request.args.iter().map(Record::decode).collect(),
        kwargs: request
            .kwargs
            .iter()
            .map(|(key, value)| (key.clone().into_owned(), Record::decode(value)))
            .collect(),
        globals: request.members.get("globals").map(Record::decode),
        extras: extras
            .iter()
            .filter_map(|key| {
                request
                    .members
                    .get(key)
                    .map(|value| ((*key).to_owned().into(), Record::decode(value)))
            })
            .collect(),
    })
}

fn request_error(id: Record, message: &str) -> Record {
    reply(
        id,
        [
            ("kind", string("exception")),
            ("type", string("RequestError")),
            ("message", string(message)),
        ],
        Vec::new(),
        Vec::new(),
    )
}

pub fn reply(
    id: Record,
    outcome: impl IntoIterator<Item = (&'static str, Record)>,
    args: Vec<Record>,
    kwargs: Members,
) -> Record {
    let mut row = vec![("id".to_owned().into(), id)];
    row.extend(
        outcome
            .into_iter()
            .map(|(key, value)| (key.to_owned().into(), value)),
    );
    row.extend([
        ("stdout".to_owned().into(), string("")),
        ("stderr".to_owned().into(), string("")),
        ("args_after".to_owned().into(), Record::Array(args)),
        ("kwargs_after".to_owned().into(), Record::Object(kwargs)),
    ]);
    Record::Object(row)
}

pub fn exception_fields(raised: &crate::escalation::Raised) -> [(&'static str, Record); 4] {
    [
        ("kind", string("exception")),
        ("type", string(raised.class())),
        ("message", crate::operation_record::string(&raised.message)),
        ("exception_chain", raised.chain_record()),
    ]
}

pub fn response(
    id: Record,
    outcome: Result<Record, crate::escalation::Raised>,
    args: Vec<Record>,
    kwargs: Members,
) -> Record {
    match outcome {
        Ok(value) => reply(
            id,
            [("kind", string("value")), ("value", value)],
            args,
            kwargs,
        ),
        Err(raised) => reply(id, exception_fields(&raised), args, kwargs),
    }
}

pub fn render(value: &Record, ascii: bool, layout: Layout) -> Result<String, Error> {
    let wire = render_wire(value, ascii, layout)?;
    if let Some(text) = wire.as_str() {
        return Ok(text.to_owned());
    }
    let mut out = String::new();
    for point in wire.code_points() {
        if let Some(character) = char::from_u32(point) {
            out.push(character);
        } else {
            write!(out, "\\u{point:04x}").expect("writing to a string cannot fail");
        }
    }
    Ok(out)
}

/// Encode a JSON record printed by a CLI that carries raw path or log bytes.
pub(crate) fn render_os(value: &Record, layout: Layout) -> Result<Vec<u8>, Error> {
    render_wire(value, false, layout)?
        .to_os_bytes()
        .map(Cow::into_owned)
        .map_err(|error| Error::new(ErrorKind::TextEncode, error.to_string()))
}

pub type Utf8Chunk<'a> = Result<&'a str, (Record, EncodeError)>;

fn utf8_chunk<'a>(value: &'a Text<'_>) -> Utf8Chunk<'a> {
    if let Some(text) = value.as_str() {
        return Ok(text);
    }
    let mut points = value.code_points().enumerate();
    let (start, first) = points
        .find(|&(_, point)| char::from_u32(point).is_none())
        .expect("a non-UTF-8 wire string contains surrogates");
    let end = start
        + 1
        + points
            .take_while(|&(_, point)| char::from_u32(point).is_none())
            .count();
    Err((
        Record::String(value.clone().into_owned()),
        EncodeError { start, end, first },
    ))
}

pub(crate) fn record_utf8(value: &Record) -> Option<Utf8Chunk<'_>> {
    value.text().map(utf8_chunk)
}

pub(crate) fn write_json_line<E>(
    value: &Record,
    sink: impl FnOnce(Utf8Chunk<'_>) -> Result<(), E>,
    dump_error: impl FnOnce(Error) -> E,
) -> Result<(), E> {
    let mut line = render_wire(value, false, Layout::Compact).map_err(dump_error)?;
    line.push_str("\n");
    sink(utf8_chunk(&line))
}

pub fn render_line(row: &Record) -> Result<String, Error> {
    render(row, true, Layout::Compact)
}

pub fn evaluate_jsonl(
    input: &[u8],
    mut respond: impl FnMut(&[u8]) -> Record,
) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    for line in input.split(|&byte| byte == b'\n') {
        if std::str::from_utf8(line).is_ok_and(|text| text.chars().all(char::is_whitespace)) {
            continue;
        }
        out.extend_from_slice(render_line(&respond(line))?.as_bytes());
        out.push(b'\n');
    }
    Ok(out)
}

/// The order and boundaries of the original indented JSON writes matter
/// when a text chunk cannot be encoded or a buffered file write fails.
pub fn write_json_chunks<E>(
    value: &Record,
    indent: usize,
    mut sink: impl FnMut(Utf8Chunk<'_>) -> Result<(), E>,
    dump_error: impl Fn(Error) -> E,
) -> Result<(), E> {
    fn walk<E>(
        value: &Record,
        level: usize,
        indent: usize,
        sink: &mut impl FnMut(&Text<'_>) -> Result<(), E>,
        dump_error: &impl Fn(Error) -> E,
    ) -> Result<(), E> {
        let too_deep = || {
            dump_error(Error::new(
                ErrorKind::RecursionLimit,
                "RecursionError: maximum recursion depth exceeded",
            ))
        };
        if matches!(
            value,
            Record::Array(_) | Record::Object(_) | Record::Float(_)
        ) && level >= 995
        {
            return Err(too_deep());
        }
        let newline = |depth| format!("\n{}", " ".repeat(indent * depth));
        let scalar =
            |value: &Record| render_wire(value, false, Layout::Compact).map_err(dump_error);
        match value {
            Record::Array(items) if !items.is_empty() => {
                let padding = newline(level + 1);
                for (index, item) in items.iter().enumerate() {
                    let mut prefix = Text::from(if index == 0 { "[" } else { "," });
                    prefix.push_str(&padding);
                    if matches!(item, Record::Float(_)) && level + 1 >= 995 {
                        return Err(too_deep());
                    }
                    if matches!(item, Record::Array(_) | Record::Object(_)) {
                        sink(&prefix)?;
                        walk(item, level + 1, indent, sink, dump_error)?;
                    } else {
                        prefix.push_text(&scalar(item)?);
                        sink(&prefix)?;
                    }
                }
                sink(&Text::from(newline(level)))?;
                sink(&Text::from("]"))
            }
            Record::Object(fields) if !fields.is_empty() => {
                let padding = newline(level + 1);
                sink(&Text::from("{"))?;
                sink(&Text::from(padding.as_str()))?;
                for (index, (key, item)) in fields.iter().enumerate() {
                    if index != 0 {
                        sink(&Text::from(format!(",{padding}")))?;
                    }
                    sink(&scalar(&Record::String(key.clone()))?)?;
                    sink(&Text::from(": "))?;
                    walk(item, level + 1, indent, sink, dump_error)?;
                }
                sink(&Text::from(newline(level)))?;
                sink(&Text::from("}"))
            }
            _ => sink(&scalar(value)?),
        }
    }
    walk(
        value,
        0,
        indent,
        &mut |wire| sink(utf8_chunk(wire)),
        &dump_error,
    )
}

pub(crate) fn project(value: &Record) -> Result<agent_runtime_support::serde_json::Value, String> {
    use agent_runtime_support::serde_json::{Map, Value};
    fn visit(value: &Record, path: &mut String) -> Result<Value, String> {
        let keep = path.len();
        let surrogate = |path: &str| format!("{path}: a string with a lone surrogate is not UTF-8");
        match value {
            Record::Array(items) => {
                let mut output = Vec::with_capacity(items.len());
                for (index, item) in items.iter().enumerate() {
                    write!(path, "[{index}]").expect("writing a string");
                    output.push(visit(item, path)?);
                    path.truncate(keep);
                }
                Ok(Value::Array(output))
            }
            Record::Object(fields) => {
                let mut output = Map::new();
                for (key, item) in fields {
                    let key = key.as_str().ok_or_else(|| surrogate(path))?;
                    path.push('.');
                    path.push_str(key);
                    output.insert(key.to_owned(), visit(item, path)?);
                    path.truncate(keep);
                }
                Ok(Value::Object(output))
            }
            scalar => scalar.project().ok_or_else(|| match scalar {
                Record::Integer(digits) => format!(
                    "{path}: an integer of {} digits does not fit i64 or u64",
                    digits.trim_start_matches('-').len()
                ),
                Record::Float(_) => format!("{path}: a NaN or infinite float is not JSON"),
                Record::String(_) => surrogate(path),
                _ => unreachable!("all other scalars fit JSON"),
            }),
        }
    }
    visit(value, &mut "$".to_owned())
}

pub(crate) fn int_of(value: &Record) -> Res<BigInt> {
    use agent_runtime_support::decimal::int_from_points;
    match value {
        Record::Bool(flag) => Ok(BigInt::from(*flag)),
        Record::Integer(digits) => Ok(digits.parse().expect("validated integer")),
        Record::Float(number) => int_from_float(*number).map_err(exception),
        Record::String(text) => {
            int_from_points(&text.code_points().collect::<Vec<_>>()).map_err(exception)
        }
        other => Err(Error::new(
            ErrorKind::Type,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                other.type_name()
            ),
        )),
    }
}

pub(crate) fn float_of(value: &Record) -> Res<f64> {
    use agent_runtime_support::decimal::float_from_points;
    match value {
        Record::Bool(flag) => Ok(f64::from(*flag)),
        Record::Integer(digits) => {
            float_from_int(&digits.parse().expect("validated integer")).map_err(exception)
        }
        Record::Float(number) => Ok(*number),
        Record::String(text) => {
            float_from_points(&text.code_points().collect::<Vec<_>>()).map_err(exception)
        }
        other => Err(Error::new(
            ErrorKind::Type,
            format!(
                "float() argument must be a string or a real number, not '{}'",
                other.type_name()
            ),
        )),
    }
}

pub(crate) fn mapping(value: &Record) -> Res<&Members> {
    match value {
        Record::Object(fields) => Ok(fields),
        other => Err(Error::new(
            ErrorKind::Attribute,
            format!("'{}' object has no attribute 'get'", other.type_name()),
        )),
    }
}

pub(crate) fn get<'a>(value: &'a Record, key: &str) -> Res<&'a Record> {
    Ok(mapping(value)?.field(key).unwrap_or(&Record::Null))
}

pub(crate) fn item<'a>(value: &'a Record, key: &str) -> Res<&'a Record> {
    let message = match value {
        Record::Object(fields) => {
            return fields
                .field(key)
                .ok_or_else(|| crate::pyexpr::missing_key(key))
        }
        Record::Array(_) => "list indices must be integers or slices, not str".to_owned(),
        Record::String(_) => "string indices must be integers, not 'str'".to_owned(),
        other => format!("'{}' object is not subscriptable", other.type_name()),
    };
    Err(Error::new(ErrorKind::Type, &message))
}

pub(crate) fn items(value: &Record) -> Res<Cow<'_, [Record]>> {
    match value {
        Record::Array(items) => Ok(Cow::Borrowed(items)),
        Record::Object(fields) => Ok(Cow::Owned(
            fields
                .iter()
                .map(|(key, _)| Record::String(key.clone()))
                .collect(),
        )),
        Record::String(text) => Ok(Cow::Owned(
            text.code_points()
                .map(|point| Record::String(Text::from_code_points(vec![point])))
                .collect(),
        )),
        other => Err(Error::new(
            ErrorKind::Type,
            format!("'{}' object is not iterable", other.type_name()),
        )),
    }
}

pub(crate) fn display(value: &Record) -> String {
    match value {
        Record::String(text) => text.to_string(),
        other => other.repr(),
    }
}

pub(crate) fn stripped_lower(value: &Record) -> Res<Option<String>> {
    match value {
        Record::String(text) => Ok(text.as_str().map(|text| text.trim().to_lowercase())),
        other => Err(Error::new(
            ErrorKind::Attribute,
            format!("'{}' object has no attribute 'strip'", other.type_name()),
        )),
    }
}

pub(crate) fn optional_field<'a>(
    value: &'a Record,
    key: &str,
    default: Record,
) -> Res<Cow<'a, Record>> {
    Ok(mapping(value)?
        .field(key)
        .map_or(Cow::Owned(default), Cow::Borrowed))
}

pub(crate) fn is_null(value: &Record) -> bool {
    matches!(value, Record::Null)
}

/// Python distinguishes an integer product from a floating product.
enum Scalar {
    Integer(BigInt),
    Float(f64),
}

impl Scalar {
    fn of(value: &Record) -> Option<Self> {
        Some(match value {
            Record::Bool(flag) => Self::Integer(BigInt::from(*flag)),
            Record::Integer(digits) => Self::Integer(digits.parse().expect("validated integer")),
            Record::Float(number) => Self::Float(*number),
            _ => return None,
        })
    }

    fn float(&self) -> Res<f64> {
        match self {
            Self::Integer(number) => float_from_int(number).map_err(exception),
            Self::Float(number) => Ok(*number),
        }
    }
}

fn unsupported(operator: &str, left_type: &str, right_type: &str) -> Error {
    Error::new(
        ErrorKind::Type,
        format!("unsupported operand type(s) for {operator}: '{left_type}' and '{right_type}'"),
    )
}

fn repeat_sequence(value: &Record, count: &BigInt) -> Option<Res<Record>> {
    let length = match value {
        Record::Array(values) => values.len(),
        Record::String(value) => value.code_points().count(),
        _ => return None,
    };
    Some((|| {
        let count = i64::try_from(count).map_err(|_| {
            Error::new(
                ErrorKind::Overflow,
                "cannot fit 'int' into an index-sized integer",
            )
        })?;
        let count = usize::try_from(count.max(0)).expect("nonnegative index");
        let total = length
            .checked_mul(count)
            .filter(|&n| i64::try_from(n).is_ok());
        let memory_error = |_| Error::new(ErrorKind::Memory, "");
        match value {
            Record::Array(values) => {
                let mut repeated = Vec::new();
                repeated
                    .try_reserve_exact(total.ok_or_else(|| Error::new(ErrorKind::Memory, ""))?)
                    .map_err(memory_error)?;
                if length != 0 {
                    for _ in 0..count {
                        repeated.extend(values.iter().cloned());
                    }
                }
                Ok(Record::Array(repeated))
            }
            Record::String(value) => {
                let total = total.ok_or_else(|| {
                    Error::new(ErrorKind::Overflow, "repeated string is too long")
                })?;
                let mut repeated = Vec::new();
                repeated.try_reserve_exact(total).map_err(memory_error)?;
                if length != 0 {
                    let points = value.code_points();
                    for _ in 0..count {
                        repeated.extend(points.clone());
                    }
                }
                Ok(Record::String(Text::from_code_points(repeated)))
            }
            _ => unreachable!("the value was checked as a sequence"),
        }
    })())
}

pub(crate) fn multiply(left: &Record, right: &Record) -> Res<Record> {
    let a = Scalar::of(left);
    let b = Scalar::of(right);
    match (a, b) {
        (Some(Scalar::Integer(a)), Some(Scalar::Integer(b))) => Ok(integer(a * b)),
        (Some(a), Some(b)) => Ok(Record::Float(a.float()? * b.float()?)),
        (Some(Scalar::Integer(count)), None) => repeat_sequence(right, &count)
            .unwrap_or_else(|| Err(unsupported("*", left.type_name(), right.type_name()))),
        (None, Some(Scalar::Integer(count))) => repeat_sequence(left, &count)
            .unwrap_or_else(|| Err(unsupported("*", left.type_name(), right.type_name()))),
        (None, Some(Scalar::Float(_))) | (Some(Scalar::Float(_)), None)
            if matches!(left, Record::Array(_) | Record::String(_))
                || matches!(right, Record::Array(_) | Record::String(_)) =>
        {
            Err(Error::new(
                ErrorKind::Type,
                "can't multiply sequence by non-int of type 'float'",
            ))
        }
        _ => Err(unsupported("*", left.type_name(), right.type_name())),
    }
}

pub(crate) fn subtract_float(left: &Record, right: f64) -> Res<f64> {
    let left = Scalar::of(left).ok_or_else(|| unsupported("-", left.type_name(), "float"))?;
    Ok(left.float()? - right)
}

pub(crate) fn float_div(left: f64, right: &Record) -> Res<f64> {
    let divisor = Scalar::of(right).ok_or_else(|| unsupported("/", "float", right.type_name()))?;
    let divisor = divisor.float()?;
    if divisor == 0.0 {
        Err(Error::new(
            ErrorKind::DivisionByZero,
            "float division by zero",
        ))
    } else {
        Ok(left / divisor)
    }
}

pub(crate) fn div_by_4096(value: &Record) -> Res<f64> {
    match Scalar::of(value) {
        Some(Scalar::Integer(number)) => crate::pyexpr::int_div_power_of_two(&number, 12),
        Some(Scalar::Float(number)) => Ok(number / 4096.0),
        None => Err(unsupported("/", value.type_name(), "int")),
    }
}

pub(crate) fn float_le(left: f64, right: &Record) -> Res<bool> {
    let operand = Scalar::of(right).ok_or_else(|| {
        Error::new(
            ErrorKind::Type,
            format!(
                "'<=' not supported between instances of 'float' and '{}'",
                right.type_name()
            ),
        )
    })?;
    Ok(match operand {
        Scalar::Float(right) => left <= right,
        Scalar::Integer(_) if left == f64::NEG_INFINITY => true,
        Scalar::Integer(_) if !left.is_finite() => false,
        Scalar::Integer(right) => {
            let integral = int_from_float(left).expect("finite float");
            integral < right || (integral == right && left.fract() <= 0.0)
        }
    })
}

pub(crate) fn subtract(left: &Record, right: &Record) -> Res<Record> {
    match (Scalar::of(left), Scalar::of(right)) {
        (Some(Scalar::Integer(a)), Some(Scalar::Integer(b))) => Ok(integer(a - b)),
        (Some(a), Some(b)) => Ok(Record::Float(a.float()? - b.float()?)),
        _ => Err(unsupported("-", left.type_name(), right.type_name())),
    }
}

pub(crate) fn float_gt(left: f64, right: &Record) -> Res<bool> {
    match Scalar::of(right) {
        Some(Scalar::Float(right)) => Ok(left > right),
        Some(Scalar::Integer(_)) if left.is_nan() => Ok(false),
        Some(Scalar::Integer(_)) => float_le(left, right).map(|le| !le),
        None => Err(Error::new(
            ErrorKind::Type,
            format!(
                "'>' not supported between instances of 'float' and '{}'",
                right.type_name()
            ),
        )),
    }
}

pub(crate) fn ensure_hashable(value: &Record) -> Res<()> {
    if matches!(value, Record::Array(_) | Record::Object(_)) {
        Err(Error::new(
            ErrorKind::Type,
            format!("unhashable type: '{}'", value.type_name()),
        ))
    } else {
        Ok(())
    }
}

pub(crate) fn equal(left: &Record, right: &Record) -> bool {
    match (Scalar::of(left), Scalar::of(right)) {
        (Some(Scalar::Integer(a)), Some(Scalar::Integer(b))) => return a == b,
        (Some(Scalar::Float(a)), Some(Scalar::Float(b))) => return a == b,
        (Some(Scalar::Integer(a)), Some(Scalar::Float(b)))
        | (Some(Scalar::Float(b)), Some(Scalar::Integer(a))) => {
            return b.is_finite() && b.fract() == 0.0 && int_from_float(b).is_ok_and(|b| a == b);
        }
        _ => {}
    }
    match (left, right) {
        (Record::Array(a), Record::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equal(a, b))
        }
        (Record::Object(a), Record::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(name, left)| {
                    b.iter()
                        .find(|(key, _)| key == name)
                        .is_some_and(|(_, right)| equal(left, right))
                })
        }
        _ => left == right,
    }
}

pub(crate) fn compare_integer(
    value: &Record,
    right: &BigInt,
    operator: &str,
) -> Res<Option<std::cmp::Ordering>> {
    use std::cmp::Ordering;
    let Some(left) = Scalar::of(value) else {
        return Err(Error::new(
            ErrorKind::Type,
            format!(
                "'{operator}' not supported between instances of '{}' and 'int'",
                value.type_name()
            ),
        ));
    };
    Ok(match left {
        Scalar::Integer(left) => Some(left.cmp(right)),
        Scalar::Float(left) if left.is_nan() => None,
        Scalar::Float(left) if left == f64::NEG_INFINITY => Some(Ordering::Less),
        Scalar::Float(left) if left == f64::INFINITY => Some(Ordering::Greater),
        Scalar::Float(left) => {
            let whole = int_from_float(left).expect("finite float");
            Some(whole.cmp(right).then_with(|| {
                if left.fract() < 0.0 {
                    Ordering::Less
                } else if left.fract() > 0.0 {
                    Ordering::Greater
                } else {
                    Ordering::Equal
                }
            }))
        }
    })
}
