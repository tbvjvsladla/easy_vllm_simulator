//! Measurement-tool container pin resolution: the library of `resolve_bench_tool.py`.
//!
//! The pin file (`bench_tool_pin.json`) declares the image of a measurement tool; this module reads one row of it
//! ([`load_pin`]), says which digests the row knows ([`accepted_digests`]), compares them with what the local
//! engine reports ([`classify`]) and asks the engine for that report ([`inspect`]). The digest is a provenance
//! fact, not a gate: a digest the record does not know is returned as `matches_record == Some(false)` and never
//! refused. Only an image that is **absent** is a failure, and the image is never pulled.
//!
//! The installed resolver reads native JSON and carries a selected pin and observed digests into classification.
//! The public value functions also serve callers of the original Python-shaped API.
use crate::error::ErrorKind;

use crate::campaign_record::{record_int, record_points, CampaignField, CampaignRecord};
use crate::captured_process::{
    captured_text, run_captured_in_with_display, seconds_text, ChildSettings,
};
use crate::dataset_commands::exec_argument;
use crate::dataset_prep::{is_os_or_value_error, read_text};
use crate::guidellm::Failure;
use crate::repeat_text::cat;
use crate::wire_text::{os_text, wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::{self, Record, Text};
use agent_runtime_support::serde_json;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::time::Duration;

/// The tool that is resolved when none is named.
pub const DEFAULT_TOOL: &str = "guidellm";
/// The image is on this node: its digest is recorded and the run proceeds.
pub const RC_OK: i32 = 0;
/// Argument or record-file error.
pub const RC_ARGS: i32 = 2;
/// The image is absent: it must be staged beforehand (no automatic pull, the airgap-safe invariant).
pub const RC_ABSENT: i32 = 3;
/// What the digest in a result was measured with.
pub const DIGEST_SOURCE: &str = "measured(docker image inspect .RepoDigests)";
/// Environment variable naming the default pin file. The launcher sets it to the file that ships beside the
/// scripts; a direct run of the binary falls back to the pin file of the crate's parent folder in the node's tree.
pub const PIN_PATH_ENV: &str = "BENCH_TOOL_PIN_PATH";

const INSPECT_TIMEOUT: Duration = Duration::from_secs(120);

/// Where the pin file is when the caller names none (`PIN_RELATIVE` of the original).
pub fn default_pin_path() -> WireText {
    match std::env::var_os(PIN_PATH_ENV) {
        Some(path) if !path.is_empty() => {
            os_text(std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()))
        }
        _ => wire_text(&format!(
            "{}/../bench_tool_pin.json",
            env!("CARGO_MANIFEST_DIR")
        )),
    }
}

fn pin_error(message: WireText) -> Failure {
    Failure::Pin(message.to_string())
}

/// `except PinError`: the failures [`load_pin`] raises for a record that cannot be judged.
pub fn is_pin_error(failure: &Failure) -> bool {
    matches!(failure, Failure::Pin(_))
}

// ── dict(...) ───────────────────────────────────────────────────────────────────

fn sequence_error(index: usize, length: usize) -> Failure {
    Failure::builtin(
        ErrorKind::ValueError,
        &format!("dictionary update sequence element #{index} has length {length}; 2 is required"),
    )
}

fn ensure_hashable(value: CampaignField<'_>) -> Result<(), Failure> {
    if value.is_array() || value.is_object() {
        return Err(Failure::builtin(
            ErrorKind::TypeError,
            &format!("unhashable type: '{}'", value.type_name()),
        ));
    }
    Ok(())
}

fn elements(value: &Record) -> Result<Vec<Record>, Failure> {
    let mut items = Vec::new();
    CampaignField::Open(value).visit_items(|item| {
        items.push(item.to_record().into_open());
        Ok(())
    })?;
    Ok(items)
}

