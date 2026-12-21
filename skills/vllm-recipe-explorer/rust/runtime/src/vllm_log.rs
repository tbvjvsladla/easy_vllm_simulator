//! `parse_vllm_log.py`: the memory breakdown of a vLLM serving log.
//!
//! `parse_log(text)` searches a fixed set of case-insensitive patterns (preferred forms before fallbacks, the first match of each),
//! converts the numbers (a comma-grouped number is `float(s.replace(",", ""))`, the token count `int(...)`) and returns twelve
//! fields and `raw_matched` in the original's order. A match whose number cannot be converted raises (`ValueError`, including the
//! interpreter's limit of 4300 digits for an integer text); no failed conversion becomes `None`, and a missing line is `None`.
//!
//! The patterns are the original's fixed source patterns, not a general regular-expression interface. They are matched by a small
//! backtracking matcher over code points with the semantics of CPython's `re` for exactly what they use: `IGNORECASE` on a Unicode
//! string (an ASCII letter also matches the characters that lower-case to it or are folded with it: `İ` and `ı` for `i`, `ſ` for `s`,
//! the Kelvin sign for `k`), `\s` as `str.isspace`, `\d` as the Unicode decimal digits, `\b` between a word character
//! (alphanumeric or `_`) and anything else, and `.` as any character but a line feed. Rust's own regular expressions are not assumed
//! to agree with these (their Unicode version and word rules differ), and the common package provides the character predicates.

use agent_runtime_support::decimal;

use crate::error::{Error, ErrorKind};
use crate::model_dyn::{json_float, json_int, json_text};
use crate::operation_record::{integer, Members, ObjectFields};
use crate::pyexpr::Res;
use agent_runtime_support::decimal::{float_from_points, int_from_points};
use agent_runtime_support::json::wire::{Record, Text};
use agent_runtime_support::serde_json::{Map, Value};
use num_bigint::BigInt;

/// The module name the original is known by.
pub const MODULE: &str = "parse_vllm_log";
/// `_NUM` and `_GIB`: the source's two building blocks, as text (this owner's canonical constants).
pub const NUM: &str = r"([\d,]+(?:\.\d+)?)";
pub const GIB: &str = r"\s*Gi?B";

// ── the matcher ──────────────────────────────────────────────────────────────────────────────────

#[derive(Clone)]
enum ClassItem {
    Digit,
    Char(char),
}

#[derive(Clone)]
enum Atom {
    Literal(char),
    Space,
    Digit,
    Any,
    Class(Vec<ClassItem>),
    /// `(?:a|b)`: alternatives, each a sequence.
    Group(Vec<Vec<Item>>),
    Boundary,
    CaptureStart,
    CaptureEnd,
}

#[derive(Clone)]
struct Item {
    atom: Atom,
    min: usize,
    max: usize,
    lazy: bool,
}

const MANY: usize = usize::MAX;

fn once(atom: Atom) -> Item {
    Item {
        atom,
        min: 1,
        max: 1,
        lazy: false,
    }
}

fn repeated(atom: Atom, min: usize, max: usize, lazy: bool) -> Item {
    Item {
        atom,
        min,
        max,
        lazy,
    }
}

/// A literal text, one item per character.
fn text(literal: &str) -> Vec<Item> {
    literal.chars().map(|c| once(Atom::Literal(c))).collect()
}

fn spaces() -> Item {
    repeated(Atom::Space, 1, MANY, false)
}

fn maybe_spaces() -> Item {
    repeated(Atom::Space, 0, MANY, false)
}

fn join(parts: Vec<Vec<Item>>) -> Vec<Item> {
    parts.into_iter().flatten().collect()
}

/// `\s+` between the words of a phrase: `"a b c"` is `a\s+b\s+c`.
fn phrase(words: &str) -> Vec<Item> {
    let mut items = Vec::new();
    for (position, word) in words.split(' ').enumerate() {
        if position > 0 {
            items.push(spaces());
        }
        items.extend(text(word));
    }
    items
}

