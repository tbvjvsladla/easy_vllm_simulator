//! The header section of `email.parser.Parser().parsestr(text)` with the default `compat32` policy, and the `importlib.metadata` message adapter's
//! re-indentation of folded values (`textwrap.dedent`).
//!
//! Ported from CPython 3.12.3 `email/feedparser.py` (`BufferedSubFile`, `_parsegen`, `_parse_headers`), `email/_policybase.py` (`Compat32`) and
//! `importlib/metadata/_adapters.py`. Nothing is unfolded, decoded or normalized: a header value is the first line's text after its colon with leading
//! blanks removed, followed by the raw continuation lines (their line ends and leading blanks included), with trailing line ends removed. Only the
//! header section is read; the body does not influence any header.
//!
//! * Lines end at `\n`, `\r` or `\r\n` and keep their ends (`StringIO(newline='')`).
//! * A line belongs to the header section when it starts with `From `, with a space or tab, or has zero or more ASCII characters other than space,
//!   control characters, DEL and `:` before a `:`. The first line that does not (a blank line included) ends the section; a blank line is dropped,
//!   anything else is body. A non-ASCII first character (a byte-order mark, for example) therefore ends the section at once.
//! * `From ` on the first line is the envelope line and no header; as the last line of the section it ends parsing; elsewhere it is skipped. A
//!   continuation before any header, and a line starting with `:`, are skipped.

/// Lines with their original `\r\n`, `\r`, or `\n` terminators.
fn split_lines_keeping_ends(mut text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    while let Some(end) = text.find(['\r', '\n']) {
        let width = if text[end..].starts_with("\r\n") {
            2
        } else {
            1
        };
        let (line, rest) = text.split_at(end + width);
        lines.push(line);
        text = rest;
    }
    if !text.is_empty() {
        lines.push(text);
    }
    lines
}

fn is_header_section_line(line: &str) -> bool {
    if line.starts_with("From ") || line.starts_with([' ', '\t']) {
        return true;
    }
    let name_length = line
        .bytes()
        .take_while(|byte| matches!(byte, 0x21..=0x39 | 0x3b..=0x7e))
        .count();
    line.as_bytes().get(name_length) == Some(&b':')
}

/// The parsed headers of one message, in input order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeaderSection {
    headers: Vec<(String, String)>,
}

impl HeaderSection {
    /// Every value whose header name equals `name` ignoring ASCII case, in input order.
    pub fn get_all(&self, name: &str) -> Vec<String> {
        self.headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.clone())
            .collect()
    }

    pub fn entries(&self) -> &[(String, String)] {
        &self.headers
    }

    pub fn map_values(mut self, adapter: impl Fn(&str) -> String) -> Self {
        for (_, value) in &mut self.headers {
            *value = adapter(value);
        }
        self
    }
}

fn source_parse(group: &[&str]) -> (String, String) {
    let (name, first) = group[0]
        .split_once(':')
        .expect("a header line holds a colon");
    let mut value = first.trim_start_matches([' ', '\t']).to_owned();
    for line in &group[1..] {
        value.push_str(line);
    }
    value.truncate(value.trim_end_matches(['\r', '\n']).len());
    (name.to_owned(), value)
}

/// Read the header section of a UTF-8 message.
pub fn parse_header_section(text: &str) -> HeaderSection {
    let mut headers = Vec::new();
    let mut group = Vec::new();
    for line in split_lines_keeping_ends(text)
        .into_iter()
        .take_while(|line| is_header_section_line(line))
    {
        if line.starts_with([' ', '\t']) {
            if !group.is_empty() {
                group.push(line);
            }
            continue;
        }
        if !group.is_empty() {
            headers.push(source_parse(&group));
            group.clear();
        }
        if !line.starts_with("From ") && !line.starts_with(':') {
            group.push(line);
        }
    }
    if !group.is_empty() {
        headers.push(source_parse(&group));
    }
    HeaderSection { headers }
}