/// Python scalar keys retain their original spelling when an equal key replaces the value.
fn scalar_key(value: &Record) -> (Option<String>, Text<'static>) {
    match value {
        Record::String(text) => (Some(format!("text:{}", value.repr())), text.clone()),
        Record::Null => (Some("null".to_owned()), "null".to_owned().into()),
        Record::Bool(flag) => (
            Some(format!("n:{}", u8::from(*flag))),
            flag.to_string().into(),
        ),
        Record::Integer(number) => (Some(format!("n:{number}")), number.clone().into()),
        Record::Float(number) => {
            let spelling = match *number {
                value if value.is_nan() => "NaN".to_owned(),
                f64::INFINITY => "Infinity".to_owned(),
                f64::NEG_INFINITY => "-Infinity".to_owned(),
                value => agent_runtime_support::repr_text::exact::float_repr(value),
            };
            let identity = if number.is_nan() {
                None
            } else if number.is_finite() && number.fract() == 0.0 {
                Some(format!("n:{number:.0}"))
            } else {
                Some(format!("float:{spelling}"))
            };
            (identity, spelling.into())
        }
        _ => unreachable!("only scalar values are hashable"),
    }
}

/// Copy a record or coerce a sequence of two-item entries into an ordered object.
fn pin_row(value: CampaignField<'_>) -> Result<Record, Failure> {
    let value = value.to_record().into_open();
    if matches!(&value, Record::Object(_)) {
        return Ok(value);
    }
    let mut entries: Vec<(Option<String>, Text<'static>, Record)> = Vec::new();
    for (index, element) in elements(&value)?.iter().enumerate() {
        let pair = elements(element).map_err(|_| {
            Failure::builtin(
                ErrorKind::TypeError,
                &format!(
                    "cannot convert dictionary update sequence element #{index} to a sequence"
                ),
            )
        })?;
        let [key, value] =
            <[Record; 2]>::try_from(pair).map_err(|items| sequence_error(index, items.len()))?;
        ensure_hashable(CampaignField::Open(&key))?;
        let (identity, spelling) = scalar_key(&key);
        if let Some((_, _, current)) = identity.as_ref().and_then(|key| {
            entries
                .iter_mut()
                .find(|(existing, _, _)| existing.as_ref() == Some(key))
        }) {
            *current = value;
        } else {
            entries.push((identity, spelling, value));
        }
    }
    Ok(Record::Object(
        entries
            .into_iter()
            .map(|(_, key, value)| (key, value))
            .collect(),
    ))
}

// ── load_pin ────────────────────────────────────────────────────────────────────

/// `open(path)` accepts text paths here; any other type is the `TypeError` Python raises for a path. An integer
/// would be a file descriptor, which is not modelled and is refused as such.
fn pin_path_text(path: &Record) -> Result<WireText, Failure> {
    match path {
        Record::String(text) => Ok(WireText::from_code_points(text.code_points().collect())),
        Record::Integer(_) | Record::Bool(_) => Err(Failure::builtin(
            ErrorKind::NotImplementedError,
            "an integer file descriptor as the pin path is not modelled",
        )),
        other => Err(Failure::builtin(
            ErrorKind::TypeError,
            &format!(
                "expected str, bytes or os.PathLike object, not {}",
                other.type_name()
            ),
        )),
    }
}

/// An unreadable file, undecodable text or malformed JSON is a pin error.
fn read_pin_document(path: &WireText) -> Result<CampaignRecord, Failure> {
    let read = read_text(path).and_then(|text| {
        CampaignRecord::parse_text(&text)
            .map_err(|error| crate::repeat_api_cli::wire_load_failure(&error))
    });
    match read {
        Err(failure) if is_os_or_value_error(&failure) => Err(pin_error(cat!(
            "기록 파일을 읽을 수 없다(",
            path,
            "): ",
            &failure.message(),
        ))),
        result => result,
    }
}

/// `sorted(mapping)` as `str(list)`: the keys in code point order, shown the way a list of strings is.
fn sorted_keys_text(map: CampaignField<'_>) -> String {
    let mut keys = Vec::new();
    // This helper is called only with a selected object.
    map.visit_items(|key| {
        if let Some(text) = key.text_points() {
            keys.push(text);
        }
        Ok(())
    })
    .expect("selected mapping");
    keys.sort_by(|left, right| left.code_points().cmp(right.code_points()));
    format!(
        "[{}]",
        keys.iter()
            .map(WireText::repr)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// `key in mapping` for a key of any type: unhashable keys are a `TypeError`; only a string can be a key of a
/// JSON object.
fn member<'a>(
    map: CampaignField<'a>,
    key: CampaignField<'_>,
) -> Result<Option<CampaignField<'a>>, Failure> {
    ensure_hashable(key)?;
    let Some(text) = key.text_points() else {
        return Ok(None);
    };
    if let CampaignField::Open(record) = map {
        Ok(record
            .members()
            .iter()
            .find(|(field, _)| field.code_points().eq(text.code_points()))
            .map(|(_, value)| CampaignField::Open(value)))
    } else {
        Ok(text.to_utf8().and_then(|text| map.get(&text)))
    }
}

fn select_pin<'a>(
    document: CampaignField<'a>,
    tool: CampaignField<'_>,
    version: CampaignField<'a>,
) -> Result<(CampaignField<'a>, CampaignField<'a>), Failure> {
    let tools = document
        .checked_get("tools")?
        .filter(|tools| tools.is_object());
    let entry = match tools {
        Some(tools) => member(tools, tool)?,
        None => None,
    };
    let Some(entry) = entry else {
        let listed = tools.map_or_else(|| "없음".to_string(), sorted_keys_text);
        return Err(pin_error(cat!(
            "기록에 도구 ",
            &tool.repr(),
            " 이 없다(있는 것: ",
            &listed,
            ")",
        )));
    };
    let tool_name = tool.display_text();
    let versions = entry.checked_get("versions")?;
    let Some(versions) = versions.filter(|versions| versions.is_object() && versions.truthy())
    else {
        return Err(pin_error(
            cat!(
                "기록 ",
                &tool_name,
                // plan_26111708 B L8: the remedy names the live `resolve_guidellm.sh` launcher.
                ".versions 가 비었다 — 스테이징한 버전이 없다(resolve_guidellm.sh --record 로 먼저 해소·스테이징하라)",
            ),
        ));
    };
    let wanted = if version.truthy() {
        version
    } else {
        entry.get("default_version").unwrap_or(CampaignField::NULL)
    };
    let Some(chosen) = member(versions, wanted)? else {
        return Err(pin_error(cat!(
            "기록에 ",
            &tool_name,
            " 버전 ",
            &wanted.repr(),
            " 이 없다(있는 것: ",
            &sorted_keys_text(versions),
            ") — 버전을 스테이징하라",
        )));
    };
    Ok((chosen, wanted))
}

