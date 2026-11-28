//! Native regex patterns with the match modes and error handling used by hint readers.

use std::sync::OnceLock;

use fancy_regex::{NoExpand, Regex, Replacer};

pub type Captures<'t> = fancy_regex::Captures<'t, str>;

pub struct Re {
    regex: Regex,
    start: OnceLock<Regex>,
    full: OnceLock<Regex>,
}

impl Re {
    pub fn new(pattern: &str) -> Self {
        Self::try_new(pattern).unwrap_or_else(|e| panic!("bad regex {pattern:?}: {e}"))
    }

    pub fn try_new(pattern: &str) -> fancy_regex::Result<Self> {
        Ok(Self {
            regex: Regex::new(pattern)?,
            start: OnceLock::new(),
            full: OnceLock::new(),
        })
    }

    fn anchored(&self, full: bool) -> fancy_regex::Result<Regex> {
        let end = if full { r"\z" } else { "" };
        Regex::new(&format!(r"\A(?:{}){end}", self.regex.as_str()))
    }

    fn at_start(&self) -> &Regex {
        self.start
            .get_or_init(|| self.anchored(false).expect("valid start pattern"))
    }

    fn whole(&self) -> &Regex {
        // Anchor the expression before matching so alternatives can retry against the end.
        self.full
            .get_or_init(|| self.anchored(true).expect("valid whole pattern"))
    }

    pub fn is_search(&self, text: &str) -> bool {
        self.regex.is_match(text).unwrap_or(false)
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.at_start().is_match(text).unwrap_or(false)
    }

    pub fn is_full(&self, text: &str) -> bool {
        self.whole().is_match(text).unwrap_or(false)
    }

    pub fn search<'t>(&self, text: &'t str) -> Option<Captures<'t>> {
        self.regex.captures(text).ok().flatten()
    }

    pub fn match_at_start<'t>(&self, text: &'t str) -> Option<Captures<'t>> {
        self.at_start().captures(text).ok().flatten()
    }

    pub fn fullmatch<'t>(&self, text: &'t str) -> Option<Captures<'t>> {
        self.whole().captures(text).ok().flatten()
    }

    /// Report engine errors to the cross-crate PII scanner.
    pub fn try_find_spans(&self, text: &str) -> Result<Vec<(usize, usize)>, String> {
        self.regex
            .find_iter(text)
            .map(|result| {
                result
                    .map(|m| (m.start(), m.end()))
                    .map_err(|e| e.to_string())
            })
            .collect()
    }

    pub fn finditer<'r, 't: 'r>(
        &'r self,
        text: &'t str,
    ) -> impl Iterator<Item = Captures<'t>> + 'r {
        self.regex.captures_iter(text).filter_map(Result::ok)
    }

    /// Collect the first capture when present in the pattern, or the whole match otherwise.
    pub fn findall(&self, text: &str) -> Vec<String> {
        let index = usize::from(self.regex.captures_len() > 1);
        self.finditer(text)
            .map(|c| group(&c, index).unwrap_or_default().to_string())
            .collect()
    }

    pub fn replace_with(
        &self,
        text: &str,
        replacement: impl FnMut(&Captures<'_>) -> String,
    ) -> String {
        self.replace_matches(text, replacement)
    }

    pub fn replace_literal(&self, text: &str, replacement: &str) -> String {
        self.replace_matches(text, NoExpand(replacement))
    }

    fn replace_matches(&self, text: &str, mut replacement: impl Replacer) -> String {
        // Keep the successful matches if the engine reports a match-time error during iteration.
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for captures in self.finditer(text) {
            let m = captures.get(0).unwrap();
            out.push_str(&text[last..m.start()]);
            replacement.replace_append(&captures, &mut out);
            last = m.end();
        }
        out.push_str(&text[last..]);
        out
    }

    /// Split on matched spans, keeping leading and trailing empty fields.
    pub fn split(&self, text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut last = 0;
        for captures in self.finditer(text) {
            let m = captures.get(0).unwrap();
            out.push(text[last..m.start()].to_string());
            last = m.end();
        }
        out.push(text[last..].to_string());
        out
    }

    pub(crate) fn capture_names(&self) -> impl Iterator<Item = Option<&str>> {
        self.regex.capture_names()
    }
}

pub fn group<'t>(captures: &Captures<'t>, index: usize) -> Option<&'t str> {
    captures.get(index).map(|m| m.as_str())
}

pub fn named<'t>(captures: &Captures<'t>, name: &str) -> Option<&'t str> {
    captures.name(name).map(|m| m.as_str())
}

/// Decode the pattern spelling used in archived tools, naming owners and bridge input.
pub(crate) fn legacy_pattern(source: &str) -> Result<Re, String> {
    let mut pattern = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut in_class = false;
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some('Z') if !in_class => pattern.push_str(r"\z"),
                next => {
                    pattern.push('\\');
                    pattern.extend(next);
                }
            },
            '[' if in_class => pattern.push_str(r"\["),
            '[' => {
                in_class = true;
                pattern.push('[');
                if chars.next_if_eq(&'^').is_some() {
                    pattern.push('^');
                }
                if chars.next_if_eq(&']').is_some() {
                    pattern.push_str(r"\]");
                }
            }
            ']' => {
                in_class = false;
                pattern.push(']');
            }
            '$' if !in_class => pattern.push_str(r"(?=\n?\z)"),
            _ => pattern.push(ch),
        }
    }
    // Report invalid inputs at decode time, including patterns invalid under the match wrappers.
    let compile = || {
        let mut re = Re::try_new(&pattern)?;
        re.start = OnceLock::from(re.anchored(false)?);
        re.full = OnceLock::from(re.anchored(true)?);
        Ok(re)
    };
    compile().map_err(|e: fancy_regex::Error| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::legacy_pattern;

    #[test]
    fn legacy_patterns_keep_their_input_dialect() {
        let pattern = legacy_pattern(r"(?i)^[][$]+a$").unwrap();
        assert!(pattern.is_search("][$A\n"));
        assert!(!pattern.is_full("][$A\n"));
        let pattern = legacy_pattern(r"\$\Z").unwrap();
        assert!(pattern.is_search("a$"));
        assert!(!pattern.is_search("a$\n"));
        assert!(legacy_pattern(r"[").is_err());
    }
}

/// Store a source pattern and compile it on first use.
#[macro_export]
#[doc(hidden)]
macro_rules! re_static {
    ($name:ident, $pattern:expr) => {
        #[allow(non_snake_case)]
        pub fn $name() -> &'static $crate::regex::Re {
            static CELL: std::sync::OnceLock<$crate::regex::Re> = std::sync::OnceLock::new();
            CELL.get_or_init(|| $crate::regex::Re::new($pattern))
        }
    };
}
