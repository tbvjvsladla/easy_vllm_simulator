//! Naming of the benchmark documents (`bench_report`, `benchmark`, `max_envelope`): a port of the benchmark
//! skill's `doc_naming.py`, the single owner of the file-name convention
//! `<kind>_<YYMMDDHH>[_<MM>_<SS>]_<model>_<gpu>_<vllm>.<ext>`.
//!
//! * The hour token is KST (UTC+9). `_MM_SS` appears only when a *different measurement* already holds the
//!   unsuffixed name; re-publishing the same measurement reuses its name. "Same measurement" is decided by the
//!   timestamp inside the existing file, never by its name, and a file whose timestamp cannot be read is never
//!   treated as the same (the original's fail-closed rule).
//! * A slot (token, optional minute/second, combination) is judged as the union over all three kinds, so the
//!   report, certificate and envelope of one measurement always take the same slot.
//! * [`bench_filename`] touches no file; [`scan_bench_dir`] is the only reader.
//!
//! Values arrive as ordered report records because the original is dynamically typed and its callers (and the API transport)
//! hand it whatever a JSON document held: every wrong-type call fails with the class and message CPython raises.
//! The two naming exceptions are plain [`Failure`]s whose `class` is the exception name, which is the identity a
//! bridge re-exports.
use crate::error::ErrorKind;

use crate::guidellm::Failure;
use crate::ospath;
use crate::pyfs;
use crate::report_support::{lossy_text_ignoring_errors, py, stat_path_argument, ReportValue};
use crate::wire_text::{WireText, WireTextExt as _};
use agent_runtime_support::decimal;
use agent_runtime_support::json::wire::{Record, Text};
use std::sync::LazyLock;

/// `(kind, default extension)` in the original's dict order.
pub const KIND_DEFAULT_EXTENSIONS: [(&str, &str); 3] = [
    ("bench_report", "md"),
    ("benchmark", "yaml"),
    ("max_envelope", "md"),
];

type Res<T> = Result<T, Failure>;

fn cp(text: &str) -> Vec<u32> {
    text.chars().map(u32::from).collect()
}

// ── kst_tokens ─────────────────────────────────────────────────────────────────

/// The `NA` placeholder triple the original returns for anything that is not a real UTC second.
fn sentinel_tokens() -> [String; 3] {
    ["NA", "00", "00"].map(str::to_owned)
}

const STAMP_SHAPE: [(usize, Option<char>); 6] = [
    (4, Some('-')),
    (2, Some('-')),
    (2, Some('T')),
    (2, Some(':')),
    (2, Some(':')),
    (2, None),
];

/// The six fields of `^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})Z$` (`\d` is any Unicode decimal digit and
/// `$` also matches before one final newline).
fn utc_fields(text: &str) -> Option<[i64; 6]> {
    let mut chars = text.strip_suffix('\n').unwrap_or(text).chars();
    let mut fields = [0i64; 6];
    for (field, (width, separator)) in fields.iter_mut().zip(STAMP_SHAPE) {
        for _ in 0..width {
            let digit = decimal::digit_value(chars.next()?).map(u32::from)?;
            *field = *field * 10 + i64::from(digit);
        }
        if let Some(separator) = separator {
            if chars.next() != Some(separator) {
                return None;
            }
        }
    }
    (chars.next() == Some('Z') && chars.next().is_none()).then_some(fields)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
                29
            } else {
                28
            }
        }
    }
}

/// UTC `'YYYY-MM-DDTHH:MM:SSZ'` -> `(YYMMDDHH, MM, SS)` in KST. `None`, a malformed text or a date the calendar does
/// not have all give `("NA", "00", "00")`; nothing raises.
pub(crate) fn kst_tokens(generated_utc: &impl ReportValue) -> (WireText, WireText, WireText) {
    // The anchored UTC shape admits only decimal digits and fixed ASCII characters.
    // An isolated surrogate therefore has the same result as other malformed input.
    let text = generated_utc.as_record_field().text();
    let [token, minute, second] = kst_token_strings(text.as_deref()).map(|token| py(&token));
    (token, minute, second)
}