fn pin_fields(
    row: CampaignField<'_>,
    tool: &WireText,
    version: &WireText,
) -> Result<(WireText, Option<WireText>), Failure> {
    let image_ref = row.get("image_ref").and_then(CampaignField::text_points);
    let Some(image_ref) = image_ref.filter(|text| !text.is_blank()) else {
        return Err(pin_error(cat!(
            "기록 ",
            tool,
            ".",
            version,
            ".image_ref 가 비었다",
        )));
    };
    let index = row.get("index_digest").unwrap_or(CampaignField::NULL);
    if index.is_null() {
        return Ok((image_ref, None));
    }
    if let Some(text) = index.text_points().filter(|text| {
        text.code_points()
            .collect::<Vec<_>>()
            .starts_with(&[115, 104, 97, 50, 53, 54, 58])
    }) {
        return Ok((image_ref, Some(text)));
    }
    Err(pin_error(cat!(
        "기록 ",
        tool,
        ".",
        version,
        ".index_digest 가 sha256: 로 시작하지 않는다(",
        &index.repr(),
        ")",
    )))
}

/// The selected record's own fields, with `version` added. Any falsy version selects `default_version`.
pub fn load_pin(path: &Record, tool: &Record, version: &Record) -> Result<Record, Failure> {
    let document = read_pin_document(&pin_path_text(path)?)?;
    let tool = CampaignField::Open(tool);
    let (chosen, wanted) = select_pin(document.value(), tool, CampaignField::Open(version))?;
    let mut row = pin_row(chosen)?;
    row.set("version", wanted.to_record().into_open());
    pin_fields(
        CampaignField::Open(&row),
        &tool.display_text().into(),
        &wanted.display_text().into(),
    )?;
    Ok(row)
}