/// `_NUM`: `([\d,]+(?:\.\d+)?)`, the number in group 1.
fn number() -> Vec<Item> {
    vec![
        once(Atom::CaptureStart),
        repeated(
            Atom::Class(vec![ClassItem::Digit, ClassItem::Char(',')]),
            1,
            MANY,
            false,
        ),
        repeated(
            Atom::Group(vec![vec![
                once(Atom::Literal('.')),
                repeated(Atom::Digit, 1, MANY, false),
            ]]),
            0,
            1,
            false,
        ),
        once(Atom::CaptureEnd),
    ]
}

/// `_GIB`: `\s*Gi?B`.
fn gib() -> Vec<Item> {
    vec![
        maybe_spaces(),
        once(Atom::Literal('g')),
        repeated(Atom::Literal('i'), 0, 1, false),
        once(Atom::Literal('b')),
    ]
}

/// What `IGNORECASE` makes a pattern character match: the character, the characters whose lower case it is, and the characters
/// CPython folds with it (`i`/`ı`, `s`/`ſ`; the Kelvin sign and `İ` lower-case to `k` and `i`).
fn literal_matches(pattern: char, found: u32) -> bool {
    let Some(found) = char::from_u32(found) else {
        return false;
    };
    if pattern.is_ascii_alphabetic() {
        let lower = pattern.to_ascii_lowercase();
        if found.to_ascii_lowercase() == lower && found.is_ascii() {
            return true;
        }
        return match lower {
            'i' => matches!(found, '\u{130}' | '\u{131}'),
            's' => found == '\u{17f}',
            'k' => found == '\u{212a}',
            _ => false,
        };
    }
    found == pattern
}

fn class_matches(items: &[ClassItem], found: u32) -> bool {
    items.iter().any(|item| match item {
        ClassItem::Digit => char::from_u32(found).is_some_and(decimal::is_decimal),
        ClassItem::Char(c) => found == u32::from(*c),
    })
}

type Captures = (Option<usize>, Option<usize>);

struct Matcher<'t> {
    text: &'t [u32],
}

impl Matcher<'_> {
    fn single(&self, atom: &Atom, at: usize) -> bool {
        let Some(&found) = self.text.get(at) else {
            return false;
        };
        match atom {
            Atom::Literal(c) => literal_matches(*c, found),
            Atom::Space => char::from_u32(found).is_some_and(char::is_whitespace),
            Atom::Digit => char::from_u32(found).is_some_and(decimal::is_decimal),
            Atom::Any => found != u32::from('\n'),
            Atom::Class(items) => class_matches(items, found),
            _ => false,
        }
    }

    fn is_word_at(&self, at: usize) -> bool {
        self.text.get(at).is_some_and(|&c| {
            char::from_u32(c)
                .is_some_and(|character| character == '_' || character.is_alphanumeric())
        })
    }

    fn run(
        &self,
        items: &[Item],
        pos: usize,
        caps: &mut Captures,
        done: &mut dyn FnMut(usize, &mut Captures) -> bool,
    ) -> bool {
        let Some((item, rest)) = items.split_first() else {
            return done(pos, caps);
        };
        match &item.atom {
            Atom::CaptureStart => {
                let saved = caps.0;
                caps.0 = Some(pos);
                if self.run(rest, pos, caps, done) {
                    return true;
                }
                caps.0 = saved;
                false
            }
            Atom::CaptureEnd => {
                let saved = caps.1;
                caps.1 = Some(pos);
                if self.run(rest, pos, caps, done) {
                    return true;
                }
                caps.1 = saved;
                false
            }
            Atom::Boundary => {
                let before = pos > 0 && self.is_word_at(pos - 1);
                before != self.is_word_at(pos) && self.run(rest, pos, caps, done)
            }
            Atom::Group(alternatives) => {
                // Only `(?:...)` and `(?:...)?` occur: one try of any alternative, then (when optional) none.
                let with =
                    |caps: &mut Captures, done: &mut dyn FnMut(usize, &mut Captures) -> bool| {
                        alternatives.iter().any(|alternative| {
                            self.run(alternative, pos, caps, &mut |end, caps| {
                                self.run(rest, end, caps, done)
                            })
                        })
                    };
                if with(caps, done) {
                    return true;
                }
                item.min == 0 && self.run(rest, pos, caps, done)
            }
            atom => {
                let mut count = 0;
                while count < item.max && self.single(atom, pos + count) {
                    count += 1;
                }
                if count < item.min {
                    return false;
                }
                if item.lazy {
                    (item.min..=count).any(|used| self.run(rest, pos + used, caps, done))
                } else {
                    (item.min..=count)
                        .rev()
                        .any(|used| self.run(rest, pos + used, caps, done))
                }
            }
        }
    }
}

