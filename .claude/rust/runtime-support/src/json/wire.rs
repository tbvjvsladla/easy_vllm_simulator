//! Reader for open JSON records that observe number spelling or escaped code points.
//! The document owns its index and decoded escapes. Views borrow the index and original input.

use crate::encoding::{self, DecodeError};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::ops::Range;

mod record;
pub use record::{push_json_str, EncodeError, Format, ProjectionError, Record};

// Limits of the existing state and CLI reader.
const MAX_DEPTH: usize = 9997;
const MAX_INT_DIGITS: usize = 4300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax {
        message: &'static str,
        line: usize,
        column: usize,
        position: usize,
        byte_offset: usize,
    },
    Encoding(DecodeError),
    DuplicateKey(Text<'static>),
    IntegerTooLong {
        digits: usize,
    },
    TooDeep {
        container: &'static str,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { message, line, column, position, .. } => {
                write!(f, "{message}: line {line} column {column} (char {position})")
            }
            Self::Encoding(error) => error.fmt(f),
            Self::DuplicateKey(key) => write!(
                f,
                "duplicate key {} in a JSON object",
                crate::repr_text::exact::repr_code_points(key.code_points(), 0)
            ),
            Self::IntegerTooLong { digits } => write!(
                f,
                "Exceeds the limit ({MAX_INT_DIGITS} digits) for integer string conversion: value has {digits} digits; use sys.set_int_max_str_digits() to increase the limit"
            ),
            Self::TooDeep { container } => write!(
                f,
                "RecursionError: maximum recursion depth exceeded while decoding a JSON {container} from a unicode string"
            ),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    pub fn is_value_error(&self) -> bool {
        !matches!(self, Self::TooDeep { .. })
    }
}

/// Decoded JSON text. Unescaped UTF-8 is borrowed. Code points are stored when the
/// source contains a lone surrogate escape or an undecodable stdin byte.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Text<'a>(Decoded<'a>);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Decoded<'a> {
    Utf8(Cow<'a, str>),
    CodePoints(Vec<u32>),
}

impl<'a> Text<'a> {
    /// Borrow a UTF-8 path, or preserve its undecodable bytes for a wire field.
    pub fn from_os_bytes(bytes: &'a [u8]) -> Self {
        Self::from_bytes(bytes, false)
    }

    pub fn as_str(&self) -> Option<&str> {
        match &self.0 {
            Decoded::Utf8(value) => Some(value),
            Decoded::CodePoints(_) => None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.code_points().next().is_none()
    }

    pub fn code_points(&self) -> impl Iterator<Item = u32> + Clone + '_ {
        let points = match &self.0 {
            Decoded::Utf8(_) => &[][..],
            Decoded::CodePoints(points) => points.as_slice(),
        };
        self.as_str()
            .unwrap_or("")
            .chars()
            .map(u32::from)
            .chain(points.iter().copied())
    }