fn kst_token_strings(text: Option<&str>) -> [String; 3] {
    let Some([year, month, day, hour, minute, second]) = text.and_then(utc_fields) else {
        return sentinel_tokens();
    };
    let valid = (1..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60;
    if !valid {
        return sentinel_tokens();
    }
    let (mut year, mut month, mut day, mut hour) = (year, month, day, hour + 9);
    if hour >= 24 {
        hour -= 24;
        day += 1;
        if day > days_in_month(year, month) {
            day = 1;
            month += 1;
            if month > 12 {
                month = 1;
                year += 1;
            }
        }
    }
    if year > 9999 {
        return sentinel_tokens();
    }
    [
        format!("{:02}{month:02}{day:02}{hour:02}", year.rem_euclid(100)),
        format!("{minute:02}"),
        format!("{second:02}"),
    ]
}

// ── gpu_key / measurement_ts ──────────────────────────────────────────────────

/// Free-text GPU model -> file-name-safe key: `"NVIDIA GB10"` -> `"GB10"`; nothing usable -> `"NA"`.
pub(crate) fn gpu_key(gpu_model: &impl ReportValue) -> WireText {
    if !gpu_model.truthy() {
        return WireText::from("NA");
    }
    gpu_key_text(&crate::wire_text::wire_text(&gpu_model.display()))
}

pub(crate) fn gpu_key_text(text: &WireText) -> WireText {
    let without_vendor = replace_all(&text.code_points().collect::<Vec<_>>(), &cp("NVIDIA"), &[]);
    let kept: Vec<u32> = without_vendor
        .into_iter()
        .filter(|&p| char::from_u32(p).is_some_and(|c| c.is_ascii_alphanumeric()))
        .collect();
    if kept.is_empty() {
        WireText::from("NA")
    } else {
        WireText::from_code_points(kept)
    }
}

fn replace_all(text: &[u32], needle: &[u32], with: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        if text[at..].starts_with(needle) {
            out.extend_from_slice(with);
            at += needle.len();
        } else {
            out.push(text[at]);
            at += 1;
        }
    }
    out
}

const MEASUREMENT_KEYWORDS: [&str; 3] = ["measured_utc", "generated_utc", "생성일"];
static MEASUREMENT_KEYWORD_POINTS: LazyLock<Vec<Vec<u32>>> = LazyLock::new(|| {
    MEASUREMENT_KEYWORDS
        .iter()
        .map(|keyword| cp(keyword))
        .collect()
});

/// The 20 code points of `\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z` at `at`, if they are there.
fn stamp_at(text: &[u32], at: usize) -> Option<&[u32]> {
    let mut position = at;
    for (width, separator) in STAMP_SHAPE {
        let chunk = text.get(position..position + width)?;
        if !chunk
            .iter()
            .all(|&p| char::from_u32(p).is_some_and(decimal::is_decimal))
        {
            return None;
        }
        position += width;
        if let Some(separator) = separator {
            if text.get(position) != Some(&u32::from(separator)) {
                return None;
            }
            position += 1;
        }
    }
    (text.get(position) == Some(&u32::from('Z'))).then(|| &text[at..=position])
}

/// The measurement time a document names (`measured_utc`, `generated_utc` or `생성일`, then non-digits, then the UTC
/// second): the first such place in the text, else `None`. A non-string argument is the `TypeError` `re` raises.
pub(crate) fn measurement_ts(text: &impl ReportValue) -> Res<Option<WireText>> {
    if !text.truthy() {
        return Ok(None);
    }
    let Some(text_value) = text.as_text() else {
        return Err(Failure::builtin(
            ErrorKind::TypeError,
            &format!(
                "expected string or bytes-like object, got '{}'",
                text.type_name()
            ),
        ));
    };
    Ok(
        measurement_stamp(&text_value.chars().map(u32::from).collect::<Vec<_>>())
            .map(|stamp| WireText::from_code_points(stamp.to_vec())),
    )
}

pub(crate) fn measurement_stamp(text: &[u32]) -> Option<&[u32]> {
    for start in 0..text.len() {
        for keyword in MEASUREMENT_KEYWORD_POINTS.iter() {
            if !text[start..].starts_with(keyword) {
                continue;
            }
            let mut at = start + keyword.len();
            while at < text.len() && !char::from_u32(text[at]).is_some_and(decimal::is_decimal) {
                at += 1;
            }
            if let Some(stamp) = stamp_at(text, at) {
                return Some(stamp);
            }
        }
    }
    None
}

// ── scan_bench_dir ────────────────────────────────────────────────────────────