/// `re.search(pattern, text, re.IGNORECASE)`: the text of group 1 of the leftmost match, `None` when nothing matches.
fn search<'a>(items: &[Item], points: &'a [u32]) -> Option<&'a [u32]> {
    let matcher = Matcher { text: points };
    for start in 0..=points.len() {
        let mut caps: Captures = (None, None);
        let mut found: Option<Captures> = None;
        if matcher.run(items, start, &mut caps, &mut |_, caps| {
            found = Some(*caps);
            true
        }) {
            return found.and_then(|(from, to)| match (from, to) {
                (Some(from), Some(to)) => Some(&points[from..to]),
                _ => None,
            });
        }
    }
    None
}

// ── the patterns (the original's, in the original's order) ───────────────────────────────────────

fn with_number(prefix: Vec<Item>) -> Vec<Item> {
    join(vec![prefix, number(), gib()])
}

fn weights_pattern() -> Vec<Item> {
    let lead = vec![
        once(Atom::Group(vec![
            phrase("model weights take"),
            phrase("weights take"),
        ])),
        spaces(),
    ];
    with_number(lead)
}

fn loading_pattern() -> Vec<Item> {
    join(vec![
        phrase("model loading took"),
        vec![spaces()],
        number(),
        gib(),
        vec![
            repeated(
                Atom::Group(vec![join(vec![vec![spaces()], text("memory")])]),
                0,
                1,
                false,
            ),
            once(Atom::Boundary),
        ],
    ])
}

fn non_torch_pattern() -> Vec<Item> {
    with_number(join(vec![phrase("non_torch_memory takes"), vec![spaces()]]))
}

fn activation_pattern() -> Vec<Item> {
    let lead = vec![repeated(
        Atom::Group(vec![join(vec![text("pytorch"), vec![spaces()]])]),
        0,
        1,
        false,
    )];
    with_number(join(vec![
        lead,
        phrase("activation peak memory takes"),
        vec![spaces()],
    ]))
}

fn kv_reserved_is_pattern() -> Vec<Item> {
    with_number(join(vec![
        phrase("reserved for kv cache is"),
        vec![spaces()],
    ]))
}

fn kv_available_pattern() -> Vec<Item> {
    with_number(join(vec![
        phrase("available kv cache memory:"),
        vec![maybe_spaces()],
    ]))
}

fn kv_clamp_pattern() -> Vec<Item> {
    join(vec![
        text("reserved"),
        vec![spaces()],
        number(),
        gib(),
        vec![spaces()],
        phrase("memory for kv cache"),
    ])
}

fn total_pool_pattern() -> Vec<Item> {
    let lead = join(vec![
        text("gpu_memory_utilization"),
        vec![maybe_spaces(), once(Atom::Literal('('))],
        vec![repeated(
            Atom::Class(vec![ClassItem::Digit, ClassItem::Char('.')]),
            1,
            MANY,
            false,
        )],
        vec![
            once(Atom::Literal(')')),
            maybe_spaces(),
            once(Atom::Literal('=')),
            maybe_spaces(),
        ],
    ]);
    with_number(lead)
}

fn gmu_pattern() -> Vec<Item> {
    let joiner = || {
        once(Atom::Class(vec![
            ClassItem::Char('-'),
            ClassItem::Char('_'),
        ]))
    };
    join(vec![
        text("gpu"),
        vec![joiner()],
        text("memory"),
        vec![joiner()],
        text("utilization"),
        vec![
            maybe_spaces(),
            once(Atom::Class(vec![
                ClassItem::Char('='),
                ClassItem::Char('('),
            ])),
            maybe_spaces(),
            once(Atom::CaptureStart),
            repeated(Atom::Digit, 1, MANY, false),
            repeated(
                Atom::Group(vec![vec![
                    once(Atom::Literal('.')),
                    repeated(Atom::Digit, 1, MANY, false),
                ]]),
                0,
                1,
                false,
            ),
            once(Atom::CaptureEnd),
        ],
    ])
}

