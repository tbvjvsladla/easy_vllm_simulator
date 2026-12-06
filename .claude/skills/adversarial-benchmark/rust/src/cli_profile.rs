//! Stream encodings for the campaign and budget launchers.

use agent_runtime_support::encoding::surrogateescaped;
use role_contract::pyprofile::{
    encode_error_message, EncodeFailure, Encoding, Errors, TextProfile,
};
use role_contract::topology::Frame;
use std::fmt::Write;
use std::path::Path;

pub(crate) fn encode_text(
    text: &str,
    encoding: Encoding,
    errors: Errors,
) -> Result<Vec<u8>, EncodeFailure> {
    if encoding == Encoding::Utf8 || text.is_ascii() {
        return Ok(text.as_bytes().to_vec());
    }
    encode_points(
        &text.chars().map(u32::from).collect::<Vec<_>>(),
        encoding,
        errors,
    )
}

pub(crate) fn encode_path(path: &Path, profile: &TextProfile) -> Result<Vec<u8>, EncodeFailure> {
    let bytes = path.as_os_str().as_encoded_bytes();
    if profile.stdout_errors == Errors::SurrogateEscape
        && (profile.stdout == Encoding::Utf8 || profile.filesystem == Encoding::Ascii)
    {
        return Ok(bytes.to_vec());
    }
    let points: Vec<_> = path_points(bytes, profile.filesystem).collect();
    encode_points(&points, profile.stdout, profile.stdout_errors)
}

fn path_points(bytes: &[u8], encoding: Encoding) -> impl Iterator<Item = u32> + '_ {
    let (utf8, ascii) = match encoding {
        Encoding::Utf8 => (bytes, &[][..]),
        Encoding::Ascii => (&[][..], bytes),
    };
    surrogateescaped(utf8).chain(ascii.iter().map(|&byte| {
        if byte.is_ascii() {
            u32::from(byte)
        } else {
            0xdc00 + u32::from(byte)
        }
    }))
}

fn encode_points(
    points: &[u32],
    encoding: Encoding,
    errors: Errors,
) -> Result<Vec<u8>, EncodeFailure> {
    let unencodable = |point| match encoding {
        Encoding::Ascii => point >= 128,
        Encoding::Utf8 => (0xd800..=0xdfff).contains(&point),
    };
    let raw_byte = |point| (0xdc80..=0xdcff).contains(&point);
    let mut output = Vec::with_capacity(points.len());
    for (index, &point) in points.iter().enumerate() {
        if !unencodable(point) {
            let mut buffer = [0; 4];
            let character = char::from_u32(point).expect("scalar");
            output.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
        } else if errors == Errors::BackslashReplace {
            let mut escape = String::new();
            push_escape(&mut escape, point);
            output.extend_from_slice(escape.as_bytes());
        } else if errors == Errors::SurrogateEscape && raw_byte(point) {
            output.push((point - 0xdc00) as u8);
        } else {
            let end = index
                + points[index..]
                    .iter()
                    .take_while(|&&point| {
                        unencodable(point)
                            && !(errors == Errors::SurrogateEscape && raw_byte(point))
                    })
                    .count();
            let reason = match encoding {
                Encoding::Ascii => "ordinal not in range(128)",
                Encoding::Utf8 => "surrogates not allowed",
            };
            return Err(EncodeFailure {
                encoding: encoding.name(),
                start: index,
                end,
                reason: reason.to_owned(),
                message: encode_error_message(encoding, points, index, end - 1),
            });
        }
    }
    Ok(output)
}

fn push_escape(out: &mut String, point: u32) {
    let _ = match point {
        0..=0xff => write!(out, "\\x{point:02x}"),
        0x100..=0xffff => write!(out, "\\u{point:04x}"),
        _ => write!(out, "\\U{point:08x}"),
    };
}

/// Display the filename with the traceback stream's backslash replacement policy.
pub(crate) fn push_frame(out: &mut String, frame: &Frame, filesystem: Encoding) {
    out.push_str("  File \"");
    for point in path_points(&frame.file, filesystem) {
        if let Some(character) = char::from_u32(point) {
            out.push(character);
        } else {
            push_escape(out, point);
        }
    }
    let _ = writeln!(out, "\", line {}, in {}", frame.line, frame.function);
    if !frame.code.is_empty() {
        let _ = writeln!(out, "    {}", frame.code);
    }
    if !frame.expr.is_empty() && frame.expr != frame.code {
        if let Some(at) = frame.code.find(frame.expr) {
            let start = frame.code[..at].chars().count();
            let width = frame.expr.chars().count();
            let _ = writeln!(out, "    {}{}", " ".repeat(start), "^".repeat(width));
        }
    }
}