/// The fields used by the installed resolver. Version source is an open JSON field.
pub(crate) struct Pin {
    pub(crate) version: WireText,
    pub(crate) image_ref: WireText,
    pub(crate) index_digest: Option<WireText>,
    pub(crate) version_source: CampaignRecord,
    digests: AcceptedDigests,
}

pub(crate) fn load_installed_pin(
    path: &WireText,
    tool: &WireText,
    version: Option<&WireText>,
) -> Result<Pin, Failure> {
    let document = read_pin_document(path)?;
    let tool_value = CampaignRecord::from_text(tool.clone());
    let version = version
        .cloned()
        .map_or(CampaignRecord::NULL, CampaignRecord::from_text);
    let (chosen, wanted) = select_pin(document.value(), tool_value.value(), version.value())?;
    let coerced;
    let row = if chosen.is_object() {
        chosen
    } else {
        coerced = pin_row(chosen)?;
        CampaignField::Open(&coerced)
    };
    let version = wanted.display_text();
    let (image_ref, index_digest) = pin_fields(row, tool, &crate::wire_text::wire_text(&version))?;
    let mut digests = AcceptedDigests::default();
    if let Some(index) = &index_digest {
        digests.insert_text(index);
    }
    digests.add_platforms(row.get("platform_digests"));
    Ok(Pin {
        version: version.into(),
        image_ref,
        index_digest,
        version_source: row
            .get("version_source")
            .unwrap_or(CampaignField::NULL)
            .to_record(),
        digests,
    })
}

// ── accepted_digests / classify ─────────────────────────────────────────────────

/// The digests a record knows: the index digest and every platform manifest digest. The set is for comparison, not
/// for judgement, and is not narrowed to a platform: the question is "is this the pinned tool", not "is the
/// architecture right" (the engine enforces the latter itself).
#[derive(Debug, Default)]
pub struct AcceptedDigests {
    /// The digests that are strings, in code point order (what `sorted()` of them gives).
    texts: BTreeSet<Vec<u32>>,
    /// A truthy index digest that is not a string still makes the set non-empty, and can never match a digest.
    has_non_text_member: bool,
}

impl AcceptedDigests {
    /// `not digests`.
    pub fn is_empty(&self) -> bool {
        self.texts.is_empty() && !self.has_non_text_member
    }

    pub fn contains(&self, digest: &[u32]) -> bool {
        self.texts.contains(digest)
    }

    pub fn texts(&self) -> impl Iterator<Item = WireText> + '_ {
        self.texts
            .iter()
            .map(|points| WireText::from_code_points(points.clone()))
    }

    fn insert_text(&mut self, text: &WireText) {
        self.texts.insert(text.code_points().collect());
    }

    fn add_platforms(&mut self, platforms: Option<CampaignField<'_>>) {
        if let Some(platforms) = platforms {
            for (_, value) in platforms.members() {
                if let Some(text) = value.text_points().filter(|text| !text.is_empty()) {
                    self.insert_text(&text);
                }
            }
        }
    }
}

/// `accepted_digests(entry)`: `index_digest` when truthy (it must then be hashable) plus the non-empty string
/// values of `platform_digests` when that is an object.
pub fn accepted_digests(entry: &Record) -> Result<AcceptedDigests, Failure> {
    accepted_digest_fields(CampaignField::Open(entry))
}