fn graph_pattern() -> Vec<Item> {
    with_number(join(vec![
        phrase("cuda graph pool memory:"),
        vec![maybe_spaces()],
    ]))
}

fn tokens_pattern() -> Vec<Item> {
    join(vec![
        phrase("gpu kv cache size:"),
        vec![maybe_spaces()],
        number(),
        vec![maybe_spaces()],
        text("tokens"),
    ])
}

fn concurrency_pattern() -> Vec<Item> {
    join(vec![
        phrase("maximum concurrency for"),
        vec![
            spaces(),
            repeated(
                Atom::Class(vec![ClassItem::Digit, ClassItem::Char(',')]),
                1,
                MANY,
                false,
            ),
            spaces(),
        ],
        phrase("tokens per request:"),
        vec![maybe_spaces()],
        number(),
        text("x"),
    ])
}

// vLLM 0.35.0 gpu_worker summary: "Actual usage is 9.16 GiB for consumed memory (weights + non-torch), 0.74 GiB for peak
// activation, and 0.46 GiB for CUDAGraph memory." The three amounts are the engine's own measurement of what is not KV.
fn consumed_pattern() -> Vec<Item> {
    join(vec![
        phrase("actual usage is"),
        vec![spaces()],
        number(),
        gib(),
        vec![spaces()],
        phrase("for consumed memory"),
    ])
}

fn usage_activation_pattern() -> Vec<Item> {
    join(vec![number(), gib(), vec![spaces()], phrase("for peak activation")])
}

fn usage_graph_pattern() -> Vec<Item> {
    join(vec![number(), gib(), vec![spaces()], phrase("for cudagraph memory")])
}

// vLLM 0.35.0 "Backends selected for <arch>" table, the attention row: "  attention |    36 | FLASHINFER   | …".
fn backend_table_pattern() -> Vec<Item> {
    join(vec![
        text("attention"),
        vec![
            spaces(),
            once(Atom::Literal('|')),
            spaces(),
            repeated(Atom::Digit, 1, MANY, false),
            spaces(),
            once(Atom::Literal('|')),
            spaces(),
            once(Atom::CaptureStart),
            repeated(Atom::Any, 1, MANY, true),
            once(Atom::CaptureEnd),
            spaces(),
            once(Atom::Literal('|')),
        ],
    ])
}

fn backend_pattern() -> Vec<Item> {
    join(vec![
        text("using"),
        vec![
            spaces(),
            once(Atom::CaptureStart),
            repeated(Atom::Any, 1, MANY, true),
            once(Atom::CaptureEnd),
            spaces(),
        ],
        text("backend"),
    ])
}

// ── parse_log ────────────────────────────────────────────────────────────────────────────────────

/// `re.search(...)` on a value that must be a string.
fn searchable(value: &Record) -> Res<Vec<u32>> {
    match value {
        Record::String(text) => Ok(text.code_points().collect()),
        other => Err(Error::new(
            ErrorKind::Type,
            format!(
                "expected string or bytes-like object, got '{}'",
                other.type_name()
            ),
        )),
    }
}

/// `s.replace(",", "")`.
fn without_commas(grouped: &[u32]) -> Vec<u32> {
    grouped
        .iter()
        .copied()
        .filter(|&point| point != u32::from(','))
        .collect()
}

fn search_float(pattern: &[Item], points: &[u32]) -> Res<Option<f64>> {
    search(pattern, points)
        .map(|found| float_from_points(&without_commas(found)).map_err(crate::pyexpr::exception))
        .transpose()
}

fn backend_text(points: &[u32]) -> Text<'static> {
    let non_space = |&point| !char::from_u32(point).is_some_and(char::is_whitespace);
    let start = points.iter().position(non_space).unwrap_or(points.len());
    let end = points
        .iter()
        .rposition(non_space)
        .map_or(start, |at| at + 1);
    Text::from_code_points(points[start..end].to_vec())
}