    /// Borrow the ordinary UTF-8 bytes, allocating only to restore escaped OS bytes.
    pub fn to_os_bytes(&self) -> Result<Cow<'_, [u8]>, encoding::EncodeError> {
        if let Some(text) = self.as_str() {
            return Ok(Cow::Borrowed(text.as_bytes()));
        }
        encoding::encode_surrogateescaped(self.code_points()).map(Cow::Owned)
    }

    pub fn repr(&self) -> String {
        crate::repr_text::exact::repr_code_points(self.code_points(), 0)
    }

    pub fn into_owned(self) -> Text<'static> {
        Text(match self.0 {
            Decoded::Utf8(text) => Decoded::Utf8(Cow::Owned(text.into_owned())),
            Decoded::CodePoints(points) => Decoded::CodePoints(points),
        })
    }

    /// Append UTF-8 text to a wire string.
    pub fn push_str(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        match &mut self.0 {
            Decoded::Utf8(value) => value.to_mut().push_str(text),
            Decoded::CodePoints(points) => points.extend(text.chars().map(u32::from)),
        }
    }

    /// Append wire text, preserving any lone surrogate escapes.
    pub fn push_text(&mut self, text: &Text<'_>) {
        match text.as_str() {
            Some(text) => self.push_str(text),
            None => self.extend_code_points(text.code_points()),
        }
    }

    /// Append code points from an exact path or wire value, including lone surrogates.
    pub fn extend_code_points(&mut self, points: impl IntoIterator<Item = u32>) {
        for point in points {
            self.push(point);
        }
    }

    fn from_bytes(bytes: &'a [u8], surrogatepass: bool) -> Self {
        match std::str::from_utf8(bytes) {
            Ok(text) => Self(Decoded::Utf8(Cow::Borrowed(text))),
            Err(_) => Self(Decoded::CodePoints(
                decoded_points(bytes, surrogatepass).collect(),
            )),
        }
    }

    fn push_bytes(&mut self, bytes: &[u8], surrogatepass: bool) {
        if let Ok(text) = std::str::from_utf8(bytes) {
            self.push_str(text);
        } else {
            for point in decoded_points(bytes, surrogatepass) {
                self.push(point);
            }
        }
    }

    fn push(&mut self, point: u32) {
        match (&mut self.0, char::from_u32(point)) {
            (Decoded::Utf8(text), Some(scalar)) => text.to_mut().push(scalar),
            (Decoded::Utf8(text), None) => {
                let mut points: Vec<u32> = text.chars().map(u32::from).collect();
                points.push(point);
                self.0 = Decoded::CodePoints(points);
            }
            (Decoded::CodePoints(points), _) => points.push(point),
        }
    }
}

impl From<String> for Text<'static> {
    fn from(text: String) -> Self {
        Self(Decoded::Utf8(Cow::Owned(text)))
    }
}

impl Default for Text<'_> {
    fn default() -> Self {
        Self::from("")
    }
}

impl<'a> From<&'a str> for Text<'a> {
    fn from(text: &'a str) -> Self {
        Self(Decoded::Utf8(Cow::Borrowed(text)))
    }
}

impl Text<'static> {
    pub fn from_code_points(points: Vec<u32>) -> Self {
        match points
            .iter()
            .copied()
            .map(char::from_u32)
            .collect::<Option<String>>()
        {
            Some(text) => text.into(),
            None => Self(Decoded::CodePoints(points)),
        }
    }

    /// Return the encoded text if every character is a Unicode scalar value.
    pub fn into_utf8(self) -> Option<String> {
        match self.0 {
            Decoded::Utf8(text) => Some(text.into_owned()),
            Decoded::CodePoints(_) => None,
        }
    }
}

impl fmt::Display for Text<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use fmt::Write;
        if let Some(text) = self.as_str() {
            return f.write_str(text);
        }
        for point in self.code_points() {
            match char::from_u32(point) {
                Some(scalar) => f.write_char(scalar)?,
                None => write!(f, "\\u{point:04x}")?,
            }
        }
        Ok(())
    }
}

/// JSON number token, with integer and floating syntax kept distinct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Number<'a> {
    Integer(&'a str),
    Float(&'a str),
}

impl<'a> Number<'a> {
    pub fn lexeme(self) -> &'a str {
        match self {
            Self::Integer(text) | Self::Float(text) => text,
        }
    }
}

type NodeId = usize;