/// `{file name: measurement time | None}` of the regular files of `out_dir` (those starting with `kind_` when a kind
/// is given). A file that cannot be read, or names no time, maps to `None` — the mark [`bench_filename`] refuses on.
/// This is the module's only reader. Entries come in the order the operating system lists them.
pub(crate) fn scan_bench_dir(out_dir: &impl ReportValue, kind: &impl ReportValue) -> Res<Record> {
    let mut found = Vec::new();
    if !out_dir.truthy() {
        return Ok(Record::Object(found));
    }
    let Some(directory) = out_dir.as_text() else {
        stat_path_argument(out_dir.type_name())?;
        return Ok(Record::Object(found));
    };
    if !ospath::isdir(&crate::wire_text::wire_text(&directory)) {
        return Ok(Record::Object(found));
    }
    let filter = if kind.truthy() {
        Some(match kind.as_text() {
            Some(mut prefix) => {
                prefix.push('_');
                prefix
            }
            None => return Err(concat_failure(kind.type_name())),
        })
    } else {
        None
    };
    for name in pyfs::list_dir(&crate::wire_text::wire_text(&directory))? {
        if let Some(prefix) = &filter {
            if !name
                .code_points()
                .collect::<Vec<_>>()
                .starts_with(&prefix.chars().map(u32::from).collect::<Vec<_>>())
            {
                continue;
            }
        }
        let path = ospath::join(&crate::wire_text::wire_text(&directory), &[&name]);
        if !ospath::isfile(&path) {
            continue;
        }
        let stamp = match pyfs::read_bytes(&path) {
            Ok(bytes) => {
                let text = lossy_text_ignoring_errors(&bytes);
                measurement_stamp(&text.chars().map(u32::from).collect::<Vec<_>>())
                    .map_or(Record::Null, |stamp| {
                        Record::String(Text::from_code_points(stamp.to_vec()))
                    })
            }
            Err(_) => Record::Null,
        };
        found.push((Text::from_code_points(name.code_points().collect()), stamp));
    }
    Ok(Record::Object(found))
}

/// `value + "_"` for a value that is not a string.
pub(crate) fn concat_failure(kind: &str) -> Failure {
    match kind {
        "list" => Failure::builtin(
            ErrorKind::TypeError,
            "can only concatenate list (not \"str\") to list",
        ),
        "tuple" => Failure::builtin(
            ErrorKind::TypeError,
            "can only concatenate tuple (not \"str\") to tuple",
        ),
        other => Failure::builtin(
            ErrorKind::TypeError,
            &format!("unsupported operand type(s) for +: '{}' and 'str'", other),
        ),
    }
}

// ── bench_filename ────────────────────────────────────────────────────────────

/// A name that follows the naming convention, split into its slot parts.
struct ConventionalName {
    token: Vec<u32>,
    suffix: Option<(Vec<u32>, Vec<u32>)>,
    combination: Vec<u32>,
}

/// `^(?:bench_report|benchmark|max_envelope)_(\d{8}|NA)(?:_(\d\d)_(\d\d))?_(.+)\.(?:md|yaml)$` on a whole name.
fn parse_conventional(name: &[u32]) -> Option<ConventionalName> {
    let rest = KIND_DEFAULT_EXTENSIONS.iter().find_map(|(kind, _)| {
        let prefix = cp(&format!("{kind}_"));
        name.strip_prefix(prefix.as_slice())
    })?;
    let (token, after_token) = if rest.len() >= 8
        && rest[..8]
            .iter()
            .all(|&p| char::from_u32(p).is_some_and(decimal::is_decimal))
    {
        (&rest[..8], &rest[8..])
    } else if rest.starts_with(&cp("NA")) {
        (&rest[..2], &rest[2..])
    } else {
        return None;
    };
    let with_suffix = (|| {
        let tail = after_token.strip_prefix(&[u32::from('_')])?;
        let minute = tail.get(..2).filter(|d| {
            d.iter()
                .all(|&p| char::from_u32(p).is_some_and(decimal::is_decimal))
        })?;
        let tail = tail[2..].strip_prefix(&[u32::from('_')])?;
        let second = tail.get(..2).filter(|d| {
            d.iter()
                .all(|&p| char::from_u32(p).is_some_and(decimal::is_decimal))
        })?;
        let combination = combination_of(&tail[2..])?;
        Some(ConventionalName {
            token: token.to_vec(),
            suffix: Some((minute.to_vec(), second.to_vec())),
            combination,
        })
    })();
    with_suffix.or_else(|| {
        Some(ConventionalName {
            token: token.to_vec(),
            suffix: None,
            combination: combination_of(after_token)?,
        })
    })
}

