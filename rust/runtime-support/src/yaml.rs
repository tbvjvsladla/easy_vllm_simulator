//! YAML in and out as a native `serde_json::Value` (feature `preserve_order`), on the `yaml-rust2` 0.13.0 event parser
//! (c12 approval `evs-rust-261122:h29`). It replaces the PyYAML port (`pyyaml`) for the owner packages.
//!
//! Reading builds the `Value` straight from parser events (not `YamlLoader`), because mapping keys, `<<` merges, anchors and
//! tags need rules of their own:
//!
//! - Plain scalars follow the YAML 1.2 core rules of `yaml_rust2::Yaml::from_str`: `yes`/`no`/`on`/`off` are strings. Quoted
//!   and block scalars are strings. An integer is an `i64`, else a `u64` (the range `serde_json` reads as an integer), else an
//!   `f64`; `.nan`, `.inf` and a float out of `f64` range are errors because a `Value` cannot hold them.
//! - Tags: only `!!str !!int !!float !!bool !!null !!map !!seq`. Any other tag is an error.
//! - Keys must be strings; a duplicate explicit key is an error.
//! - A plain `<<` key whose value is a mapping, or a sequence of mappings, merges the keys the mapping does not state itself,
//!   as PyYAML's `flatten_mapping` does: an explicit key always wins; of two `<<` keys the later wins; inside a `<<` sequence
//!   the earlier mapping wins. Merged keys come first (in the order PyYAML gives them), then the explicit keys not merged.
//! - An anchor can be aliased once its node is finished; a self reference and an unknown alias are errors. Alias and merge
//!   expansion is capped at [`MAX_NODES`] nodes and nesting at [`MAX_DEPTH`]; an aliased node counts with its own depth
//!   where it lands, so a chain of anchors cannot build a value deeper than the cap.
//! - One document only; an empty stream is `Value::Null`; a leading BOM is dropped.
//!
//! Writing ([`to_block_text`]) is line by line: block style, two-space indent, a sequence under a mapping key not indented,
//! `[]` and `{}` for empty collections, no folding of long lines. A string is plain unless the grammar, this reader or a
//! YAML 1.1 reader would not give it back as that string (so `192.0.2.1` and `0.31.0` stay plain, `0.31`, `1e3`, `12:30`,
//! `2026-11-24` and `yes` are quoted); then it is single-quoted, or double-quoted when it holds a control or line separator.
//! A key longer than the reader's simple-key limit is written as an explicit `? key` / `: value` pair. Every JSON `Value`
//! reads back from [`from_str`] as the same `Value`.

use serde_json::{Map, Number, Value};
use std::collections::HashMap;
use std::fmt;
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser, Tag};
use yaml_rust2::scanner::{Marker, TScalarStyle};
use yaml_rust2::yaml::Yaml;

/// Upper bound of nodes one document may expand to through aliases and merges.
pub const MAX_NODES: usize = 1_000_000;
/// Upper bound of collection nesting.
pub const MAX_DEPTH: usize = 512;

const CORE_TAG_HANDLE: &str = "tag:yaml.org,2002:";

/// A read failure with its place (1-based line and column) when the input has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YamlError {
    pub message: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

impl YamlError {
    fn at(message: impl Into<String>, mark: Marker) -> YamlError {
        YamlError {
            message: message.into(),
            line: Some(mark.line()),
            column: Some(mark.col() + 1),
        }
    }
}

impl fmt::Display for YamlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.line, self.column) {
            (Some(line), Some(column)) => {
                write!(f, "{} at line {line} column {column}", self.message)
            }
            (Some(line), None) => write!(f, "{} at line {line}", self.message),
            _ => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for YamlError {}

/// Read the one YAML document of `text` into a `Value`.
pub fn from_str(text: &str) -> Result<Value, YamlError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut builder = Builder::default();
    let mut parser = Parser::new_from_str(text);
    // The event stream is pulled one event at a time (not through `Parser::load`, which recurses natively with nesting and
    // would not stop at the first refused event).
    loop {
        let (event, mark) = parser
            .next_token()
            .map_err(|e| YamlError::at(scan_message(&e), *e.marker()))?;
        let end = matches!(event, Event::StreamEnd);
        builder.on_event(event, mark);
        if let Some(error) = builder.error.take() {
            return Err(error);
        }
        if end {
            break;
        }
    }
    Ok(builder.root.unwrap_or(Value::Null))
}