enum Measurement {
    Float(f64),
    Integer(BigInt),
    Text(Text<'static>),
}

impl Measurement {
    fn as_native(&self) -> Res<Value> {
        match self {
            Self::Float(number) => json_float(*number),
            Self::Integer(number) => json_int(number),
            Self::Text(text) => json_text(text).map(Value::String),
        }
    }

    fn into_record(self) -> Record {
        match self {
            Self::Float(number) => Record::Float(number),
            Self::Integer(number) => integer(number),
            Self::Text(text) => Record::String(text),
        }
    }
}

type Fields = [(&'static str, Option<Measurement>); 11];

fn measurements(points: &[u32]) -> Res<Fields> {
    let mut weights = search_float(&weights_pattern(), points)?;
    if weights.is_none() {
        weights = search_float(&loading_pattern(), points)?;
    }
    let non_torch = search_float(&non_torch_pattern(), points)?;
    let activation = search_float(&activation_pattern(), points)?;
    let mut kv_gib = search_float(&kv_reserved_is_pattern(), points)?;
    if kv_gib.is_none() {
        kv_gib = search_float(&kv_available_pattern(), points)?;
    }
    if kv_gib.is_none() {
        kv_gib = search_float(&kv_clamp_pattern(), points)?;
    }
    let total_pool = search_float(&total_pool_pattern(), points)?;
    let gmu = search_float(&gmu_pattern(), points)?;
    let cuda_graph = search_float(&graph_pattern(), points)?;
    let tokens = match search(&tokens_pattern(), points) {
        Some(found) => {
            Some(int_from_points(&without_commas(found)).map_err(crate::pyexpr::exception)?)
        }
        None => None,
    };
    let concurrency = search_float(&concurrency_pattern(), points)?;
    let backend = search(&backend_table_pattern(), points)
        .or_else(|| search(&backend_pattern(), points))
        .map(backend_text);
    // 0.35.0 states the non-KV usage itself (weights + non-torch, peak activation, CUDA graph). When it does, the overhead is that
    // statement minus the weights, not the pool residual (a clamped trial's residual includes the pool it deliberately left unused).
    let consumed = search_float(&consumed_pattern(), points)?;
    let usage_activation = search_float(&usage_activation_pattern(), points)?;
    let usage_graph = search_float(&usage_graph_pattern(), points)?;
    let non_torch = non_torch.or(match (consumed, weights) {
        (Some(consumed), Some(weights)) if consumed >= weights => Some(consumed - weights),
        _ => None,
    });
    let activation = activation.or(usage_activation);
    let cuda_graph = cuda_graph.or(usage_graph);
    // The load-time weight figure can exceed the post-load consumed amount (gpt-oss MXFP4 on 0.35.0: 13.8 GiB loaded, 12.11 GiB
    // consumed, because the repack frees its staging copy). Downstream adds this overhead to the loaded weights, so the
    // consumed-minus-weights term is floored at 0: weights + overhead then still covers the stated non-KV total.
    let stated = match (consumed, weights, usage_activation, usage_graph) {
        (Some(consumed), Some(weights), Some(act), Some(graph)) => Some((consumed - weights).max(0.0) + act + graph),
        _ => None,
    };
    let overhead = stated.or(match (total_pool, weights, kv_gib) {
        (Some(total), Some(weights), Some(kv)) => {
            let rest = total - weights - kv;
            (rest >= 0.0).then_some(rest)
        }
        _ => None,
    });
    let float = |value: Option<f64>| value.map(Measurement::Float);
    Ok([
        ("weights_gib", float(weights)),
        ("kv_cache_gib", float(kv_gib)),
        ("kv_cache_tokens", tokens.map(Measurement::Integer)),
        ("max_concurrency", float(concurrency)),
        ("non_torch_gib", float(non_torch)),
        ("torch_activation_peak_gib", float(activation)),
        ("total_pool_gib", float(total_pool)),
        ("non_kv_overhead_gib", float(overhead)),
        ("gmu_trial", float(gmu)),
        ("cuda_graph_gib", float(cuda_graph)),
        ("attention_backend_used", backend.map(Measurement::Text)),
    ])
}

// Evidence has its own historical insertion order, and includes only matched fields.
const RAW_MATCHED: [&str; 10] = [
    "weights_gib",
    "non_torch_gib",
    "torch_activation_peak_gib",
    "kv_cache_gib",
    "total_pool_gib",
    "kv_cache_tokens",
    "max_concurrency",
    "attention_backend_used",
    "gmu_trial",
    "cuda_graph_gib",
];

/// Extract the ordered profile from a vLLM log.
pub fn parse_log(log: &str) -> Res<Map<String, Value>> {
    native_profile(&measurements(
        &log.chars().map(u32::from).collect::<Vec<_>>(),
    )?)
}

fn native_profile(fields: &Fields) -> Res<Map<String, Value>> {
    let mut profile = Map::new();
    for (name, value) in fields {
        let value = value
            .as_ref()
            .map(Measurement::as_native)
            .transpose()?
            .unwrap_or(Value::Null);
        profile.insert((*name).into(), value);
    }
    let raw = RAW_MATCHED
        .into_iter()
        .filter_map(|name| {
            let value = &profile[name];
            (!value.is_null()).then(|| (name.into(), value.clone()))
        })
        .collect();
    profile.insert("raw_matched".into(), Value::Object(raw));
    Ok(profile)
}

/// JSONL v1 retains arbitrary integers, nonfinite floats and surrogate code points.
pub(crate) fn parse_log_record(log: &Record) -> Res<Members> {
    Ok(record_profile(measurements(&searchable(log)?)?))
}

fn record_profile(fields: Fields) -> Members {
    let mut profile = Members::new();
    for (name, value) in fields {
        profile.set(name, value.map_or(Record::Null, Measurement::into_record));
    }
    let mut raw = Members::new();
    for name in RAW_MATCHED {
        if let Some(value) = profile
            .field(name)
            .filter(|value| !matches!(value, Record::Null))
        {
            raw.set(name, value.clone());
        }
    }
    profile.set("raw_matched", Record::Object(raw));
    profile
}

// ── engine statements the trial loop acts on (plan_26111708 B L2 · L3) ─────────────────────────────────────────────
//
// Plain readers over the engine log text, outside `parse_log` (whose twelve fields and evidence are a saved contract). Each
// returns `None` when the statement is absent; the caller decides what the measured number means.

/// The decimal number (digits, optional `.` fraction) at the start of `text`.
fn leading_number(text: &str) -> Option<&str> {
    let end = text
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || *c == '.'))
        .map_or(text.len(), |(at, _)| at);
    let number = &text[..end];
    (!number.is_empty() && number.starts_with(|c: char| c.is_ascii_digit())).then_some(number)
}

/// The decimal number that ends `text` (after the last character that is not a digit or `.`).
fn trailing_number(text: &str) -> Option<&str> {
    let start = text
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_ascii_digit() || *c == '.'))
        .map_or(0, |(at, c)| at + c.len_utf8());
    let number = &text[start..];
    (!number.is_empty() && number.starts_with(|c: char| c.is_ascii_digit())).then_some(number)
}