#[derive(Debug)]
enum Token<'a> {
    Null,
    Bool(bool),
    Number(Number<'a>),
    String(Text<'a>),
    Array(Vec<NodeId>),
    Object(Vec<(Text<'a>, NodeId)>),
}

#[derive(Debug)]
struct Node<'a> {
    span: Range<usize>,
    token: Token<'a>,
}

#[derive(Debug)]
pub struct Document<'a> {
    input: &'a [u8],
    nodes: Vec<Node<'a>>,
    root: NodeId,
}

impl Document<'_> {
    pub fn root(&self) -> Value<'_> {
        Value {
            document: self,
            id: self.root,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Value<'a> {
    document: &'a Document<'a>,
    id: NodeId,
}

#[derive(Clone, Copy, Debug)]
pub enum Kind<'a> {
    Null,
    Bool(bool),
    Number(Number<'a>),
    String(&'a Text<'a>),
    Array(Array<'a>),
    Object(Fields<'a>),
}

impl<'a> Value<'a> {
    pub fn raw(self) -> &'a [u8] {
        &self.document.input[self.document.nodes[self.id].span.clone()]
    }

    pub fn kind(self) -> Kind<'a> {
        match &self.document.nodes[self.id].token {
            Token::Null => Kind::Null,
            Token::Bool(flag) => Kind::Bool(*flag),
            Token::Number(number) => Kind::Number(*number),
            Token::String(text) => Kind::String(text),
            Token::Array(ids) => Kind::Array(Array(Some((self.document, ids)))),
            Token::Object(entries) => Kind::Object(Fields(Some((self.document, entries)))),
        }
    }

    pub fn as_object(self) -> Option<Fields<'a>> {
        match self.kind() {
            Kind::Object(fields) => Some(fields),
            _ => None,
        }
    }

    pub fn as_array(self) -> Option<Array<'a>> {
        match self.kind() {
            Kind::Array(items) => Some(items),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Array<'a>(Option<(&'a Document<'a>, &'a [NodeId])>);

impl<'a> Array<'a> {
    pub fn len(self) -> usize {
        self.0.map_or(0, |(_, ids)| ids.len())
    }

    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    pub fn get(self, index: usize) -> Option<Value<'a>> {
        let (document, ids) = self.0?;
        Some(Value {
            document,
            id: *ids.get(index)?,
        })
    }

    pub fn iter(self) -> impl Iterator<Item = Value<'a>> + 'a {
        self.0
            .into_iter()
            .flat_map(|(document, ids)| ids.iter().map(move |&id| Value { document, id }))
    }
}

type Entries<'a> = &'a [(Text<'a>, NodeId)];

#[derive(Clone, Copy, Debug, Default)]
pub struct Fields<'a>(Option<(&'a Document<'a>, Entries<'a>)>);

impl<'a> Fields<'a> {
    pub fn get(self, name: &str) -> Option<Value<'a>> {
        self.iter()
            .find_map(|(key, value)| (key.as_str() == Some(name)).then_some(value))
    }

    pub fn iter(self) -> impl Iterator<Item = (&'a Text<'a>, Value<'a>)> + 'a {
        self.0.into_iter().flat_map(|(document, entries)| {
            entries
                .iter()
                .map(move |(key, id)| (key, Value { document, id: *id }))
        })
    }
}

/// Keep first key position and last value, validating every occurrence.
pub fn from_str(input: &str) -> Result<Document<'_>, Error> {
    Reader::new(input.as_bytes(), false).read()
}

/// Refuse repeated keys when their object closes, after validating its values.
pub fn from_str_unique(input: &str) -> Result<Document<'_>, Error> {
    Reader::new(input.as_bytes(), true).read()
}

/// Refuse invalid UTF-8 before reading JSON.
pub fn from_slice(input: &[u8]) -> Result<Document<'_>, Error> {
    from_str(encoding::decode_utf8(input).map_err(Error::Encoding)?)
}

/// Read stdin with surrogateescape and preserve the original newlines.
pub fn from_stdin(input: &[u8]) -> Result<Document<'_>, Error> {
    Reader::new(input, false).read()
}

