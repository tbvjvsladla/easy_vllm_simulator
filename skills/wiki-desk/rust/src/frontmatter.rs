//! Markdown frontmatter and the wiki's restricted YAML spelling.
use crate::{entries, number_text, trim, Object};
use agent_runtime_support::{
    serde_json::{self, Value},
    yaml,
};
use fancy_regex::Regex;
use std::fmt::Write;
use std::sync::LazyLock;

pub const UNCLOSED_ERROR: &str = "frontmatter 닫힘 구분선(---) 없음";

#[derive(Debug, PartialEq)]
pub enum Located<'a> {
    None,
    Unclosed,
    Found {
        raw: &'a str,
        body_start_line: usize,
    },
}

#[derive(Debug, PartialEq)]
pub enum Frontmatter<'a> {
    None,
    Error {
        raw: Option<&'a str>,
        error: String,
        body_start_line: usize,
    },
    Ok {
        raw: &'a str,
        data: Object,
        body_start_line: usize,
    },
}

pub fn locate(text: &str) -> Located<'_> {
    let delimiter = |line: &str| line.trim_end_matches([' ', '\t', '\r']) == "---";
    let mut lines = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .split_inclusive('\n');
    if !lines
        .next()
        .is_some_and(|line| delimiter(line.trim_end_matches('\n')))
    {
        return Located::None;
    }
    let mut bytes = 0;
    let source = text.strip_prefix('\u{feff}').unwrap_or(text);
    let start = source.find('\n').map_or(source.len(), |n| n + 1);
    for (i, line) in lines.enumerate() {
        if delimiter(line.trim_end_matches('\n')) {
            return Located::Found {
                raw: &source[start..start + bytes],
                body_start_line: i + 3,
            };
        }
        bytes += line.len();
    }
    Located::Unclosed
}

pub fn split_frontmatter(text: &str) -> Frontmatter<'_> {
    match locate(text) {
        Located::None => Frontmatter::None,
        Located::Unclosed => Frontmatter::Error {
            raw: None,
            error: UNCLOSED_ERROR.into(),
            body_start_line: 1,
        },
        Located::Found {
            raw,
            body_start_line,
        } => match try_parse_yaml(raw) {
            Ok(data) => Frontmatter::Ok {
                raw,
                data,
                body_start_line,
            },
            Err(error) => Frontmatter::Error {
                raw: Some(raw),
                error,
                body_start_line,
            },
        },
    }
}

pub fn body_text<'a>(text: &'a str, fm: &Frontmatter<'_>) -> &'a str {
    let line = match fm {
        Frontmatter::None => 1,
        Frontmatter::Error {
            body_start_line, ..
        }
        | Frontmatter::Ok {
            body_start_line, ..
        } => *body_start_line,
    };
    let mut lines = text.splitn(line, '\n');
    lines.nth(line - 1).unwrap_or("")
}

fn error(line: usize, detail: impl std::fmt::Display) -> String {
    format!("{line}행: {detail}")
}

fn space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}
fn flow_space(byte: u8) -> bool {
    space(byte) || byte == b'\n'
}
fn mapping_colon(bytes: &[u8], i: usize) -> bool {
    bytes[i] == b':' && bytes.get(i + 1).is_none_or(|next| space(*next))
}
fn has_colon(text: &str) -> bool {
    text.bytes()
        .enumerate()
        .any(|(i, _)| mapping_colon(text.as_bytes(), i))
}
fn seq(text: &str) -> bool {
    text.strip_prefix('-')
        .is_some_and(|tail| tail.is_empty() || tail.starts_with([' ', '\t']))
}