/// The attention block size the engine set for a hybrid model, in tokens: `Setting attention block size to N tokens ...`
/// (vLLM 0.32.0 `platforms/interface.py:1094-1100` — page size ≥ the Mamba page — and `:921-927`). The last statement wins.
pub fn attention_block_size(log: &str) -> Option<i64> {
    const LEAD: &str = "Setting attention block size to ";
    log.match_indices(LEAD)
        .filter_map(|(at, _)| leading_number(&log[at + LEAD.len()..])?.parse::<i64>().ok())
        .filter(|tokens| *tokens > 0)
        .last()
}

/// The engine's refusal of a KV pool that cannot hold one request of the model's max length (vLLM 0.32.0
/// `v1/core/kv_cache_utils.py:1003-1040` `_check_enough_kv_cache_memory`): the figures it prints, in GiB rounded to two
/// decimals (`utils/mem_utils.py:30-31` `format_gib` = `round(b / GiB, 2)`). `available` is the pool minus the one block the
/// block pool holds back (`kv_cache_utils.py:1123-1131`).
#[derive(Clone, Debug, PartialEq)]
pub struct OneRequestShortfall {
    pub max_model_len: i64,
    pub needed_gib: f64,
    pub available_gib: f64,
    /// `the estimated maximum model length is N` (absent when the engine estimated 0).
    pub estimated_max_model_len: Option<i64>,
}