fn accepted_digest_fields(entry: CampaignField<'_>) -> Result<AcceptedDigests, Failure> {
    let index = entry.checked_get("index_digest")?;
    let mut digests = AcceptedDigests::default();
    if let Some(index) = index.filter(|index| index.truthy()) {
        if let Some(text) = index.text_points() {
            digests.insert_text(&text);
        } else {
            ensure_hashable(index)?;
            digests.has_non_text_member = true;
        }
    }
    digests.add_platforms(entry.get("platform_digests"));
    Ok(digests)
}

/// What a classification decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Resolution {
    Resolved,
    Absent,
}

impl Resolution {
    pub fn code(&self) -> i32 {
        match self {
            Resolution::Resolved => RC_OK,
            Resolution::Absent => RC_ABSENT,
        }
    }

    pub fn status(&self) -> &'static str {
        match self {
            Resolution::Resolved => "resolved",
            Resolution::Absent => "absent",
        }
    }
}

/// `(rc, observed digest, matches record)`.
#[derive(Debug, PartialEq, Eq)]
pub struct Classification {
    pub resolution: Resolution,
    /// The digest that was seen: the smallest observed one the record knows, else the smallest observed one.
    pub observed_digest: Option<WireText>,
    /// `Some(true)`: a known digest was observed; `Some(false)`: the record knows digests, none was observed;
    /// `None`: the comparison did not take place (nothing observable, or the record knows no digest).
    pub matches_record: Option<bool>,
}

impl Classification {
    fn absent() -> Self {
        Self {
            resolution: Resolution::Absent,
            observed_digest: None,
            matches_record: None,
        }
    }

    /// The tuple the original returns.
    pub fn to_value(&self) -> Record {
        Record::Array(vec![
            record_int(self.resolution.code()),
            self.observed_digest
                .clone()
                .map_or(Record::Null, record_points),
            self.matches_record.map_or(Record::Null, Record::Bool),
        ])
    }
}

fn record_digest(observed: &mut BTreeSet<Vec<u32>>, text: &WireText) {
    let points = text.code_points().collect::<Vec<_>>();
    if let Some(at) = points.iter().position(|&point| point == u32::from('@')) {
        observed.insert(points[at + 1..].to_vec());
    }
}

/// The digests (the part after the first `@`) of every item of a `RepoDigests` list that has one, in code point
/// order and without repeats. Items follow Python's `"@" in item` and `item.split("@", 1)`.
fn observed_digests(repo_digests: CampaignField<'_>) -> Result<BTreeSet<Vec<u32>>, Failure> {
    let mut observed = BTreeSet::new();
    repo_digests.visit_items(|item| {
        if let Some(text) = item.text_points() {
            record_digest(&mut observed, &text);
        } else if matches!(item.type_name(), "list" | "tuple" | "dict") {
            let mut holds_at = false;
            item.visit_items(|member| {
                holds_at |= member.text_is("@");
                Ok(())
            })?;
            if holds_at {
                return Err(Failure::builtin(
                    ErrorKind::AttributeError,
                    &format!("'{}' object has no attribute 'split'", item.type_name()),
                ));
            }
        } else {
            return Err(Failure::builtin(
                ErrorKind::TypeError,
                &format!("argument of type '{}' is not iterable", item.type_name()),
            ));
        }
        Ok(())
    })?;
    Ok(observed)
}

/// Compare the observed digests with the selected pin.
pub fn classify(entry: &Record, repo_digests: &Record) -> Result<Classification, Failure> {
    classify_fields(
        CampaignField::Open(entry),
        CampaignField::Open(repo_digests),
    )
}

pub(crate) fn classify_fields(
    entry: CampaignField<'_>,
    repo_digests: CampaignField<'_>,
) -> Result<Classification, Failure> {
    if repo_digests.is_null() {
        return Ok(Classification::absent());
    }
    let observed = observed_digests(repo_digests)?;
    let known = accepted_digest_fields(entry)?;
    Ok(classify_digests(observed, &known))
}

