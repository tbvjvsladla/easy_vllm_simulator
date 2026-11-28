//! A code-point buffer for OS arguments and stream diagnostics that can
//! contain unpaired surrogates. Ordinary JSON uses the native wire text view.

use super::is_space_point;
use std::fmt;

/// Text built by the program is `Owned` (and grows in place); text fixed in the source is `Static`: converted once
/// per use site (see [`lit!`]) into a buffer that lives for the whole run - one per literal in the source, never one
/// per use - and copied by reference. Both read the same; writing to static text copies it first.
#[derive(Clone, Debug)]
enum Repr {
    Owned(Vec<u32>),
    Static(&'static [u32]),
}

#[derive(Clone)]
pub struct CodePointString(Repr);

impl fmt::Debug for CodePointString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("PyStr").field(&self.0).finish()
    }
}

impl Default for CodePointString {
    fn default() -> Self {
        CodePointString(Repr::Owned(Vec::new()))
    }
}

impl PartialEq for CodePointString {
    fn eq(&self, other: &Self) -> bool {
        let (left, right) = (self.points(), other.points());
        std::ptr::eq(left, right) || left == right
    }
}

impl Eq for CodePointString {}

fn is_surrogate(code_point: u32) -> bool {
    (0xD800..=0xDFFF).contains(&code_point)
}

impl CodePointString {
    pub fn new(text: &str) -> Self {
        // one code point per character, so the byte length is an upper bound: no regrowth while filling
        let mut points = Vec::with_capacity(text.len());
        points.extend(text.chars().map(u32::from));
        CodePointString(Repr::Owned(points))
    }