/// The first [`OneRequestShortfall`] statement of the log.
pub fn one_request_shortfall(log: &str) -> Option<OneRequestShortfall> {
    const LEAD: &str = "To serve at least one request with the model's max seq len (";
    const NEEDED: &str = " GiB KV cache is needed";
    const AVAILABLE: &str = "available KV cache memory (";
    const ESTIMATED: &str = "the estimated maximum model length is ";
    let at = log.find(LEAD)? + LEAD.len();
    let rest = &log[at..];
    let max_model_len = leading_number(rest)?.parse::<i64>().ok()?;
    let line = rest.split('\n').next().unwrap_or(rest);
    let needed_at = line.find(NEEDED)?;
    let needed_gib = trailing_number(&line[..needed_at])?.parse::<f64>().ok()?;
    let available_at = line.find(AVAILABLE)? + AVAILABLE.len();
    let available_gib = leading_number(&line[available_at..])?.parse::<f64>().ok()?;
    let estimated_max_model_len = line
        .find(ESTIMATED)
        .and_then(|e| leading_number(&line[e + ESTIMATED.len()..]))
        .and_then(|n| n.trim_end_matches('.').parse::<i64>().ok());
    Some(OneRequestShortfall {
        max_model_len,
        needed_gib,
        available_gib,
        estimated_max_model_len,
    })
}

/// The engine's refusal of `max_num_seqs` above the Mamba cache blocks under full CUDA graphs: `max_num_seqs (N) exceeds
/// available Mamba cache blocks (M)` (vLLM 0.32.0 `config/compilation.py:1503-1524` — each decode sequence needs one Mamba
/// cache block; "lower max_num_seqs to at most M"). `(N, M)` of the last statement.
pub fn mamba_block_limit(log: &str) -> Option<(i64, i64)> {
    const LEAD: &str = "max_num_seqs (";
    const BLOCKS: &str = ") exceeds available Mamba cache blocks (";
    log.match_indices(BLOCKS)
        .filter_map(|(at, _)| {
            let head = &log[..at];
            let seqs_at = head.rfind(LEAD)? + LEAD.len();
            let seqs = leading_number(&head[seqs_at..])?.parse::<i64>().ok()?;
            let blocks = leading_number(&log[at + BLOCKS.len()..])?
                .parse::<i64>()
                .ok()?;
            Some((seqs, blocks))
        })
        .last()
}

#[cfg(test)]
mod engine_statement_tests {
    use super::*;

    // The two failing trials of camp P2 q36-27b (docs/simlog/2026111621_1_Qwen_Qwen3.6-27B-NVFP4/trial02_vllm.log) and the
    // CUDA-graph refusal text of vLLM 0.32.0 config/compilation.py:1519-1523.
    const SHORTFALL: &str = "(EngineCore pid=281) ERROR 11-16 12:34:40 [core.py:1510] ValueError: To serve at least one request with the model's max seq len (32768), (1.29 GiB KV cache is needed, which is larger than the available KV cache memory (1.27 GiB). Based on the available memory, the estimated maximum model length is 31360. Try increasing `gpu_memory_utilization` (which also controls CPU memory on the CPU backend) or decreasing `max_model_len` when initializing the engine.\n";
    const MAMBA: &str = "ValueError: max_num_seqs (256) exceeds available Mamba cache blocks (83). Each decode sequence requires one Mamba cache block, so CUDA graph capture cannot proceed. Please lower max_num_seqs to at most 83 or increase gpu_memory_utilization.\n";

