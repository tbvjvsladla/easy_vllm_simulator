//! Generic personal-data and credential patterns.

use std::sync::LazyLock;

use fancy_regex::Regex;

fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the patterns in this module are constants")
}

static PRIVATE_IPV4: LazyLock<Regex> = LazyLock::new(|| {
    compile(concat!(
        r"(?<![\p{L}\p{N}_])(?:192\.168\.|10\.\d{1,3}\.|172\.(?:1[6-9]|2\d|3[01])\.)\d{1,3}\.\d{1,3}",
        r"|(?<!==)(?<![\p{L}\p{N}_])(?:192\.168\.|10\.\d{1,3}\.|172\.(?:1[6-9]|2\d|3[01])\.)\d{1,3}"
    ))
});
static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"));
static ABS_OP_PATH: LazyLock<Regex> = LazyLock::new(|| compile(r"/(?:mnt|home)/[A-Za-z0-9._/-]+"));
static SPARK_HOST: LazyLock<Regex> = LazyLock::new(|| compile(r"spark-[0-9a-f]{3,}"));

/// Names of the generic patterns.
pub const GENERIC_PII_NAMES: [&str; 4] = ["private-ipv4", "email", "abs-op-path", "spark-host"];

/// The pattern of one name.
pub fn generic_pii(name: &str) -> Option<&'static Regex> {
    match name {
        "private-ipv4" => Some(&PRIVATE_IPV4),
        "email" => Some(&EMAIL),
        "abs-op-path" => Some(&ABS_OP_PATH),
        "spark-host" => Some(&SPARK_HOST),
        _ => None,
    }
}

/// All `(name, pattern)` pairs.
pub static GENERIC_PII: LazyLock<Vec<(&str, &Regex)>> = LazyLock::new(|| {
    GENERIC_PII_NAMES
        .iter()
        .filter_map(|n| Some((*n, generic_pii(n)?)))
        .collect()
});

/// Credential shapes that block a tag, beside the generic four.
pub static SECRETS: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        (
            "tailscale-ip",
            r"(?<![\d.])100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.\d{1,3}\.\d{1,3}",
        ),
        ("huggingface-token", r"hf_[A-Za-z0-9]{20,}"),
        (
            "github-token",
            r"(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})",
        ),
        ("nvidia-key", r"nvapi-[A-Za-z0-9_-]{20,}"),
        ("api-key", r"(?<![A-Za-z0-9])sk-[A-Za-z0-9_-]{20,}"),
        ("aws-key", r"(?<![A-Z0-9])AKIA[0-9A-Z]{16}"),
        ("google-key", r"AIza[A-Za-z0-9_-]{30,}"),
        ("slack-token", r"xox[a-z]-[A-Za-z0-9-]{10,}"),
        ("private-key", r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----"),
    ]
    .into_iter()
    .map(|(name, pattern)| (name, compile(pattern)))
    .collect()
});

/// Byte ranges and texts of every match.
pub fn matches<'t>(pattern: &Regex, text: &'t str) -> Vec<(usize, &'t str)> {
    // A match error is a backtracking limit on one line; report the whole line as matched so it blocks.
    pattern
        .find_iter(text)
        .map(|found| found.map_or((0, text), |m| (m.start(), m.as_str())))
        .collect()
}