/// Read the one YAML document of UTF-8 `bytes`; an invalid sequence is an error at its byte position.
pub fn from_slice(bytes: &[u8]) -> Result<Value, YamlError> {
    match std::str::from_utf8(bytes) {
        Ok(text) => from_str(text),
        Err(e) => {
            let valid = e.valid_up_to();
            let prefix = &bytes[..valid];
            let line = prefix.iter().filter(|b| **b == b'\n').count() + 1;
            let line_start = prefix
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(0, |i| i + 1);
            let column = String::from_utf8_lossy(&prefix[line_start..])
                .chars()
                .count()
                + 1;
            Err(YamlError {
                message: format!("invalid UTF-8 at byte {valid}"),
                line: Some(line),
                column: Some(column),
            })
        }
    }
}

fn scan_message(error: &yaml_rust2::ScanError) -> String {
    error.info().to_owned()
}

// ── reading ───────────────────────────────────────────────────────────────────────────────────

enum Pending {
    Key,
    Name(String),
    Merge,
}

/// An open collection. `height` is the deepest nesting among the nodes placed in it so far (a scalar is 0, a collection one
/// more than its deepest child), so a finished collection knows its own depth without walking it.
enum Frame {
    Seq {
        items: Vec<Value>,
        anchor: usize,
        height: usize,
    },
    Map {
        map: Map<String, Value>,
        merges: Vec<Value>,
        pending: Pending,
        anchor: usize,
        height: usize,
    },
}

impl Frame {
    fn anchor(&self) -> usize {
        match self {
            Frame::Seq { anchor, .. } | Frame::Map { anchor, .. } => *anchor,
        }
    }
}

/// A finished anchored node with its nesting depth, so an alias is measured before it is copied.
struct Anchored {
    value: Value,
    depth: usize,
}

#[derive(Default)]
struct Builder {
    stack: Vec<Frame>,
    root: Option<Value>,
    documents: usize,
    nodes: usize,
    finished: HashMap<usize, Anchored>,
    error: Option<YamlError>,
}

enum Resolved {
    Null,
    Bool(bool),
    Int(i64),
    UInt(u64),
    Float(f64),
    Text,
}

fn resolve_plain(text: &str) -> Resolved {
    match Yaml::from_str(text) {
        Yaml::Null => Resolved::Null,
        Yaml::Boolean(flag) => Resolved::Bool(flag),
        Yaml::Integer(n) => Resolved::Int(n),
        Yaml::Real(real) => {
            if let Ok(n) = real.parse::<u64>() {
                return Resolved::UInt(n);
            }
            Resolved::Float(match real.as_str() {
                ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => f64::INFINITY,
                "-.inf" | "-.Inf" | "-.INF" => f64::NEG_INFINITY,
                ".nan" | ".NaN" | ".NAN" => f64::NAN,
                _ => real.parse::<f64>().unwrap_or(f64::NAN),
            })
        }
        _ => Resolved::Text,
    }
}

fn float_value(n: f64) -> Result<Value, String> {
    Number::from_f64(n)
        .map(Value::Number)
        .ok_or_else(|| "a NaN or infinite number cannot be held as a value".to_owned())
}

fn core_suffix(tag: &Tag) -> Result<&str, String> {
    if tag.handle == CORE_TAG_HANDLE
        && matches!(
            tag.suffix.as_str(),
            "str" | "int" | "float" | "bool" | "null" | "map" | "seq"
        )
    {
        return Ok(&tag.suffix);
    }
    Err(format!("unsupported tag {}{}", tag.handle, tag.suffix))
}