/// `_(.+)\.(md|yaml)$`: the combination between the separating underscore and the extension.
fn combination_of(rest: &[u32]) -> Option<Vec<u32>> {
    let rest = rest.strip_prefix(&[u32::from('_')])?;
    let body = match rest.last() {
        Some(&10) => &rest[..rest.len() - 1],
        _ => rest,
    };
    for extension in [".md", ".yaml"] {
        let extension = cp(extension);
        if let Some(combination) = body.strip_suffix(extension.as_slice()) {
            if !combination.is_empty() && !combination.contains(&10) {
                return Some(combination.to_vec());
            }
        }
    }
    None
}

/// The `existing` argument as the original treats it: only a dict has usable `.items()`.
/// `name in existing` / `existing[name]` for a container that is not a dict: always a failure of the original.
fn non_dict_failure(existing: &impl ReportValue, name: &WireText) -> Failure {
    let contains = match existing.type_name() {
        "list" | "tuple" => Some(
            existing
                .items()
                .expect("sequence items")
                .iter()
                .any(|item| stamp_equals(item, name)),
        ),
        "str" => Some(contains_run(
            &existing
                .as_text()
                .expect("text")
                .chars()
                .map(u32::from)
                .collect::<Vec<_>>(),
            &name.code_points().collect::<Vec<_>>(),
        )),
        _ => None,
    };
    match contains {
        None => Failure::builtin(
            ErrorKind::TypeError,
            &format!(
                "argument of type '{}' is not iterable",
                existing.type_name()
            ),
        ),
        Some(true) => Failure::builtin(
            ErrorKind::TypeError,
            &match existing.type_name() {
                "str" => "string indices must be integers, not 'str'".to_string(),
                other => format!("{} indices must be integers or slices, not str", other),
            },
        ),
        Some(false) => Failure::builtin(
            ErrorKind::AttributeError,
            &format!("'{}' object has no attribute 'items'", existing.type_name()),
        ),
    }
}

fn contains_run(haystack: &[u32], needle: &[u32]) -> bool {
    needle.is_empty()
        || haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

struct Occupant<'a, V> {
    name: &'a WireText,
    stamp: &'a V,
}

/// The files occupying the slot `(token[, minute, second], combination)` across all kinds.
fn slot_occupants<'a, V>(
    existing: &'a [(WireText, &'a V)],
    token: &WireText,
    combination: &WireText,
    suffix: Option<(&WireText, &WireText)>,
) -> Vec<Occupant<'a, V>> {
    existing
        .iter()
        .filter_map(|(name, stamp)| {
            let parsed = parse_conventional(&name.code_points().collect::<Vec<_>>())?;
            if !parsed.token.iter().copied().eq(token.code_points())
                || !parsed
                    .combination
                    .iter()
                    .copied()
                    .eq(combination.code_points())
            {
                return None;
            }
            match (&suffix, &parsed.suffix) {
                (None, None) => {}
                (Some((minute, second)), Some((m, s)))
                    if m.iter().copied().eq(minute.code_points())
                        && s.iter().copied().eq(second.code_points()) => {}
                _ => return None,
            }
            Some(Occupant {
                name,
                stamp: *stamp,
            })
        })
        .collect()
}

enum Alignment {
    Free,
    SameMeasurement,
    OtherMeasurement,
}