    #[test]
    fn the_engine_figures_are_read_and_their_absence_is_none() {
        assert_eq!(
            one_request_shortfall(SHORTFALL),
            Some(OneRequestShortfall {
                max_model_len: 32768,
                needed_gib: 1.29,
                available_gib: 1.27,
                estimated_max_model_len: Some(31360)
            })
        );
        assert_eq!(mamba_block_limit(MAMBA), Some((256, 83)));
        let block = "INFO [interface.py:1096] Setting attention block size to 1568 tokens to ensure that attention page size is >= mamba page size.\n";
        assert_eq!(attention_block_size(block), Some(1568));
        for other in [
            "",
            "No available memory for the cache blocks.",
            "CUDA out of memory",
            "GPU KV cache size: 100,731 tokens",
        ] {
            assert_eq!(one_request_shortfall(other), None);
            assert_eq!(mamba_block_limit(other), None);
            assert_eq!(attention_block_size(other), None);
        }
    }
}

#[cfg(test)]
mod v035_usage_tests {
    use super::*;

    // vLLM 0.35.0 lines from docs/simlog/2026120914_1_qwen3-4b-e2e-v035/trial01_vllm.log (Qwen3-4B, GB10).
    const V035: &str = "(EngineCore pid=321) INFO 12-09 05:17:00 [utils.py:415]   layer     | count | backend                  | modules\n\
(EngineCore pid=321) INFO 12-09 05:17:00 [utils.py:415]   attention |    36 | FLASHINFER               | model.layers.[0-35].self_attn.attn\n\
(EngineCore pid=321) INFO 12-09 05:17:00 [model_runner.py:461] Model loading took 7.56 GiB memory and 16.204013 seconds\n\
(EngineCore pid=321) INFO 12-09 05:17:53 [gpu_worker.py:866] Available KV cache memory: 92.85 GiB\n\
(EngineCore pid=321) INFO 12-09 05:18:39 [gpu_worker.py:1237] Free memory on device (112.14/121.69 GiB) on startup. Desired GPU memory utilization is (0.8444, 102.75 GiB). Actual usage is 9.16 GiB for consumed memory (weights + non-torch), 0.74 GiB for peak activation, and 0.46 GiB for CUDAGraph memory. Current kv cache memory in use is 92.85 GiB.\n";

    fn close(value: &Value, expected: f64) -> bool {
        value.as_f64().is_some_and(|v| (v - expected).abs() < 1e-9)
    }

    #[test]
    fn the_v035_usage_statement_gives_the_overhead_and_the_table_gives_the_backend() {
        let p = parse_log(V035).unwrap();
        assert_eq!(p["attention_backend_used"], Value::String("FLASHINFER".into()));
        assert!(close(&p["weights_gib"], 7.56));
        assert!(close(&p["non_torch_gib"], 9.16 - 7.56));
        assert!(close(&p["torch_activation_peak_gib"], 0.74));
        assert!(close(&p["cuda_graph_gib"], 0.46));
        assert!(close(&p["non_kv_overhead_gib"], 9.16 - 7.56 + 0.74 + 0.46));
    }

    #[test]
    fn older_lines_keep_their_readings() {
        let p = parse_log("Using FLASH_ATTN backend\n").unwrap();
        assert_eq!(p["attention_backend_used"], Value::String("FLASH_ATTN".into()));
        assert_eq!(p["non_kv_overhead_gib"], Value::Null);
    }

    #[test]
    fn a_repacked_model_whose_loaded_weights_exceed_consumed_still_gets_an_overhead() {
        // gpt-oss-20b MXFP4 on 0.35.0 (camp-26120915 trial01): loaded 13.8 GiB, consumed 12.11 GiB after the repack.
        let log = "(EngineCore pid=321) INFO 12-09 06:35:10 [model_runner.py:461] Model loading took 13.8 GiB memory and 20.1 seconds\n\
(EngineCore pid=321) INFO 12-09 06:36:00 [gpu_worker.py:1237] Free memory on device (109.06/121.69 GiB) on startup. Desired GPU memory utilization is (0.8335, 101.43 GiB). Actual usage is 12.11 GiB for consumed memory (weights + non-torch), 0.93 GiB for peak activation, and 0.69 GiB for CUDAGraph memory. Current kv cache memory in use is 88.39 GiB.\n";
        let p = parse_log(log).unwrap();
        assert_eq!(p["non_torch_gib"], Value::Null);
        assert!(close(&p["non_kv_overhead_gib"], 0.93 + 0.69));
    }
}