fn scalar_value(text: &str, style: TScalarStyle, tag: Option<&Tag>) -> Result<Value, String> {
    let plain = matches!(style, TScalarStyle::Plain);
    let Some(tag) = tag else {
        if !plain {
            return Ok(Value::String(text.to_owned()));
        }
        return match resolve_plain(text) {
            Resolved::Null => Ok(Value::Null),
            Resolved::Bool(flag) => Ok(Value::Bool(flag)),
            Resolved::Int(n) => Ok(Value::Number(n.into())),
            Resolved::UInt(n) => Ok(Value::Number(n.into())),
            Resolved::Float(n) => float_value(n),
            Resolved::Text => Ok(Value::String(text.to_owned())),
        };
    };
    let mismatch = |want: &str| format!("scalar {text:?} does not read as !!{want}");
    match core_suffix(tag)? {
        "str" => Ok(Value::String(text.to_owned())),
        "int" => match resolve_plain(text) {
            Resolved::Int(n) => Ok(Value::Number(n.into())),
            Resolved::UInt(n) => Ok(Value::Number(n.into())),
            Resolved::Float(n)
                if text
                    .trim_start_matches(['+', '-'])
                    .bytes()
                    .all(|b| b.is_ascii_digit()) =>
            {
                float_value(n)
            }
            _ => Err(mismatch("int")),
        },
        "float" => match resolve_plain(text) {
            Resolved::Int(n) => float_value(n as f64),
            Resolved::UInt(n) => float_value(n as f64),
            Resolved::Float(n) => float_value(n),
            _ => Err(mismatch("float")),
        },
        "bool" => match resolve_plain(text) {
            Resolved::Bool(flag) => Ok(Value::Bool(flag)),
            _ => Err(mismatch("bool")),
        },
        "null" => match resolve_plain(text) {
            Resolved::Null => Ok(Value::Null),
            _ => Err(mismatch("null")),
        },
        other => Err(format!("a scalar cannot be tagged !!{other}")),
    }
}

/// Resolve an already delimited plain scalar using the YAML value layer.
/// Callers that own a narrower grammar validate the lexeme before passing it here.
pub fn from_plain_scalar(text: &str) -> Result<Value, String> {
    scalar_value(text, TScalarStyle::Plain, None)
}

fn count_nodes(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(count_nodes).sum::<usize>(),
        Value::Object(map) => 1 + map.values().map(count_nodes).sum::<usize>(),
        _ => 1,
    }
}

impl Builder {
    fn fail(&mut self, message: impl Into<String>, mark: Marker) {
        if self.error.is_none() {
            self.error = Some(YamlError::at(message, mark));
        }
    }

    fn spend(&mut self, nodes: usize, mark: Marker) -> bool {
        self.nodes = self.nodes.saturating_add(nodes);
        if self.nodes > MAX_NODES {
            self.fail(
                format!("document expands to more than {MAX_NODES} nodes"),
                mark,
            );
            return false;
        }
        true
    }

    fn awaiting_key(&self) -> bool {
        matches!(
            self.stack.last(),
            Some(Frame::Map {
                pending: Pending::Key,
                ..
            })
        )
    }

    /// Whether a node `depth` deep still fits under the open collections.
    fn fits(&mut self, depth: usize, mark: Marker) -> bool {
        if self.stack.len() + depth > MAX_DEPTH {
            self.fail(format!("nesting deeper than {MAX_DEPTH}"), mark);
            return false;
        }
        true
    }

