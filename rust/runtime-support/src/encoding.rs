//! Decode file and stream text with stable byte offsets in diagnostics.

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeReason {
    InvalidStart,
    InvalidContinuation,
    UnexpectedEnd,
    NonAscii,
}

impl fmt::Display for DecodeReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidStart => "invalid start byte",
            Self::InvalidContinuation => "invalid continuation byte",
            Self::UnexpectedEnd => "unexpected end of data",
            Self::NonAscii => "ordinal not in range(128)",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError {
    /// Byte range of the first undecodable sequence.
    pub range: Range<usize>,
    pub reason: DecodeReason,
    first_byte: u8,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let encoding = if self.reason == DecodeReason::NonAscii {
            "ascii"
        } else {
            "utf-8"
        };
        write!(f, "'{encoding}' codec can't decode ")?;
        let Range { start, end } = self.range;
        if end - start == 1 {
            write!(f, "byte 0x{:02x} in position {start}", self.first_byte)?;
        } else {
            write!(f, "bytes in position {start}-{}", end - 1)?;
        }
        write!(f, ": {}", self.reason)
    }
}

impl std::error::Error for DecodeError {}

pub fn decode_utf8(bytes: &[u8]) -> Result<&str, DecodeError> {
    std::str::from_utf8(bytes).map_err(|error| {
        let start = error.valid_up_to();
        let first_byte = bytes[start];
        let (end, reason) = match error.error_len() {
            None => (bytes.len(), DecodeReason::UnexpectedEnd),
            Some(length) if (0xC2..=0xF4).contains(&first_byte) => {
                (start + length, DecodeReason::InvalidContinuation)
            }
            Some(length) => (start + length, DecodeReason::InvalidStart),
        };
        DecodeError {
            range: start..end,
            reason,
            first_byte,
        }
    })
}

pub fn decode_ascii(bytes: &[u8]) -> Result<&str, DecodeError> {
    match bytes.iter().position(|byte| !byte.is_ascii()) {
        None => Ok(std::str::from_utf8(bytes).expect("ASCII is UTF-8")),
        Some(start) => Err(DecodeError {
            range: start..start + 1,
            reason: DecodeReason::NonAscii,
            first_byte: bytes[start],
        }),
    }
}

/// Strict UTF-8 with the universal newlines used by named text files.
pub fn decode_file_utf8(bytes: &[u8]) -> Result<Cow<'_, str>, DecodeError> {
    let text = decode_utf8(bytes)?;
    if bytes.contains(&b'\r') {
        Ok(Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n")))
    } else {
        Ok(Cow::Borrowed(text))
    }
}

/// Decode POSIX input with surrogateescape, mapping each undecodable byte to U+DC80..U+DCFF.
pub fn surrogateescaped(bytes: &[u8]) -> impl Iterator<Item = u32> + Clone + '_ {
    bytes.utf8_chunks().flat_map(|chunk| {
        chunk
            .valid()
            .chars()
            .map(u32::from)
            .chain(chunk.invalid().iter().map(|&byte| 0xDC00 + u32::from(byte)))
    })
}

/// The span of a surrogate sequence that cannot be encoded as POSIX bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodeError {
    pub start: usize,
    pub end: usize,
    pub first: u32,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { start, end, first } = *self;
        if end - start == 1 {
            write!(f, "'utf-8' codec can't encode character '\\u{first:04x}' in position {start}: surrogates not allowed")
        } else {
            write!(f, "'utf-8' codec can't encode characters in position {start}-{}: surrogates not allowed", end - 1)
        }
    }
}

impl std::error::Error for EncodeError {}

/// Encode a wire string for an OS path or a stream using surrogateescape.
pub fn encode_surrogateescaped(points: impl Iterator<Item = u32>) -> Result<Vec<u8>, EncodeError> {
    let mut bytes = Vec::new();
    let mut points = points.enumerate();
    while let Some((start, point)) = points.next() {
        if let Some(scalar) = char::from_u32(point) {
            bytes.extend_from_slice(scalar.encode_utf8(&mut [0; 4]).as_bytes());
        } else if (0xDC80..=0xDCFF).contains(&point) {
            bytes.push((point - 0xDC00) as u8);
        } else {
            let following = points.take_while(|(_, point)| (0xD800..=0xDFFF).contains(point));
            return Err(EncodeError {
                start,
                end: start + 1 + following.count(),
                first: point,
            });
        }
    }
    Ok(bytes)
}