#[derive(Clone, Copy)]
struct Line<'a> {
    no: usize,
    indent: usize,
    text: &'a str,
    raw: &'a str,
}
struct Parser<'a> {
    lines: Vec<Line<'a>>,
    pos: usize,
    depth: usize,
}
impl<'a> Parser<'a> {
    fn next(&mut self) -> Option<Line<'a>> {
        while let Some(&line) = self.lines.get(self.pos) {
            if !trim(line.text).is_empty() && !line.text.starts_with('#') {
                return Some(line);
            }
            self.pos += 1;
        }
        None
    }

    fn map(&mut self, indent: usize) -> Result<Object, String> {
        let mut map = Object::new();
        while let Some(line) = self.next().filter(|line| line.indent >= indent) {
            if line.indent > indent {
                return Err(error(line.no, "예상치 못한 들여쓰기"));
            }
            if line.text.starts_with('\t') {
                return Err(error(line.no, "들여쓰기에 탭 사용 불가"));
            }
            if seq(line.text) {
                return Err(error(line.no, "매핑 안에 시퀀스 항목"));
            }
            if matches!(line.text, "---" | "...") {
                return Err(error(line.no, "멀티문서 미지원"));
            }
            let (key, rest) = key(line)?.ok_or_else(|| error(line.no, "'키: 값' 형식이 아님"))?;
            if map.contains_key(&key) {
                return Err(error(line.no, format!("중복 키: {key}")));
            }
            self.pos += 1;
            let value = if rest.is_empty() || rest.starts_with('#') {
                if self
                    .next()
                    .is_some_and(|next| next.indent == indent && seq(next.text))
                {
                    self.sequence(indent)?
                } else {
                    self.block(indent + 1, indent)?
                }
            } else {
                self.inline(rest, indent, line.no)?
            };
            map.insert(key, value);
        }
        Ok(map)
    }

    fn block(&mut self, min_indent: usize, parent: usize) -> Result<Value, String> {
        let Some(line) = self.next().filter(|line| line.indent >= min_indent) else {
            return Ok(Value::Null);
        };
        if self.depth == yaml::MAX_DEPTH {
            return Err(error(line.no, "YAML 중첩 한도 초과"));
        }
        self.depth += 1;
        let value = self.block_at(line, parent);
        self.depth -= 1;
        value
    }

    fn block_at(&mut self, line: Line<'a>, parent: usize) -> Result<Value, String> {
        if line.text.starts_with('\t') {
            return Err(error(line.no, "들여쓰기에 탭 사용 불가"));
        }
        if seq(line.text) {
            return self.sequence(line.indent);
        }
        if key(line)?.is_some() {
            return self.map(line.indent).map(Value::Object);
        }
        self.pos += 1;
        self.inline(line.text, parent, line.no)
    }

    fn sequence(&mut self, indent: usize) -> Result<Value, String> {
        let mut items = Vec::new();
        while let Some(line) = self.next().filter(|line| line.indent >= indent) {
            if line.indent > indent {
                return Err(error(line.no, "시퀀스 들여쓰기 불일치"));
            }
            if !seq(line.text) {
                break;
            }
            let rest = line.text[1..].trim_start_matches([' ', '\t']);
            let min_indent = if rest.is_empty() || rest.starts_with('#') {
                self.pos += 1;
                indent + 1
            } else {
                let virtual_indent = line.indent + line.text.len() - rest.len();
                self.lines[self.pos] = Line {
                    indent: virtual_indent,
                    text: rest,
                    ..line
                };
                virtual_indent
            };
            items.push(self.block(min_indent, indent)?);
        }
        Ok(Value::Array(items))
    }

    fn inline(&mut self, text: &str, parent: usize, line: usize) -> Result<Value, String> {
        match text.as_bytes().first().copied() {
            Some(b'&' | b'*' | b'!') => Err(error(line, "앵커·별칭·태그 미지원")),
            Some(ch @ (b'%' | b'@' | b'`')) => Err(error(
                line,
                format!("예약 문자 '{}'로 시작하는 값", char::from(ch)),
            )),
            Some(b'?') if text.as_bytes().get(1).is_none_or(|b| space(*b)) => {
                Err(error(line, "복합 키(?) 미지원"))
            }
            Some(b'|' | b'>') => self.scalar(text, parent, line).map(Value::String),
            Some(b'[' | b'{') => self.flow(text, parent, line),
            Some(b'"' | b'\'') => {
                let (value, tail) = quoted(text, line)?;
                if !trim(tail).is_empty() && !trim(tail).starts_with('#') {
                    return Err(error(line, "따옴표 스칼라 뒤 잔여 내용"));
                }
                Ok(Value::String(value))
            }
            _ => self.plain(text, parent, line),
        }
    }

    fn plain(&mut self, text: &str, parent: usize, line: usize) -> Result<Value, String> {
        let (head, mut closed) = comment(text);
        if has_colon(head) {
            return Err(error(line, "plain 값 안의 ': '는 따옴표 필요"));
        }
        let mut joined = String::new();
        while !closed {
            let mut next = self.lines[self.pos..]
                .iter()
                .skip_while(|line| trim(line.text).is_empty());
            let Some(next) = next
                .next()
                .filter(|line| line.indent > parent && !line.text.starts_with('#'))
            else {
                break;
            };
            let (part, trailing_comment) = comment(next.text);
            if has_colon(part) {
                return Err(error(next.no, "plain 연속 줄 안의 ': '"));
            }
            if joined.is_empty() {
                joined.push_str(head);
            }
            let blanks = next.no - 1 - self.pos;
            if blanks == 0 {
                joined.push(' ');
            } else {
                joined.push_str(&"\n".repeat(blanks));
            }
            joined.push_str(part);
            closed = trailing_comment;
            self.pos = next.no;
        }
        Ok(if joined.is_empty() {
            resolve_plain(head)
        } else {
            Value::String(joined)
        })
    }

    fn scalar(&mut self, header: &str, parent: usize, line: usize) -> Result<String, String> {
        static HEADER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^([|>])([-+]?)([1-9]?)([-+]?)([ \t]+#[^\r\n\x{2028}\x{2029}]*)?[ \t]*$")
                .unwrap()
        });
        let parts = HEADER
            .captures(header)
            .unwrap()
            .filter(|parts| parts[2].is_empty() || parts[4].is_empty())
            .ok_or_else(|| error(line, format!("블록 스칼라 헤더 오류: {header}")))?;
        let chomp = format!("{}{}", &parts[2], &parts[4]);
        let mut indent = parts[3].parse::<usize>().ok().map(|n| parent + n);
        let mut lines = Vec::new();
        while let Some(line) = self.lines.get(self.pos) {
            if trim(line.text).is_empty() {
                lines.push(indent.and_then(|n| line.raw.get(n..)).unwrap_or(""));
            } else {
                if indent.is_none() && line.indent <= parent {
                    break;
                }
                let n = *indent.get_or_insert(line.indent);
                if line.indent < n {
                    break;
                }
                lines.push(&line.raw[n..]);
            }
            self.pos += 1;
        }
        let end = lines
            .iter()
            .rposition(|s| !trim(s).is_empty())
            .map_or(0, |n| n + 1);
        let mut out = if &parts[1] == ">" {
            fold(&lines[..end])
        } else {
            lines[..end].join("\n")
        };
        let tail = match chomp.as_str() {
            "-" => 0,
            "+" => lines.len() - end + usize::from(end > 0),
            _ => usize::from(end > 0),
        };
        out.push_str(&"\n".repeat(tail));
        Ok(out)
    }

    fn flow(&mut self, text: &str, parent: usize, line: usize) -> Result<Value, String> {
        let mut joined = text.to_owned();
        while bracket_depth(&joined) > 0 {
            let next = self
                .lines
                .get(self.pos)
                .filter(|next| trim(next.text).is_empty() || next.indent > parent)
                .ok_or_else(|| error(line, "닫히지 않은 흐름 컬렉션"))?;
            joined.push('\n');
            joined.push_str(next.text);
            self.pos += 1;
        }
        let mut flow = Flow {
            source: &joined,
            rest: &joined,
            line,
            depth: self.depth,
        };
        let data = flow.value()?;
        flow.skip();
        if !flow.rest.is_empty() {
            return Err(error(line, "흐름 컬렉션 뒤 잔여 내용"));
        }
        Ok(data)
    }
}