    /// Deliver a finished node `depth` deep to the open collection (or make it the root).
    fn place(&mut self, value: Value, depth: usize, mark: Marker) {
        if !self.fits(depth, mark) {
            return;
        }
        let Some(frame) = self.stack.last_mut() else {
            self.root = Some(value);
            return;
        };
        let failure = match frame {
            Frame::Seq { items, height, .. } => {
                items.push(value);
                *height = (*height).max(depth);
                None
            }
            Frame::Map {
                map,
                merges,
                pending,
                height,
                ..
            } => match std::mem::replace(pending, Pending::Key) {
                Pending::Name(name) => {
                    if map.contains_key(&name) {
                        Some(format!("duplicate mapping key {name:?}"))
                    } else {
                        map.insert(name, value);
                        *height = (*height).max(depth);
                        None
                    }
                }
                // A merged mapping's children become children of this one (one level less than the mapping; two less
                // than a sequence of mappings). Sources are kept in the order [`Builder::close_map`] lets the later one
                // win: one `<<` after another (a later `<<` wins), a `<<` sequence reversed (its earlier mapping wins).
                Pending::Merge => match value {
                    Value::Object(_) => {
                        merges.push(value);
                        *height = (*height).max(depth.saturating_sub(1));
                        None
                    }
                    Value::Array(items) if items.iter().all(Value::is_object) => {
                        merges.extend(items.into_iter().rev());
                        *height = (*height).max(depth.saturating_sub(2));
                        None
                    }
                    _ => Some("a << merge needs a mapping or a sequence of mappings".to_owned()),
                },
                Pending::Key => None,
            },
        };
        if let Some(message) = failure {
            self.fail(message, mark);
        }
    }

    /// A scalar or alias met while the open mapping waits for a key.
    fn take_key(&mut self, value: Value, mark: Marker) {
        let Value::String(name) = value else {
            self.fail("mapping keys must be strings", mark);
            return;
        };
        if let Some(Frame::Map { pending, .. }) = self.stack.last_mut() {
            *pending = Pending::Name(name);
        }
    }

    fn finish(&mut self, value: Value, depth: usize, anchor: usize, mark: Marker) {
        if anchor != 0 {
            self.finished.insert(
                anchor,
                Anchored {
                    value: value.clone(),
                    depth,
                },
            );
        }
        self.place(value, depth, mark);
    }

    fn open(&mut self, frame: Frame, tag: Option<&Tag>, want: &str, mark: Marker) {
        if self.awaiting_key() {
            self.fail("mapping keys must be strings", mark);
            return;
        }
        if let Some(tag) = tag {
            match core_suffix(tag) {
                Ok(suffix) if suffix == want => {}
                Ok(suffix) => {
                    self.fail(format!("a {want} cannot be tagged !!{suffix}"), mark);
                    return;
                }
                Err(message) => {
                    self.fail(message, mark);
                    return;
                }
            }
        }
        if !self.fits(1, mark) {
            return;
        }
        if self.spend(1, mark) {
            self.stack.push(frame);
        }
    }

    /// PyYAML's `flatten_mapping`: the merged keys come first, in the order their sources were taken, a later source
    /// overwriting the value of a key an earlier one gave; the explicit keys then overwrite in place or follow.
    fn close_map(&mut self, mark: Marker) {
        let Some(Frame::Map {
            map,
            merges,
            anchor,
            height,
            ..
        }) = self.stack.pop()
        else {
            self.fail("unbalanced mapping end", mark);
            return;
        };
        if merges.is_empty() {
            self.finish(Value::Object(map), 1 + height, anchor, mark);
            return;
        }
        let mut combined = Map::new();
        for source in merges {
            if !self.spend(count_nodes(&source), mark) {
                return;
            }
            if let Value::Object(source) = source {
                for (key, value) in source {
                    combined.insert(key, value);
                }
            }
        }
        for (key, value) in map {
            combined.insert(key, value);
        }
        self.finish(Value::Object(combined), 1 + height, anchor, mark);
    }
}