/// Decode a JSON document whose caller already validated the source text.
///
/// Only callers with a surrogatepass text contract need this entry point.
/// A raw surrogate stays a single code point, distinct from a JSON escape.
pub fn from_code_points(
    points: impl IntoIterator<Item = u32>,
    unique: bool,
) -> Result<Record, Error> {
    let mut input = Vec::new();
    for point in points {
        if let Some(scalar) = char::from_u32(point) {
            input.extend_from_slice(scalar.encode_utf8(&mut [0; 4]).as_bytes());
        } else {
            input.extend([
                (0xE0 | (point >> 12)) as u8,
                (0x80 | ((point >> 6) & 0x3F)) as u8,
                (0x80 | (point & 0x3F)) as u8,
            ]);
        }
    }
    let mut reader = Reader::new(&input, unique);
    reader.surrogatepass = true;
    reader
        .read()
        .map(|document| Record::decode(document.root()))
}

fn decoded_points(input: &[u8], surrogatepass: bool) -> impl Iterator<Item = u32> + '_ {
    let mut points = encoding::surrogateescaped(input).peekable();
    std::iter::from_fn(move || {
        let first = points.next()?;
        // The surrogateescape iterator emits exactly this three-byte
        // sequence for a surrogate encoded as UTF-8 with surrogatepass.
        if surrogatepass && first == 0xDCED {
            if let Some(second @ 0xDCA0..=0xDCBF) = points.peek().copied() {
                points.next();
                if let Some(third @ 0xDC80..=0xDCBF) = points.peek().copied() {
                    points.next();
                    return Some(0xD000 | ((second & 0x3F) << 6) | (third & 0x3F));
                }
            }
        }
        Some(first)
    })
}

struct Reader<'a> {
    input: &'a [u8],
    at: usize,
    nodes: Vec<Node<'a>>,
    unique: bool,
    surrogatepass: bool,
}

enum Container<'a> {
    Array(Vec<NodeId>),
    Object {
        entries: Vec<(Text<'a>, NodeId)>,
        key: Option<Text<'a>>,
    },
}

struct Frame<'a> {
    start: usize,
    container: Container<'a>,
}

impl<'a> Frame<'a> {
    fn closing(&self) -> u8 {
        match self.container {
            Container::Array(_) => b']',
            Container::Object { .. } => b'}',
        }
    }

    fn push(&mut self, id: NodeId) {
        match &mut self.container {
            Container::Array(items) => items.push(id),
            Container::Object { entries, key } => {
                entries.push((key.take().expect("a value follows its key"), id));
            }
        }
    }

    fn finish(self, unique: bool) -> Result<Token<'a>, Error> {
        match self.container {
            Container::Array(items) => Ok(Token::Array(items)),
            Container::Object { entries, .. } => Ok(Token::Object(settle(entries, unique)?)),
        }
    }
}