    /// The code points of text fixed in the source, in a buffer kept for the rest of the run. Called once per
    /// use site by [`lit!`]; not for text that varies.
    pub fn static_points(text: &str) -> &'static [u32] {
        Box::leak(
            text.chars()
                .map(u32::from)
                .collect::<Vec<u32>>()
                .into_boxed_slice(),
        )
    }

    pub fn from_static(points: &'static [u32]) -> Self {
        CodePointString(Repr::Static(points))
    }

    pub fn from_code_points(points: Vec<u32>) -> Self {
        CodePointString(Repr::Owned(points))
    }

    fn points(&self) -> &[u32] {
        match &self.0 {
            Repr::Owned(points) => points,
            Repr::Static(points) => points,
        }
    }

    /// The buffer for writing; shared text is copied first.
    fn owned(&mut self) -> &mut Vec<u32> {
        if let Repr::Static(points) = &self.0 {
            self.0 = Repr::Owned(points.to_vec());
        }
        match &mut self.0 {
            Repr::Owned(points) => points,
            Repr::Static(_) => unreachable!("made owned above"),
        }
    }

    /// `bytes.decode("utf-8", "surrogateescape")`: valid sequences decode normally and every byte of an
    /// invalid sequence becomes `U+DC00 + byte`.
    pub fn from_surrogateescape(bytes: &[u8]) -> Self {
        Self::from_code_points(super::surrogateescaped(bytes).collect())
    }

    pub fn code_points(&self) -> &[u32] {
        self.points()
    }

    pub fn is_empty(&self) -> bool {
        self.points().is_empty()
    }

    pub fn len(&self) -> usize {
        self.points().len()
    }

    pub fn push_str(&mut self, text: &str) {
        let points = self.owned();
        points.reserve(text.len());
        points.extend(text.chars().map(u32::from));
    }

    pub fn push_code_point(&mut self, code_point: u32) {
        self.owned().push(code_point);
    }

    pub fn push_py(&mut self, other: &CodePointString) {
        self.owned().extend_from_slice(other.points());
    }

    /// Compares with a Rust string without allocating.
    pub fn equals(&self, text: &str) -> bool {
        let points = self.points();
        if text.is_ascii() {
            // one code point per byte: compare lengths first, then without decoding
            return points.len() == text.len()
                && points
                    .iter()
                    .zip(text.bytes())
                    .all(|(&point, byte)| point == u32::from(byte));
        }
        points.iter().copied().eq(text.chars().map(u32::from))
    }

    /// `None` when the string holds a lone surrogate, which has no UTF-8 form.
    pub fn to_utf8(&self) -> Option<String> {
        self.points()
            .iter()
            .map(|&point| char::from_u32(point))
            .collect()
    }

    pub fn ends_with_code_point(&self, code_point: u32) -> bool {
        self.points().last() == Some(&code_point)
    }

    /// True when `strip()` would leave nothing: empty or whitespace only. `#[inline]` so the owner crates can compile this
    /// small predicate into their own loops (a codegen boundary only; the semantics are unchanged).
    #[inline]
    pub fn is_blank(&self) -> bool {
        self.points()
            .iter()
            .all(|&point| is_space_point(point))
    }

    /// Python `str.strip()` with no argument.
    pub fn strip(&self) -> CodePointString {
        let is_space = |point: &&u32| is_space_point(**point);
        let start = self
            .points()
            .iter()
            .position(|p| !is_space(&p))
            .unwrap_or(self.points().len());
        let end = self
            .points()
            .iter()
            .rposition(|p| !is_space(&p))
            .map_or(start, |last| last + 1);
        CodePointString::from_code_points(self.points()[start..end].to_vec())
    }

    /// Python `repr(str)`.
    pub fn repr(&self) -> String {
        crate::repr_text::exact::repr_code_points(self.points().iter().copied(), self.points().len())
    }

    /// Appends this string as a JSON string literal, as `json.dumps` writes it.
    ///
    /// With `ensure_ascii` every non-ASCII code point is `\uXXXX`-escaped (lone surrogates included), which is
    /// the default of `json.dumps`. Without it the text is copied as is, lone surrogates included; whether it
    /// can be written to a stream is decided by the stream encoder.
    pub fn write_json(&self, out: &mut CodePointString, ensure_ascii: bool) {
        out.push_code_point(0x22);
        for &point in self.points() {
            match point {
                0x22 => out.push_str("\\\""),
                0x5C => out.push_str("\\\\"),
                0x08 => out.push_str("\\b"),
                0x0C => out.push_str("\\f"),
                0x0A => out.push_str("\\n"),
                0x0D => out.push_str("\\r"),
                0x09 => out.push_str("\\t"),
                p if p < 0x20 => out.push_str(&format!("\\u{p:04x}")),
                p if ensure_ascii && !(0x20..0x7F).contains(&p) => push_ascii_escape(out, p),
                p => out.push_code_point(p),
            }
        }
        out.push_code_point(0x22);
    }

    /// `text.encode("utf-8", "surrogateescape")`: `U+DC80..U+DCFF` become the original bytes; any other lone
    /// surrogate fails like Python's `UnicodeEncodeError`.
    pub fn to_surrogateescape_bytes(&self) -> Result<Vec<u8>, EncodeFailure> {
        let mut bytes = Vec::with_capacity(self.points().len());
        let mut index = 0;
        while index < self.points().len() {
            let point = self.points()[index];
            if let Some(character) = char::from_u32(point) {
                let mut buffer = [0; 4];
                bytes.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
            } else if (0xDC80..=0xDCFF).contains(&point) {
                bytes.push((point - 0xDC00) as u8);
            } else {
                // CPython emits the leading escapable bytes of a surrogate run, then reports the rest of the run
                // (from the first character it cannot escape) as one error.
                let run_start = self.points()[..index]
                    .iter()
                    .rposition(|&p| !is_surrogate(p))
                    .map_or(0, |last| last + 1);
                let start = (run_start..index)
                    .find(|&k| !(0xDC80..=0xDCFF).contains(&self.points()[k]))
                    .unwrap_or(index);
                let end = index
                    + self.points()[index..]
                        .iter()
                        .take_while(|&&p| is_surrogate(p))
                        .count();
                return Err(EncodeFailure {
                    start,
                    end,
                    first: self.points()[start],
                });
            }
            index += 1;
        }
        Ok(bytes)
    }

    /// `text.encode("utf-8", "backslashreplace")`, which is how Python writes to `sys.stderr`.
    pub fn to_backslashreplace_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.points().len());
        for &point in self.points() {
            match char::from_u32(point) {
                Some(character) => {
                    let mut buffer = [0; 4];
                    bytes.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
                }
                None => bytes.extend_from_slice(format!("\\u{point:04x}").as_bytes()),
            }
        }
        bytes
    }
}

fn push_ascii_escape(out: &mut CodePointString, point: u32) {
    if point >= 0x10000 {
        let offset = point - 0x10000;
        out.push_str(&format!(
            "\\u{:04x}\\u{:04x}",
            0xD800 + (offset >> 10),
            0xDC00 + (offset & 0x3FF)
        ));
    } else {
        out.push_str(&format!("\\u{point:04x}"));
    }
}

/// A run of surrogates that cannot be written to a UTF-8 stream (`UnicodeEncodeError`).
///
/// `start..end` are indexes into the text being encoded, as in Python's message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodeFailure {
    pub start: usize,
    pub end: usize,
    pub first: u32,
}

impl EncodeFailure {
    /// `str(exception)`.
    pub fn message(&self) -> String {
        if self.end - self.start == 1 {
            format!(
                "'utf-8' codec can't encode character '\\u{:04x}' in position {}: surrogates not allowed",
                self.first, self.start
            )
        } else {
            format!(
                "'utf-8' codec can't encode characters in position {}-{}: surrogates not allowed",
                self.start,
                self.end - 1
            )
        }
    }
}

impl fmt::Display for EncodeFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "UnicodeEncodeError: {}", self.message())
    }
}