impl MarkedEventReceiver for Builder {
    fn on_event(&mut self, event: Event, mark: Marker) {
        if self.error.is_some() {
            return;
        }
        match event {
            Event::DocumentStart => {
                self.documents += 1;
                if self.documents > 1 {
                    self.fail("more than one document in the stream", mark);
                }
            }
            Event::Scalar(text, style, anchor, tag) => {
                if self.awaiting_key()
                    && tag.is_none()
                    && matches!(style, TScalarStyle::Plain)
                    && text == "<<"
                {
                    if let Some(Frame::Map { pending, .. }) = self.stack.last_mut() {
                        *pending = Pending::Merge;
                    }
                    return;
                }
                if !self.spend(1, mark) {
                    return;
                }
                let value = match scalar_value(&text, style, tag.as_ref()) {
                    Ok(value) => value,
                    Err(message) => {
                        self.fail(message, mark);
                        return;
                    }
                };
                if self.awaiting_key() {
                    if anchor != 0 {
                        self.finished.insert(
                            anchor,
                            Anchored {
                                value: value.clone(),
                                depth: 0,
                            },
                        );
                    }
                    self.take_key(value, mark);
                } else {
                    self.finish(value, 0, anchor, mark);
                }
            }
            Event::Alias(id) => {
                let Some(depth) = self.finished.get(&id).map(|anchored| anchored.depth) else {
                    let message = if self.stack.iter().any(|f| f.anchor() == id) {
                        "an alias refers to the node that contains it"
                    } else {
                        "an alias refers to an anchor that is not defined"
                    };
                    self.fail(message, mark);
                    return;
                };
                // Measured before the copy: an alias chain can stack anchors far past the cap in a small input.
                if !self.fits(depth, mark) {
                    return;
                }
                let value = self.finished[&id].value.clone();
                if !self.spend(count_nodes(&value), mark) {
                    return;
                }
                if self.awaiting_key() {
                    self.take_key(value, mark);
                } else {
                    self.place(value, depth, mark);
                }
            }
            Event::SequenceStart(anchor, tag) => {
                self.open(
                    Frame::Seq {
                        items: Vec::new(),
                        anchor,
                        height: 0,
                    },
                    tag.as_ref(),
                    "seq",
                    mark,
                );
            }
            Event::SequenceEnd => match self.stack.pop() {
                Some(Frame::Seq {
                    items,
                    anchor,
                    height,
                }) => self.finish(Value::Array(items), 1 + height, anchor, mark),
                _ => self.fail("unbalanced sequence end", mark),
            },
            Event::MappingStart(anchor, tag) => {
                let frame = Frame::Map {
                    map: Map::new(),
                    merges: Vec::new(),
                    pending: Pending::Key,
                    anchor,
                    height: 0,
                };
                self.open(frame, tag.as_ref(), "map", mark);
            }
            Event::MappingEnd => self.close_map(mark),
            Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => {}
        }
    }
}

// ── writing ───────────────────────────────────────────────────────────────────────────────────

/// Write `value` as block-style YAML, one line per scalar, two-space indent.
pub fn to_block_text(value: &Value) -> String {
    let mut out = String::new();
    match value {
        Value::Object(map) if !map.is_empty() => write_map(&mut out, map, 0, false),
        Value::Array(items) if !items.is_empty() => write_seq(&mut out, items, 0, false),
        scalar => {
            let text = inline(scalar);
            out.push_str(&text);
            out.push('\n');
            // A plain scalar as the whole document leaves the document open-ended; the earlier writer closed it with `...`.
            if !text.starts_with(['\'', '"', '[', '{']) {
                out.push_str("...\n");
            }
        }
    }
    out
}

fn pad(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push(' ');
    }
}

fn is_collection(value: &Value) -> bool {
    match value {
        Value::Object(map) => !map.is_empty(),
        Value::Array(items) => !items.is_empty(),
        _ => false,
    }
}

/// The longest key, as written (quotes included, in characters), the reader takes as an implicit key: `yaml-rust2` drops a
/// simple key candidate whose `:` is more than 1024 characters past its start.
const SIMPLE_KEY_LIMIT: usize = 1024;

fn write_map(out: &mut String, map: &Map<String, Value>, indent: usize, first_inline: bool) {
    for (index, (key, value)) in map.iter().enumerate() {
        if !(first_inline && index == 0) {
            pad(out, indent);
        }
        let key_text = string_text(key);
        if key_text.chars().count() > SIMPLE_KEY_LIMIT {
            // An explicit key: `? <key>` and the value after `:` on the next line, at the key's indent.
            out.push_str("? ");
            out.push_str(&key_text);
            out.push('\n');
            pad(out, indent);
        } else {
            out.push_str(&key_text);
        }
        out.push(':');
        match value {
            Value::Object(inner) if !inner.is_empty() => {
                out.push('\n');
                write_map(out, inner, indent + 2, false);
            }
            Value::Array(items) if !items.is_empty() => {
                out.push('\n');
                write_seq(out, items, indent, false);
            }
            scalar => {
                out.push(' ');
                out.push_str(&inline(scalar));
                out.push('\n');
            }
        }
    }
}