/// Remove the shared leading spaces and tabs of all nonblank lines.
fn dedent(text: &str) -> String {
    let lines: Vec<_> = text
        .split('\n')
        .map(|line| {
            if line.trim_matches([' ', '\t']).is_empty() {
                ""
            } else {
                line
            }
        })
        .collect();
    let margin = lines
        .iter()
        .filter(|line| !line.is_empty())
        .map(|line| &line[..line.len() - line.trim_start_matches([' ', '\t']).len()])
        .reduce(|left, right| {
            let width = left
                .bytes()
                .zip(right.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            &left[..width]
        })
        .unwrap_or_default();
    lines
        .iter()
        .map(|line| line.strip_prefix(margin).unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Re-indent folded metadata values without changing single-line values.
pub fn redent(value: &str) -> String {
    if value.contains('\n') {
        dedent(&format!("        {value}"))
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(text: &str) -> HeaderSection {
        parse_header_section(text)
    }

    fn values(section: &HeaderSection, name: &str) -> Vec<String> {
        section.get_all(name)
    }

    #[test]
    fn values_keep_continuation_lines_raw_and_names_match_ignoring_case_in_order() {
        let parsed = section(
            "Name: vllm\nVERSION:\t 0.32.0\nrequires-dist: a\n  b\nRequires-Dist: c\n\nbody: x\n",
        );
        assert_eq!(values(&parsed, "Name"), ["vllm"]);
        assert_eq!(values(&parsed, "Version"), ["0.32.0"]);
        // the continuation keeps its leading blanks and the line end that separates it; only the final end is removed
        assert_eq!(values(&parsed, "Requires-Dist"), ["a\n  b", "c"]);
        assert!(values(&parsed, "body").is_empty());
    }

    #[test]
    fn line_ends_are_lf_cr_or_crlf_and_the_value_keeps_the_ones_inside() {
        let parsed = section("A: 1\r\n 2\rB: 3\n\r\nC: no");
        assert_eq!(values(&parsed, "A"), ["1\r\n 2"]);
        assert_eq!(values(&parsed, "B"), ["3"]);
        assert!(values(&parsed, "C").is_empty());
        let lines: Vec<usize> = split_lines_keeping_ends("a\r\nb\rc\nd")
            .iter()
            .map(|line| line.len())
            .collect();
        assert_eq!(lines, [3, 2, 2, 1]);
    }

    #[test]
    fn a_non_header_first_line_ends_the_section_and_a_byte_order_mark_is_such_a_line() {
        assert!(section("\u{feff}Name: vllm\nVersion: 1\n")
            .entries()
            .is_empty());
        assert!(section("not a header\nName: vllm\n").entries().is_empty());
        assert!(section("Na me: x\nName: y\n").entries().is_empty());
        let parsed = section("Name: vllm\nstray line without colon\nVersion: 1\n");
        assert_eq!(values(&parsed, "Name"), ["vllm"]);
        assert!(values(&parsed, "Version").is_empty());
        // `:` inside the name class position: a colon-first line is skipped, the section goes on
        let parsed = section(": nameless\nName: vllm\n");
        assert_eq!(values(&parsed, "Name"), ["vllm"]);
    }

    #[test]
    fn envelope_lines_and_leading_continuations_follow_the_feed_parser() {
        let parsed = section("From x@y Mon\nName: vllm\n");
        assert_eq!(parsed.entries().len(), 1);
        let parsed = section("Name: vllm\nFrom x@y Mon\nVersion: 1\n");
        assert_eq!(values(&parsed, "Version"), ["1"]);
        // a `From ` line that is the last line of the section ends parsing and is body
        let parsed = section("Name: vllm\nVersion: 1\nFrom x@y Mon\n");
        assert_eq!(parsed.entries().len(), 2);
        // a continuation before any header is ignored, and it does not attach to the header after it
        let parsed = section("  orphan\nName: vllm\n");
        assert_eq!(values(&parsed, "Name"), ["vllm"]);
        let parsed = section("Name: a\nFrom b\n c\nVersion: 1\n");
        assert_eq!(values(&parsed, "Name"), ["a"]);
    }

    #[test]
    fn dedent_follows_textwrap() {
        let dedent_text = |text: &str| dedent(text);
        assert_eq!(dedent_text("  hello\n    world\n"), "hello\n  world\n");
        assert_eq!(dedent_text("  hello\n\tworld"), "  hello\n\tworld");
        assert_eq!(dedent_text("  a\n   \n  b"), "a\n\nb");
        assert_eq!(dedent_text("\n\n"), "\n\n");
        assert_eq!(dedent_text("    a\n  b\n      c"), "  a\nb\n    c");
        assert_eq!(dedent_text(""), "");
    }

    #[test]
    fn the_installed_adapter_dedents_only_values_with_a_line_feed() {
        let redent_text = |text: &str| redent(text);
        assert_eq!(redent_text("plain value"), "plain value");
        assert_eq!(redent_text(""), "");
        // a value folded with eight spaces comes out flush
        assert_eq!(redent_text("a\n        b"), "a\nb");
        // a differently indented continuation leaves the first line indented by the difference
        assert_eq!(redent_text("a\n    b"), "    a\nb");
    }
}