pub fn try_parse_yaml(raw: &str) -> Result<Object, String> {
    let lines = raw
        .strip_suffix('\n')
        .unwrap_or(raw)
        .split('\n')
        .enumerate()
        .map(|(i, raw)| {
            let raw = raw.strip_suffix('\r').unwrap_or(raw);
            let text = raw.trim_start_matches(' ');
            Line {
                no: i + 1,
                indent: raw.len() - text.len(),
                raw,
                text,
            }
        })
        .collect();
    let mut parser = Parser {
        lines,
        pos: 0,
        depth: 0,
    };
    let Some(first) = parser.next() else {
        return Ok(Object::new());
    };
    if first.text.starts_with('%') {
        return Err(error(first.no, "디렉티브(%) 미지원"));
    }
    if first.indent != 0 {
        return Err(error(first.no, "최상위 들여쓰기는 0이어야 함"));
    }
    if matches!(key(first), Ok(None)) {
        return Err(error(first.no, "최상위는 매핑(키: 값)이어야 함"));
    }
    parser.map(0)
}

pub fn parse_yaml(raw: &str) -> Result<Object, String> {
    try_parse_yaml(raw).map_err(|why| format!("YAML 파싱 실패: {why}"))
}

fn key(line: Line<'_>) -> Result<Option<(String, &str)>, String> {
    let text = line.text;
    if text.starts_with(['"', '\'']) {
        let (value, tail) = quoted(text, line.no)?;
        let tail = tail.trim_start_matches([' ', '\t']);
        return Ok((tail.starts_with(':') && mapping_colon(tail.as_bytes(), 0))
            .then(|| (value, trim(&tail[1..]))));
    }
    if text.starts_with([
        '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '%', '@', '`', ',', '?',
    ]) {
        return Ok(None);
    }
    let bytes = text.as_bytes();
    for (i, c) in text.bytes().enumerate() {
        if c == b'#' && i > 0 && space(bytes[i - 1]) {
            break;
        }
        if mapping_colon(bytes, i) {
            let key = text[..i].trim_end_matches([' ', '\t']);
            if key.is_empty() {
                return Err(error(line.no, "빈 키"));
            }
            return Ok(Some((key.into(), trim(&text[i + 1..]))));
        }
    }
    Ok(None)
}

fn comment(text: &str) -> (&str, bool) {
    let at = text
        .bytes()
        .enumerate()
        .find(|(i, c)| *c == b'#' && (*i == 0 || space(text.as_bytes()[i - 1])));
    (trim(at.map_or(text, |(i, _)| &text[..i])), at.is_some())
}

pub fn resolve_plain(text: &str) -> Value {
    static DECIMAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)(?:[eE][-+]?[0-9]+)?$").unwrap()
    });
    let lexeme = match text {
        "" | "~" | "null" | "Null" | "NULL" => "null",
        "true" | "True" | "TRUE" | "false" | "False" | "FALSE" => text,
        _ if DECIMAL.is_match(text).unwrap() => text,
        _ => return Value::String(text.into()),
    };
    // The TS subset keeps unsafe decimal integers and overflowing floats as their source spelling.
    let result = yaml::from_plain_scalar(lexeme).ok();
    if let Some(value) = result {
        if let Some(n) = value.as_f64() {
            let integral_spelling = !lexeme.contains(['.', 'e', 'E']);
            if !integral_spelling || n.abs() <= 9_007_199_254_740_991.0 {
                if n == 0.0 && lexeme.starts_with('-') {
                    return Value::from(-0.0);
                }
                return value;
            }
        } else if !value.is_string() {
            return value;
        }
    }
    Value::String(text.into())
}

fn quoted(text: &str, line: usize) -> Result<(String, &str), String> {
    let quote = text.chars().next().unwrap();
    let mut chars = text[1..].char_indices().peekable();
    let mut out = String::new();
    while let Some((_, ch)) = chars.next() {
        if ch == quote {
            if quote == '\'' && chars.next_if(|(_, c)| *c == '\'').is_some() {
                out.push(ch);
                continue;
            }
            let end = chars.peek().map_or(text.len(), |(i, _)| i + 1);
            return Ok((out, &text[end..]));
        }
        if ch == '\n' {
            out.truncate(out.trim_end_matches([' ', '\t']).len());
            out.push(' ');
            while chars.next_if(|(_, c)| matches!(c, ' ' | '\t')).is_some() {}
        } else if ch == '\\' && quote == '"' {
            let e = chars.next().map(|(_, c)| c);
            let mapped = match e {
                Some('0') => '\0',
                Some('a') => '\x07',
                Some('b') => '\x08',
                Some('t' | '\t') => '\t',
                Some('n') => '\n',
                Some('v') => '\x0b',
                Some('f') => '\x0c',
                Some('r') => '\r',
                Some('e') => '\x1b',
                Some('N') => '\u{85}',
                Some('_') => '\u{a0}',
                Some('L') => '\u{2028}',
                Some('P') => '\u{2029}',
                Some(c @ (' ' | '"' | '/' | '\\')) => c,
                Some(c @ ('x' | 'u' | 'U')) => {
                    let width = match c {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let hex: String = chars.by_ref().take(width).map(|(_, c)| c).collect();
                    let invalid = || error(line, format!("잘못된 이스케이프 \\{c}{hex}"));
                    let code = u32::from_str_radix(&hex, 16)
                        .ok()
                        .filter(|_| {
                            hex.len() == width && hex.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                        .ok_or_else(invalid)?;
                    if (0xd800..=0xdbff).contains(&code) {
                        let mut next = chars.clone();
                        let low = match (next.next(), next.next()) {
                            (Some((_, '\\')), Some((_, 'u'))) => {
                                let hex: String = next.by_ref().take(4).map(|(_, c)| c).collect();
                                u32::from_str_radix(&hex, 16)
                                    .ok()
                                    .filter(|n| hex.len() == 4 && (0xdc00..=0xdfff).contains(n))
                            }
                            _ => None,
                        }
                        .ok_or_else(invalid)?;
                        chars = next;
                        char::from_u32(0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00)).unwrap()
                    } else {
                        char::from_u32(code).ok_or_else(invalid)?
                    }
                }
                other => {
                    return Err(error(
                        line,
                        format!(
                            "알 수 없는 이스케이프 \\{}",
                            other.map_or("undefined".into(), |c| c.to_string())
                        ),
                    ))
                }
            };
            out.push(mapped);
        } else {
            out.push(ch);
        }
    }
    Err(error(
        line,
        "닫히지 않은 따옴표(여러 줄 따옴표 스칼라 미지원)",
    ))
}

fn fold(lines: &[&str]) -> String {
    let mut out = String::new();
    let mut blanks = 0;
    let mut previous: Option<&str> = None;
    for &line in lines {
        if line.is_empty() {
            blanks += 1;
            continue;
        }
        if previous
            .is_some_and(|prev| prev.starts_with([' ', '\t']) || line.starts_with([' ', '\t']))
        {
            out.push_str(&"\n".repeat(blanks + 1));
        } else if previous.is_some() && blanks == 0 {
            out.push(' ');
        } else {
            out.push_str(&"\n".repeat(blanks));
        }
        out.push_str(line);
        previous = Some(line);
        blanks = 0;
    }
    out
}

fn bracket_depth(text: &str) -> i32 {
    let mut quote = None;
    let mut depth = 0;
    let mut chars = text.bytes().enumerate();
    while let Some((i, b)) = chars.next() {
        match quote {
            Some(b'"') if b == b'\\' => {
                chars.next();
            }
            Some(q) if q == b => quote = None,
            Some(_) => {}
            None => match b {
                b'#' if i == 0 || flow_space(text.as_bytes()[i - 1]) => {
                    chars.by_ref().find(|(_, b)| *b == b'\n');
                }
                b'"' | b'\'' => quote = Some(b),
                b'[' | b'{' => depth += 1,
                b']' | b'}' => depth -= 1,
                _ => {}
            },
        }
    }
    depth
}

struct Flow<'a> {
    source: &'a str,
    rest: &'a str,
    line: usize,
    depth: usize,
}

impl<'a> Flow<'a> {
    fn skip(&mut self) {
        loop {
            let before = self.rest;
            self.rest = before.trim_start_matches([' ', '\t', '\n']);
            let offset = self.source.len() - self.rest.len();
            if self.rest.starts_with('#')
                && (offset == 0 || flow_space(self.source.as_bytes()[offset - 1]))
            {
                self.rest = self.rest.find('\n').map_or("", |i| &self.rest[i..]);
            } else {
                break;
            }
        }
    }
    fn consume(&mut self, ch: char) -> bool {
        let Some(tail) = self.rest.strip_prefix(ch) else {
            return false;
        };
        self.rest = tail;
        true
    }
    fn quote(&mut self) -> Result<String, String> {
        let (value, rest) = quoted(self.rest, self.line)?;
        self.rest = rest;
        Ok(value)
    }
    fn plain(&mut self) -> Result<String, String> {
        let bytes = self.rest.as_bytes();
        let is_break = |b: u8| b",[]{}".contains(&b);
        let end = bytes
            .iter()
            .enumerate()
            .position(|(i, b)| {
                is_break(*b)
                    || (*b == b':'
                        && bytes
                            .get(i + 1)
                            .is_none_or(|n| flow_space(*n) || is_break(*n)))
                    || (*b == b'#' && i > 0 && flow_space(bytes[i - 1]))
            })
            .unwrap_or(bytes.len());
        let value = self.rest[..end]
            .split('\n')
            .map(trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        self.rest = &self.rest[end..];
        if value.is_empty() && !self.rest.starts_with(':') {
            return Err(error(self.line, "흐름 컬렉션의 빈 항목"));
        }
        Ok(value)
    }
    fn value(&mut self) -> Result<Value, String> {
        self.skip();
        match self.rest.as_bytes().first() {
            Some(b'"' | b'\'') => self.quote().map(Value::String),
            Some(b'&' | b'*' | b'!') => Err(error(self.line, "앵커·별칭·태그 미지원")),
            Some(&kind @ (b'[' | b'{')) => {
                if self.depth == yaml::MAX_DEPTH {
                    return Err(error(self.line, "YAML 중첩 한도 초과"));
                }
                self.depth += 1;
                let value = match kind {
                    b'[' => self.sequence().map(Value::Array),
                    _ => self.map().map(Value::Object),
                };
                self.depth -= 1;
                value
            }
            _ => self.plain().map(|s| resolve_plain(&s)),
        }
    }
    fn sequence(&mut self) -> Result<Vec<Value>, String> {
        self.consume('[');
        let mut items = Vec::new();
        loop {
            self.skip();
            if self.consume(']') {
                return Ok(items);
            }
            if self.rest.is_empty() {
                return Err(error(self.line, "닫히지 않은 '['"));
            }
            items.push(self.value()?);
            self.skip();
            if self.rest.starts_with(':') {
                return Err(error(self.line, "흐름 시퀀스 안 단일쌍 매핑 미지원"));
            }
            if !self.consume(',') && !self.rest.starts_with(']') {
                return Err(error(self.line, "흐름 시퀀스 구분자(,) 누락"));
            }
        }
    }
    fn map(&mut self) -> Result<Object, String> {
        self.consume('{');
        let mut map = Object::new();
        loop {
            self.skip();
            if self.consume('}') {
                return Ok(map);
            }
            let key = match self.rest.as_bytes().first() {
                None => return Err(error(self.line, "닫히지 않은 '{'")),
                Some(b'[' | b'{') => return Err(error(self.line, "흐름 매핑의 컬렉션 키 미지원")),
                Some(b'"' | b'\'') => self.quote()?,
                _ => self.plain()?,
            };
            if key.is_empty() {
                return Err(error(self.line, "빈 키"));
            }
            self.skip();
            let value = if self.consume(':') {
                self.skip();
                if self.rest.starts_with([',', '}']) {
                    Value::Null
                } else {
                    self.value()?
                }
            } else {
                Value::Null
            };
            if map.contains_key(&key) {
                return Err(error(self.line, format!("중복 키: {key}")));
            }
            map.insert(key, value);
            self.skip();
            if !self.consume(',') && !self.rest.starts_with('}') {
                return Err(error(self.line, "흐름 매핑 구분자(,) 누락"));
            }
        }
    }
}

fn emit_string(text: &str) -> String {
    let number_start = text.strip_prefix(['+', '-']).unwrap_or(text);
    let number_start = number_start.strip_prefix('.').unwrap_or(number_start);
    let lower = text.to_ascii_lowercase();
    let special = lower.strip_prefix(['+', '-']).unwrap_or(&lower);
    if text.is_empty()
        || trim(text) != text
        || text
            .chars()
            .next()
            .is_some_and(|c| "-?:,[]{}#&*!|>'\"%@`".contains(c))
        || text.chars().any(|c| {
            matches!(
                c,
                '\0'..='\x1f' | '\x7f' | '\u{85}' | '\u{2028}' | '\u{2029}' | '\u{feff}'
            )
        })
        || has_colon(text)
        || comment(text).1
        || number_start
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_digit)
        || matches!(
            lower.as_str(),
            "y" | "n" | "yes" | "no" | "on" | "off" | "true" | "false" | "null" | "~" | "=" | "<<"
        )
        || matches!(special, ".inf" | ".nan")
    {
        return serde_json::to_string(text)
            .unwrap()
            .replace('\u{85}', "\\u0085")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029");
    }
    text.into()
}

pub fn emit_yaml(object: &Object) -> String {
    let mut out = String::new();
    emit_map(object, 0, &mut out, false);
    out
}

fn emit_map(object: &Object, indent: usize, out: &mut String, compact: bool) {
    for (i, (key, value)) in entries(object).into_iter().enumerate() {
        if i > 0 || !compact {
            out.push_str(&" ".repeat(indent));
        }
        write!(out, "{}:", emit_string(key)).unwrap();
        emit_value(value, indent, out, false);
    }
}

fn emit_value(value: &Value, indent: usize, out: &mut String, sequence: bool) {
    match value {
        Value::Object(object) if !object.is_empty() => {
            out.push(if sequence { ' ' } else { '\n' });
            emit_map(object, indent + 2, out, sequence);
        }
        Value::Array(items) if !items.is_empty() => {
            out.push('\n');
            for item in items {
                write!(out, "{}-", " ".repeat(indent + 2)).unwrap();
                emit_value(item, indent + 2, out, true);
            }
        }
        value => {
            let text = match value {
                Value::String(text) => emit_string(text),
                Value::Number(number) => number_text(number),
                _ => value.to_string(),
            };
            writeln!(out, " {text}").unwrap();
        }
    }
}