/// Judgement over the occupants of one slot: free when empty, the same measurement when every occupant holds this
/// measurement's time, otherwise taken by another one. An unreadable occupant (no time) refuses outright.
fn align_or_fail<V: ReportValue>(
    occupants: &[Occupant<'_, V>],
    generated: &WireText,
    slot_description: &WireText,
) -> Res<Alignment> {
    if occupants.is_empty() {
        return Ok(Alignment::Free);
    }
    for occupant in occupants {
        ensure_hashable(occupant.stamp)?;
    }
    if occupants.iter().any(|occupant| occupant.stamp.is_null()) {
        let unreadable: Vec<String> = occupants
            .iter()
            .filter(|occupant| occupant.stamp.is_null())
            .map(|occupant| occupant.name.repr())
            .collect();
        return Err(Failure::NamingSourceUnreadable(
            message(&[
                "bench_filename: ",
                &slot_description.to_utf8().unwrap_or_default(),
                " 슬롯 점유 파일 [",
                &unreadable.join(", "),
                "] 의 측정시각을 읽지 못한다 — 같은 측정인지 판정 불가라 덮어쓰기·접미 모두 거부",
            ])
            .to_string(),
        ));
    }
    let same = occupants
        .iter()
        .all(|occupant| stamp_equals(occupant.stamp, generated));
    Ok(if same {
        Alignment::SameMeasurement
    } else {
        Alignment::OtherMeasurement
    })
}

fn message(parts: &[&str]) -> WireText {
    py(&parts.concat())
}

fn stamp_equals(stamp: &impl ReportValue, generated: &WireText) -> bool {
    stamp.as_text().as_deref() == generated.as_str()
}

fn ensure_hashable(value: &impl ReportValue) -> Res<()> {
    match value.type_name() {
        kind @ ("list" | "dict" | "set") => Err(Failure::builtin(
            ErrorKind::TypeError,
            &format!("unhashable type: '{kind}'"),
        )),
        "tuple" => value.items()?.iter().try_for_each(ensure_hashable),
        _ => Ok(()),
    }
}

/// The file name for one document of a measurement.
///
/// `kind` is one of `bench_report`, `benchmark`, `max_envelope`; `meta` holds `model`, `gpu_key` and `vllm_version`
/// (absent ones read as the literal `NA`); `existing` is a [`scan_bench_dir`] result (or nothing for stdout mode);
/// `ext` overrides the kind's default extension.
///
/// Fails with `ValueError` for an unknown kind, [`Failure::NamingSourceUnreadable`] when a file that would have to be
/// overwritten or suffixed holds no readable measurement time, and [`Failure::NamingCollisionExhausted`] when both the
/// unsuffixed name and the one `_MM_SS` candidate belong to other measurements.
pub(crate) fn bench_filename<V: ReportValue>(
    kind: &V,
    meta: &V,
    generated_utc: &V,
    existing: &V,
    ext: &V,
) -> Res<WireText> {
    ensure_hashable(kind)?;
    let kind_text = match kind.as_text() {
        Some(text)
            if KIND_DEFAULT_EXTENSIONS
                .iter()
                .any(|(known, _)| text == *known) =>
        {
            text
        }
        _ => {
            let known: Vec<String> = KIND_DEFAULT_EXTENSIONS
                .iter()
                .map(|(known, _)| format!("'{known}'"))
                .collect();
            return Err(Failure::builtin(
                ErrorKind::ValueError,
                &format!(
                    "bench_filename: kind must be one of ({}), got {}",
                    known.join(", "),
                    kind.as_record_field().repr()
                ),
            ));
        }
    };
    let default_extension = KIND_DEFAULT_EXTENSIONS
        .iter()
        .find(|(known, _)| *known == kind_text)
        .map(|(_, extension)| *extension)
        .expect("kind was validated");
    let extension = if ext.truthy() {
        ext.display()
    } else {
        py(default_extension).to_string()
    };
    filename_for_measurement(&kind_text, meta, generated_utc, existing, &extension.into())
}

/// Names a report or certificate with an already selected kind and extension.
pub(crate) fn filename_for_measurement<V: ReportValue>(
    kind: &str,
    meta: &V,
    generated_utc: &V,
    existing: &impl ReportValue,
    extension: &WireText,
) -> Res<WireText> {
    let meta = if meta.truthy() {
        meta
    } else {
        V::empty_object()
    };
    let utc = generated_utc.as_record_field().text();
    let [token, minute, second] = kst_token_strings(utc.as_deref()).map(|token| py(&token));
    let part = |key: &str| {
        meta.checked_field(key)
            .map(|value| value.map_or_else(|| WireText::from("NA").to_string(), V::display))
    };
    let mut combination = part("model")?;
    combination.push('_');
    combination.push_str(&part("gpu_key")?);
    combination.push('_');
    combination.push_str(&part("vllm_version")?);
    let generated = generated_utc.display();
    let name_of = |suffix: Option<(&WireText, &WireText)>| -> WireText {
        let mut name = py(kind);
        name.push_str("_");
        name.push_text(&token);
        if let Some((m, s)) = suffix {
            name.push_str("_");
            name.push_text(m);
            name.push_str("_");
            name.push_text(s);
        }
        name.push_str("_");
        name.push_text(&crate::wire_text::wire_text(&combination));
        name.push_str(".");
        name.push_text(extension);
        name
    };
    let base = name_of(None);
    if !existing.truthy() {
        return Ok(base);
    }
    if !existing.is_object() {
        return Err(non_dict_failure(existing, &base));
    }
    let existing_map = existing.entries();
    let base_stamp = existing
        .field(&base.to_utf8().unwrap_or_default())
        .filter(|_| existing_map.iter().any(|(name, _)| name == &base));
    if let Some(stamp) = base_stamp {
        if stamp.is_null() {
            return Err(Failure::NamingSourceUnreadable(message(&[
                    "bench_filename: ",
                    &base.repr(),
                    " exists but its measurement timestamp is unreadable — cannot decide same-vs-different measurement, refusing to overwrite or suffix",
                ]).to_string(),
            ));
        }
        if stamp_equals(stamp, &crate::wire_text::wire_text(&generated)) {
            return Ok(base);
        }
    } else {
        let slot = py(&format!(
            "base({},{})",
            token.to_utf8().unwrap_or_default(),
            combination
        ));
        let occupants = slot_occupants(
            &existing_map,
            &token,
            &crate::wire_text::wire_text(&combination),
            None,
        );
        if !matches!(
            align_or_fail(&occupants, &crate::wire_text::wire_text(&generated), &slot)?,
            Alignment::OtherMeasurement
        ) {
            // A pair already placed in a `_MM_SS` slot of this measurement keeps the pair together.
            for (name, stamp) in existing_map.iter() {
                if let Some(parsed) = parse_conventional(&name.code_points().collect::<Vec<_>>()) {
                    if let Some((m, s)) = &parsed.suffix {
                        if parsed.token.iter().copied().eq(token.code_points())
                            && parsed
                                .combination
                                .iter()
                                .copied()
                                .eq(combination.chars().map(u32::from))
                            && stamp_equals(*stamp, &crate::wire_text::wire_text(&generated))
                        {
                            return Ok(name_of(Some((
                                &WireText::from_code_points(m.clone()),
                                &WireText::from_code_points(s.clone()),
                            ))));
                        }
                    }
                }
            }
            return Ok(base);
        }
    }
    let suffixed = name_of(Some((&minute, &second)));
    if let Some((_, stamp2)) = existing_map.iter().find(|(name, _)| name == &suffixed) {
        if stamp2.is_null() {
            return Err(Failure::NamingSourceUnreadable(
                message(&[
                    "bench_filename: ",
                    &suffixed.repr(),
                    " exists but its measurement timestamp is unreadable",
                ])
                .to_string(),
            ));
        }
        if stamp_equals(*stamp2, &crate::wire_text::wire_text(&generated)) {
            return Ok(suffixed);
        }
        let first =
            base_stamp.map_or_else(|| WireText::from("-").to_string(), ReportValue::display);
        return Err(Failure::NamingCollisionExhausted(
            message(&[
                "bench_filename: both ",
                &base.repr(),
                " and ",
                &suffixed.repr(),
                " are occupied by OTHER measurements (",
                &first,
                ", ",
                &stamp2.display(),
                ") — canon permits only unsuffixed or a single _MM_SS suffix",
            ])
            .to_string(),
        ));
    }
    let occupants = slot_occupants(
        &existing_map,
        &token,
        &crate::wire_text::wire_text(&combination),
        Some((&minute, &second)),
    );
    let slot = py(&format!(
        "suffix({}_{}_{},{})",
        token.to_utf8().unwrap_or_default(),
        minute.to_utf8().unwrap_or_default(),
        second.to_utf8().unwrap_or_default(),
        combination
    ));
    if !matches!(
        align_or_fail(&occupants, &crate::wire_text::wire_text(&generated), &slot)?,
        Alignment::OtherMeasurement
    ) {
        return Ok(suffixed);
    }
    let names: Vec<String> = occupants.iter().map(|o| o.name.repr()).collect();
    Err(Failure::NamingCollisionExhausted(format!(
            "bench_filename: suffix slot {} is occupied by OTHER measurement(s) [{}] of a sibling kind — canon permits only unsuffixed or a single _MM_SS suffix",
            suffixed.repr(),
            names.join(", ")
        )))
}