fn settle(
    entries: Vec<(Text<'_>, NodeId)>,
    unique: bool,
) -> Result<Vec<(Text<'_>, NodeId)>, Error> {
    if entries.len() < 2 {
        return Ok(entries);
    }
    let mut positions = HashMap::with_capacity(entries.len());
    let mut keep = Vec::with_capacity(entries.len());
    for (index, (key, id)) in entries.iter().enumerate() {
        let first = *positions.entry(key).or_insert(index);
        if first == index {
            keep.push(Some(*id));
        } else {
            if unique {
                return Err(Error::DuplicateKey(key.clone().into_owned()));
            }
            keep[first] = Some(*id);
            keep.push(None);
        }
    }
    Ok(entries
        .into_iter()
        .zip(keep)
        .filter_map(|((key, _), id)| id.map(|id| (key, id)))
        .collect())
}

impl<'a> Reader<'a> {
    fn new(input: &'a [u8], unique: bool) -> Self {
        Self {
            input,
            at: 0,
            nodes: Vec::new(),
            unique,
            surrogatepass: false,
        }
    }

    fn read(mut self) -> Result<Document<'a>, Error> {
        if self.input.starts_with("\u{feff}".as_bytes()) {
            return Err(self.syntax("Unexpected UTF-8 BOM (decode using utf-8-sig)", 0));
        }
        let mut stack = Vec::<Frame>::new();
        let mut completed = None;
        loop {
            self.skip_space();
            if let Some(id) = completed.take() {
                let Some(frame) = stack.last_mut() else {
                    if self.at != self.input.len() {
                        return Err(self.syntax("Extra data", self.at));
                    }
                    return Ok(Document {
                        input: self.input,
                        nodes: self.nodes,
                        root: id,
                    });
                };
                frame.push(id);
                if self.consume(frame.closing()) {
                    completed = Some(self.close(stack.pop().expect("the frame just closed"))?);
                } else {
                    self.expect(b',', "Expecting ',' delimiter")?;
                    self.prepare_element(frame)?;
                }
                continue;
            }

            let start = self.at;
            let container = match self.peek() {
                Some(b'[') => Container::Array(Vec::new()),
                Some(b'{') => Container::Object {
                    entries: Vec::new(),
                    key: None,
                },
                _ => {
                    let token = self.scalar()?;
                    completed = Some(self.store(start, token));
                    continue;
                }
            };
            let frame = Frame { start, container };
            if stack.len() == MAX_DEPTH {
                let container = if frame.closing() == b']' {
                    "array"
                } else {
                    "object"
                };
                return Err(Error::TooDeep { container });
            }
            self.at += 1;
            self.skip_space();
            if self.consume(frame.closing()) {
                completed = Some(self.close(frame)?);
            } else {
                stack.push(frame);
                self.prepare_element(stack.last_mut().expect("the frame just opened"))?;
            }
        }
    }

    fn prepare_element(&mut self, frame: &mut Frame<'a>) -> Result<(), Error> {
        self.skip_space();
        if let Container::Object { key, .. } = &mut frame.container {
            if self.peek() != Some(b'"') {
                return Err(
                    self.syntax("Expecting property name enclosed in double quotes", self.at)
                );
            }
            *key = Some(self.string()?);
            self.skip_space();
            self.expect(b':', "Expecting ':' delimiter")?;
        }
        Ok(())
    }

    fn close(&mut self, frame: Frame<'a>) -> Result<NodeId, Error> {
        let start = frame.start;
        let token = frame.finish(self.unique)?;
        Ok(self.store(start, token))
    }

    fn store(&mut self, start: usize, token: Token<'a>) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(Node {
            span: start..self.at,
            token,
        });
        id
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.at).copied()
    }

    fn consume(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, byte: u8, message: &'static str) -> Result<(), Error> {
        if self.consume(byte) {
            Ok(())
        } else {
            Err(self.syntax(message, self.at))
        }
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1;
        }
    }

    fn syntax(&self, message: &'static str, byte_offset: usize) -> Error {
        let mut position = 0;
        let mut line = 1;
        let mut column = 1;
        for point in decoded_points(&self.input[..byte_offset], self.surrogatepass) {
            position += 1;
            if point == u32::from('\n') {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        Error::Syntax {
            message,
            line,
            column,
            position,
            byte_offset,
        }
    }

    fn scalar(&mut self) -> Result<Token<'a>, Error> {
        let rest = &self.input[self.at..];
        let first = rest.first().copied();
        let literal = match first {
            Some(b'n') if rest.starts_with(b"null") => (4, Token::Null),
            Some(b't') if rest.starts_with(b"true") => (4, Token::Bool(true)),
            Some(b'f') if rest.starts_with(b"false") => (5, Token::Bool(false)),
            Some(b'N') if rest.starts_with(b"NaN") => (3, Token::Number(Number::Float("NaN"))),
            Some(b'I') if rest.starts_with(b"Infinity") => {
                (8, Token::Number(Number::Float("Infinity")))
            }
            Some(b'-') if rest.starts_with(b"-Infinity") => {
                (9, Token::Number(Number::Float("-Infinity")))
            }
            Some(b'"') => return self.string().map(Token::String),
            _ => return self.number().map(Token::Number),
        };
        self.at += literal.0;
        Ok(literal.1)
    }

    fn digits(&mut self) {
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
    }

    fn number(&mut self) -> Result<Number<'a>, Error> {
        let start = self.at;
        self.consume(b'-');
        let first_digit = self.at;
        match self.peek() {
            Some(b'0') => self.at += 1,
            Some(b'1'..=b'9') => self.digits(),
            _ => return Err(self.syntax("Expecting value", start)),
        }
        let digits = self.at - first_digit;
        let mut float = false;
        if self.peek() == Some(b'.') && matches!(self.input.get(self.at + 1), Some(b'0'..=b'9')) {
            self.at += 1;
            self.digits();
            float = true;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let mark = self.at;
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            let exponent = self.at;
            self.digits();
            if self.at == exponent {
                self.at = mark;
            } else {
                float = true;
            }
        }
        let lexeme =
            std::str::from_utf8(&self.input[start..self.at]).expect("number syntax is ASCII");
        if float {
            Ok(Number::Float(lexeme))
        } else if digits <= MAX_INT_DIGITS {
            Ok(Number::Integer(lexeme))
        } else {
            Err(Error::IntegerTooLong { digits })
        }
    }

    fn string(&mut self) -> Result<Text<'a>, Error> {
        let quote = self.at;
        self.at += 1;
        let mut decoded = None::<Text<'a>>;
        loop {
            let start = self.at;
            while matches!(self.peek(), Some(byte) if byte >= 0x20 && byte != b'"' && byte != b'\\')
            {
                self.at += 1;
            }
            let bytes = &self.input[start..self.at];
            if self.consume(b'"') {
                return Ok(match decoded {
                    Some(mut text) => {
                        text.push_bytes(bytes, self.surrogatepass);
                        text
                    }
                    None => Text::from_bytes(bytes, self.surrogatepass),
                });
            }
            if self.consume(b'\\') {
                let point = self.escape(quote)?;
                match &mut decoded {
                    Some(text) => {
                        text.push_bytes(bytes, self.surrogatepass);
                        text.push(point);
                    }
                    None => {
                        let mut text = Text::from_bytes(bytes, self.surrogatepass);
                        text.push(point);
                        decoded = Some(text);
                    }
                }
            } else {
                return Err(match self.peek() {
                    Some(_) => self.syntax("Invalid control character at", self.at),
                    None => self.syntax("Unterminated string starting at", quote),
                });
            }
        }
    }

    fn escape(&mut self, quote: usize) -> Result<u32, Error> {
        let backslash = self.at - 1;
        let Some(escape) = self.peek() else {
            return Err(self.syntax("Unterminated string starting at", quote));
        };
        self.at += 1;
        let point = match escape {
            b'"' | b'\\' | b'/' => escape,
            b'b' => 0x08,
            b'f' => 0x0C,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'u' => return self.unicode_escape(),
            _ => return Err(self.syntax("Invalid \\escape", backslash)),
        };
        Ok(u32::from(point))
    }

    fn unicode_escape(&mut self) -> Result<u32, Error> {
        let high = self.hex4(self.at)?;
        self.at += 4;
        if (0xD800..0xDC00).contains(&high)
            && self.at + 6 < self.input.len()
            && self.input[self.at..].starts_with(b"\\u")
        {
            let low = self.hex4(self.at + 2)?;
            if (0xDC00..0xE000).contains(&low) {
                self.at += 6;
                return Ok(0x10000 + ((high - 0xD800) << 10) + low - 0xDC00);
            }
        }
        Ok(high)
    }

    fn hex4(&self, start: usize) -> Result<u32, Error> {
        let invalid = || self.syntax("Invalid \\uXXXX escape", start - 1);
        if start + 4 >= self.input.len() {
            return Err(invalid());
        }
        self.input[start..start + 4]
            .iter()
            .try_fold(0, |value, &byte| {
                let digit = char::from(byte).to_digit(16).ok_or_else(invalid)?;
                Ok((value << 4) | digit)
            })
    }
}