fn write_seq(out: &mut String, items: &[Value], indent: usize, first_inline: bool) {
    for (index, value) in items.iter().enumerate() {
        if !(first_inline && index == 0) {
            pad(out, indent);
        }
        out.push('-');
        if is_collection(value) {
            out.push(' ');
            match value {
                Value::Object(inner) => write_map(out, inner, indent + 2, true),
                Value::Array(inner) => write_seq(out, inner, indent + 2, true),
                _ => {}
            }
        } else {
            out.push(' ');
            out.push_str(&inline(value));
            out.push('\n');
        }
    }
}

fn inline(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number_text(number),
        Value::String(text) => string_text(text),
        Value::Array(_) => "[]".to_owned(),
        Value::Object(_) => "{}".to_owned(),
    }
}

fn number_text(number: &Number) -> String {
    if let Some(n) = number.as_i64() {
        n.to_string()
    } else if let Some(n) = number.as_u64() {
        n.to_string()
    } else {
        float_text(number.as_f64().unwrap_or(0.0))
    }
}

/// Python's `repr` spelling, as the earlier writer wrote floats: `{:?}` (shortest round trip, `1.0` for a whole number, an
/// exponent below 1e-4 and from 1e16 on, as `repr`), the exponent's mantissa given a `.0` and the exponent a sign and two
/// digits (`1.0e+21`, `1.5e-07`). Both this reader and a YAML 1.1 reader (whose float needs a `.` and a signed exponent)
/// take it as a float.
fn float_text(n: f64) -> String {
    let text = format!("{n:?}");
    let Some((mantissa, exponent)) = text.split_once('e') else {
        return text;
    };
    let (sign, digits) = match exponent.strip_prefix('-') {
        Some(digits) => ('-', digits),
        None => ('+', exponent),
    };
    let dot = if mantissa.contains('.') { "" } else { ".0" };
    format!("{mantissa}{dot}e{sign}{digits:0>2}")
}

/// Characters a single-quoted scalar cannot carry on one line, or that a reader may treat as a break or a nonprintable.
fn needs_escape(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{feff}' | '\u{2028}' | '\u{2029}')
        || (c as u32 & 0xfffe) == 0xfffe
        || (!c.is_ascii() && c.is_whitespace())
}

// A string is written plain only when three readers agree it is that string: the YAML grammar (it can stand as a plain
// scalar at all), this layer's own reader (`from_str`, YAML 1.2 core), and a YAML 1.1 reader (PyYAML's implicit resolvers,
// as the port this layer replaced had them in `compose.rs` `implicit_tag`), so files the earlier writer wrote plain stay
// plain and a 1.1 reader never turns a written string into a number, a boolean or a date.

/// The grammar: a plain scalar in block context (PyYAML's `analyze_scalar` rules for block plain, with every control,
/// non-ASCII space or line separator sent to a quoted form instead).
fn plain_grammar(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let second_is_space = chars.next().is_none_or(char::is_whitespace);
    if "#,[]{}&*!|>'\"%@`".contains(first) || ("-?:".contains(first) && second_is_space) {
        return false;
    }
    if text.starts_with("---") || text.starts_with("...") {
        return false;
    }
    if text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace) {
        return false;
    }
    !(text.chars().any(needs_escape)
        || text.contains(": ")
        || text.contains(" #")
        || text.ends_with(':'))
}

/// `[0-9_]*` over all of `text`.
fn digits_or_underscores(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_digit() || b == b'_')
}