fn classify_digests(observed: BTreeSet<Vec<u32>>, known: &AcceptedDigests) -> Classification {
    if let Some(hit) = observed.iter().find(|digest| known.contains(digest)) {
        return Classification {
            resolution: Resolution::Resolved,
            observed_digest: Some(WireText::from_code_points(hit.clone())),
            matches_record: Some(true),
        };
    }
    Classification {
        resolution: Resolution::Resolved,
        observed_digest: observed
            .iter()
            .next()
            .map(|digest| WireText::from_code_points(digest.clone())),
        matches_record: if known.is_empty() { None } else { Some(false) },
    }
}

// ── inspect ─────────────────────────────────────────────────────────────────────

fn inspect_document(
    image_ref: &WireText,
    reference: OsString,
) -> Result<Option<WireText>, Failure> {
    let command = [
        OsString::from("docker"),
        OsString::from("image"),
        OsString::from("inspect"),
        reference,
        OsString::from("--format"),
        OsString::from("{{json .RepoDigests}}"),
    ];
    let captured = run_captured_in_with_display(
        &command,
        || {
            format!(
                "['docker', 'image', 'inspect', {}, '--format', '{{{{json .RepoDigests}}}}']",
                image_ref.repr()
            )
        },
        INSPECT_TIMEOUT,
        &seconds_text(INSPECT_TIMEOUT),
        &ChildSettings::default(),
    )?;
    let stdout = captured_text(&captured.stdout)?;
    captured_text(&captured.stderr)?;
    if captured.status != 0 {
        return Ok(None);
    }
    Ok(Some(stdout.strip()))
}

fn decode_inspection(document: &WireText) -> Result<Option<Vec<Record>>, Failure> {
    match wire::from_code_points(document.code_points(), false) {
        Ok(Record::Array(items)) => Ok(Some(items)),
        Ok(_) => Ok(None),
        Err(error @ wire::Error::TooDeep { .. }) => {
            Err(crate::repeat_api_cli::wire_load_failure(&error))
        }
        Err(_) => Ok(None),
    }
}

/// Inspect the local image, decoding both streams even when Docker fails. This operation never pulls.
pub fn inspect(image_ref: &Record) -> Result<Option<Vec<Record>>, Failure> {
    let image = CampaignField::Open(image_ref);
    let reference = exec_argument(image)?;
    match inspect_document(
        &crate::wire_text::wire_text(&image.display_text()),
        reference,
    )? {
        Some(document) => decode_inspection(&document),
        None => Ok(None),
    }
}

pub(crate) fn resolve_installed_pin(pin: &Pin) -> Result<Classification, Failure> {
    let reference =
        crate::pyfs::os_string(&pin.image_ref).map_err(crate::pyfs::FsFailure::into_failure)?;
    let Some(document) = inspect_document(&pin.image_ref, reference)? else {
        return Ok(Classification::absent());
    };
    let observed = match document
        .to_utf8()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
    {
        Some(items) => {
            let mut observed = BTreeSet::new();
            for item in items {
                record_digest(&mut observed, &wire_text(&item));
            }
            observed
        }
        None => match decode_inspection(&document)? {
            Some(items) => observed_digests(CampaignField::Open(&Record::Array(items)))?,
            None => return Ok(Classification::absent()),
        },
    };
    Ok(classify_digests(observed, &pin.digests))
}

#[cfg(test)]
mod capture_tests {
    use super::*;

    #[test]
    fn the_production_limit_is_120_seconds_and_integral_seconds_have_no_fraction() {
        assert_eq!(INSPECT_TIMEOUT, Duration::from_secs(120));
        assert_eq!(seconds_text(INSPECT_TIMEOUT), "120");
        assert_eq!(seconds_text(Duration::from_millis(300)), "0.3");
    }
}
