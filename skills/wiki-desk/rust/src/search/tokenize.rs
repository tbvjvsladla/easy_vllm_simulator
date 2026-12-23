use fancy_regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

// regex-syntax 0.8.11 has Unicode 16 categories. These are the additions to
// L ∪ N in Node 24's Unicode 17, obtained by comparing the two category tables.
const UNICODE_17_LETTERS_NUMBERS: &str = concat!(
    r"\u{88f}\u{c5c}\u{cdc}\u{a7ce}-\u{a7cf}\u{a7d2}\u{a7d4}\u{a7f1}",
    r"\u{10940}-\u{10959}\u{10ec5}-\u{10ec7}\u{11db0}-\u{11ddb}\u{11de0}-\u{11de9}",
    r"\u{16ea0}-\u{16eb8}\u{16ebb}-\u{16ed3}\u{16ff2}-\u{16ff6}\u{187f8}-\u{187ff}",
    r"\u{18d09}-\u{18d1e}\u{18d80}-\u{18df2}\u{1e6c0}-\u{1e6de}\u{1e6e0}-\u{1e6e2}",
    r"\u{1e6e4}-\u{1e6e5}\u{1e6e7}-\u{1e6ed}\u{1e6f0}-\u{1e6f4}\u{1e6fe}-\u{1e6ff}",
    r"\u{2b73a}-\u{2b73f}\u{2cea2}-\u{2cead}\u{323b0}-\u{33479}",
);

static RUNS: LazyLock<Regex> = LazyLock::new(|| {
    let word = format!(r"[\p{{L}}\p{{N}}{UNICODE_17_LETTERS_NUMBERS}--[\u{{ac00}}-\u{{d7a3}}]]+");
    Regex::new(&format!(
        r"([\u{{ac00}}-\u{{d7a3}}]+)|({word}(?:[_./-]{word})*)"
    ))
    .unwrap()
});

pub(crate) fn normalize(text: &str) -> String {
    text.nfkc().collect::<String>().to_lowercase()
}

pub fn tokenize(text: &str) -> Vec<String> {
    let normalized = normalize(text);
    tokens(&normalized).map(str::to_owned).collect()
}

pub(crate) fn tokens(text: &str) -> impl Iterator<Item = &str> {
    RUNS.captures_iter(text).flat_map(|captures| {
        let captures = captures.expect("regular token pattern");
        if let Some(hangul) = captures.get(1) {
            let run = hangul.as_str();
            // Every precomposed Hangul syllable occupies three UTF-8 bytes.
            let width = run.len().min(6);
            (0..=run.len() - width)
                .step_by(3)
                .map(|i| &run[i..i + width])
                .collect::<Vec<_>>()
        } else {
            let word = captures.get(2).unwrap().as_str();
            let mut parts = word.split(['_', '-', '.', '/']).peekable();
            let first = parts.next().unwrap();
            let joined = parts.peek().is_some();
            std::iter::once(first)
                .chain(parts)
                .filter(|part| part.encode_utf16().take(2).count() == 2)
                .chain(joined.then_some(word))
                .collect()
        }
    })
}

pub fn query_tokens(terms: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    terms
        .iter()
        .flat_map(|term| tokenize(term))
        .filter(|token| seen.insert(token.clone()))
        .collect()
}