/// `(?::[0-5]?[0-9])+` over all of `tail`.
fn sexagesimal_tail(tail: &str) -> bool {
    let Some(groups) = tail.strip_prefix(':') else {
        return false;
    };
    groups.split(':').all(|group| match group.as_bytes() {
        [digit] => digit.is_ascii_digit(),
        [tens, units] => (b'0'..=b'5').contains(tens) && units.is_ascii_digit(),
        _ => false,
    })
}

/// `[-+]?0b[0-1_]+ | [-+]?0[0-7_]+ | [-+]?(?:0|[1-9][0-9_]*) | [-+]?0x[0-9a-fA-F_]+ | [-+]?[1-9][0-9_]*(?::[0-5]?[0-9])+`
fn yaml11_int(text: &str) -> bool {
    let body = text.strip_prefix(['-', '+']).unwrap_or(text);
    let nonempty =
        |rest: &str, allowed: fn(u8) -> bool| !rest.is_empty() && rest.bytes().all(allowed);
    if body
        .strip_prefix("0b")
        .is_some_and(|rest| nonempty(rest, |b| matches!(b, b'0' | b'1' | b'_')))
    {
        return true;
    }
    if body
        .strip_prefix("0x")
        .is_some_and(|rest| nonempty(rest, |b| b.is_ascii_hexdigit() || b == b'_'))
    {
        return true;
    }
    if let Some(rest) = body.strip_prefix('0') {
        return rest.is_empty() || nonempty(rest, |b| matches!(b, b'0'..=b'7' | b'_'));
    }
    if !body.starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    match body.find(':') {
        None => digits_or_underscores(body),
        Some(at) => digits_or_underscores(&body[..at]) && sexagesimal_tail(&body[at..]),
    }
}

/// `(?:[eE][-+][0-9]+)?` over all of `rest`.
fn yaml11_exponent(rest: &str) -> bool {
    if rest.is_empty() {
        return true;
    }
    let Some(number) = rest
        .strip_prefix(['e', 'E'])
        .and_then(|tail| tail.strip_prefix(['-', '+']))
    else {
        return false;
    };
    !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
}

/// `[-+]?(?:[0-9][0-9_]*)\.[0-9_]*(?:[eE][-+][0-9]+)? | \.[0-9][0-9_]*(?:[eE][-+][0-9]+)?
/// | [-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+\.[0-9_]* | [-+]?\.(?:inf|Inf|INF) | \.(?:nan|NaN|NAN)`
fn yaml11_float(text: &str) -> bool {
    let body = text.strip_prefix(['-', '+']).unwrap_or(text);
    let signed = body.len() != text.len();
    if matches!(body, ".inf" | ".Inf" | ".INF")
        || (!signed && matches!(body, ".nan" | ".NaN" | ".NAN"))
    {
        return true;
    }
    let fraction_end = |rest: &str| {
        rest.find(|c: char| !(c.is_ascii_digit() || c == '_'))
            .unwrap_or(rest.len())
    };
    if let Some(rest) = body.strip_prefix('.') {
        return !signed
            && rest.starts_with(|c: char| c.is_ascii_digit())
            && yaml11_exponent(&rest[fraction_end(rest)..]);
    }
    let Some(dot) = body.find('.') else {
        return false;
    };
    let (whole, fraction) = (&body[..dot], &body[dot + 1..]);
    if !whole.starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    if digits_or_underscores(whole) {
        return yaml11_exponent(&fraction[fraction_end(fraction)..]);
    }
    whole.find(':').is_some_and(|at| {
        digits_or_underscores(&whole[..at])
            && sexagesimal_tail(&whole[at..])
            && digits_or_underscores(fraction)
    })
}

/// `[0-9]{4}-[0-9]{2}-[0-9]{2} | [0-9]{4}-[0-9][0-9]?-[0-9][0-9]?(?:[Tt]|[ \t]+)[0-9][0-9]?:[0-9]{2}:[0-9]{2}(?:\.[0-9]*)?
/// (?:[ \t]*(?:Z|[-+][0-9][0-9]?(?::[0-9]{2})?))?`
fn yaml11_timestamp(text: &str) -> bool {
    let b = text.as_bytes();
    let at_byte = |at: usize| b.get(at).copied();
    let take = |at: &mut usize, min: usize, max: usize| {
        let start = *at;
        while *at - start < max && at_byte(*at).is_some_and(|c| c.is_ascii_digit()) {
            *at += 1;
        }
        *at - start >= min
    };
    let mut at = 0;
    if !take(&mut at, 4, 4) || at_byte(at) != Some(b'-') {
        return false;
    }
    at += 1;
    let month = at;
    if !take(&mut at, 1, 2) || at_byte(at) != Some(b'-') {
        return false;
    }
    let month_len = at - month;
    at += 1;
    let day = at;
    if !take(&mut at, 1, 2) {
        return false;
    }
    if at == b.len() {
        return month_len == 2 && at - day == 2;
    }
    match at_byte(at) {
        Some(b'T' | b't') => at += 1,
        Some(b' ' | b'\t') => {
            while matches!(at_byte(at), Some(b' ' | b'\t')) {
                at += 1;
            }
        }
        _ => return false,
    }
    for (min, max) in [(1, 2), (2, 2)] {
        if !take(&mut at, min, max) || at_byte(at) != Some(b':') {
            return false;
        }
        at += 1;
    }
    if !take(&mut at, 2, 2) {
        return false;
    }
    if at_byte(at) == Some(b'.') {
        at += 1;
        while at_byte(at).is_some_and(|c| c.is_ascii_digit()) {
            at += 1;
        }
    }
    if at < b.len() {
        while matches!(at_byte(at), Some(b' ' | b'\t')) {
            at += 1;
        }
        match at_byte(at) {
            Some(b'Z') => at += 1,
            Some(b'-' | b'+') => {
                at += 1;
                if !take(&mut at, 1, 2) {
                    return false;
                }
                if at_byte(at) == Some(b':') {
                    at += 1;
                    if !take(&mut at, 2, 2) {
                        return false;
                    }
                }
            }
            _ => return false,
        }
    }
    at == b.len()
}

/// A YAML 1.1 reader takes the plain `text` as something other than a string: the implicit resolvers of PyYAML, tried for
/// the candidates its first character selects (bool `yes|Yes|YES|no|…|on|…|off|…|true|…|false|…`, null `~|null|Null|NULL|`,
/// int, float, timestamp, merge `<<`, value `=`). The `!`, `&`, `*` of the `yaml` resolver never pass [`plain_grammar`].
fn yaml11_implicit(text: &str) -> bool {
    let word = |words: &[&str]| words.contains(&text);
    let bool_words = [
        "yes", "Yes", "YES", "no", "No", "NO", "true", "True", "TRUE", "false", "False", "FALSE",
        "on", "On", "ON", "off", "Off", "OFF",
    ];
    match text.chars().next() {
        None => true,
        Some('y' | 'Y' | 'n' | 'N' | 't' | 'T' | 'f' | 'F' | 'o' | 'O') => {
            word(&bool_words) || word(&["null", "Null", "NULL"])
        }
        Some('-' | '+') => yaml11_float(text) || yaml11_int(text),
        Some('0'..='9') => yaml11_float(text) || yaml11_int(text) || yaml11_timestamp(text),
        Some('.') => yaml11_float(text),
        Some('<') => text == "<<",
        Some('~') => text == "~",
        Some('=') => text == "=",
        _ => false,
    }
}

fn plain_safe(text: &str) -> bool {
    plain_grammar(text) && !yaml11_implicit(text) && matches!(resolve_plain(text), Resolved::Text)
}

fn string_text(text: &str) -> String {
    if plain_safe(text) {
        text.to_owned()
    } else if text.chars().any(needs_escape) {
        double_quoted(text)
    } else {
        format!("'{}'", text.replace('\'', "''"))
    }
}

fn double_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if needs_escape(c) => {
                let code = c as u32;
                if code <= 0xff {
                    out.push_str(&format!("\\x{code:02x}"));
                } else if code <= 0xffff {
                    out.push_str(&format!("\\u{code:04x}"));
                } else {
                    out.push_str(&format!("\\U{code:08x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
