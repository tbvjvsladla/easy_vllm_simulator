//! Rust port of `adversarial-benchmark/scripts/classify_cell.py`: the three-way close of a broad-search cell
//! (`serve_failed` / `measurement_void` / `measured`, plus `not_measured`), the cause of a void read from node
//! blackbox events by **time correlation**, and the `bench_mode` (full or lite) decision with its durable record.
//!
//! Public operations take ordered JSON records. Typed moments and native failures
//! preserve how timestamps and tolerances are handled.
//!
//! Reused, not copied: the repeat condition and summary come from [`crate::repeat_axis`], the lite verdict vocabulary
//! from [`crate::lite_metrics`], the full-bench tool token from [`crate::guidellm`]. The two owners that are not ported
//! yet (`node_identity.sh`, `node_role_contract.py`) are asked, never re-implemented ([`crate::classify_cell_owner`]).
//!
//! Names follow the original wire (`generated_by="classify_cell.py"`, the Korean notes, key order).
use crate::error::ErrorKind;

use crate::campaign_record::{CampaignField, CampaignRecord};
use crate::classify_cell_owner::{Descriptor, Owners};
use crate::guidellm::{Failure, BENCH_TOOL};
use crate::lite_metrics::{open_target, read_descriptor, read_lite_verdict_record, OpenTarget};
use crate::ospath;
use crate::pyfs::{os_error_kind, os_string};
use crate::repeat_api_cli::wire_load_failure;
use crate::repeat_axis::{repetition_field, summarize_record, SummarizeRequest};
use crate::repeat_text::cat;
use crate::report_support::ReportValue;
use crate::typed_wire::Argument;
use crate::utc::{parse_instant_field, InstantFailure, UtcInstant};
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::{self, Record};
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive};

pub const OUTCOME_SERVE_FAILED: &str = "serve_failed";
pub const OUTCOME_MEASUREMENT_VOID: &str = "measurement_void";
pub const OUTCOME_MEASURED: &str = "measured";
pub const OUTCOME_NOT_MEASURED: &str = "not_measured";

/// Events that mean a kill was **carried out** (`*_trip` is the judgement and `*_trip_dryrun` is observation only).
pub const KILL_EVENT_KINDS: [&str; 3] = ["watchdog_kill_ack", "thermal_kill_ack", "earlyoom_kill"];
/// The judgement just before the kill; supporting evidence only.
pub const TRIP_EVENT_KINDS: [&str; 2] = ["watchdog_trip", "thermal_trip"];

pub const BENCH_MODE_FULL: &str = "full";
pub const BENCH_MODE_LITE: &str = "lite";
pub const BENCH_MODES: [&str; 2] = [BENCH_MODE_FULL, BENCH_MODE_LITE];
pub const DOWNGRADE_RUN_FAILED: &str = "run_failed";
pub const DOWNGRADE_BLACKBOX_KILL: &str = "blackbox_kill";
pub const DOWNGRADE_REASONS: [&str; 2] = [DOWNGRADE_RUN_FAILED, DOWNGRADE_BLACKBOX_KILL];
pub const BENCH_MODE_SOURCE_DECLARED_PREFIX: &str = "declared(";
pub const BENCH_MODE_RECORD_NAME: &str = "bench_mode.json";

pub const CORRELATION_MATCHED: &str = "matched";
pub const CORRELATION_MISS: &str = "miss";
pub const CORRELATION_NOT_SCANNED: &str = "not_scanned";
pub const CORRELATION_UNAVAILABLE: &str = "unavailable";
pub const CORRELATION_NOT_APPLICABLE: &str = "not_applicable";
pub const DOWNGRADE_CORRELATIONS: [&str; 5] = [
    CORRELATION_MATCHED,
    CORRELATION_MISS,
    CORRELATION_NOT_SCANNED,
    CORRELATION_UNAVAILABLE,
    CORRELATION_NOT_APPLICABLE,
];

pub const EVENTS_LOCAL_PARTS: [&str; 2] = ["docs", "logs"];
pub const EVENTS_RECOVERED_PARTS: [&str; 3] = ["sync_staging", "sub_docs", "logs"];
pub const MEASURED_NODE_CLUSTER: &str = "cluster";

pub const NODE_SCAN_MATCHED: &str = "matched";
pub const NODE_SCAN_MISS: &str = "miss";
pub const NODE_SCAN_NOT_SCANNED: &str = "not_scanned";
pub const NODE_SCAN_NOT_COVERED: &str = "not_covered";
pub const NODE_SCAN_SKEW_UNDECLARED: &str = "skew_undeclared";
pub const NODE_SCAN_STATUSES: [&str; 5] = [
    NODE_SCAN_MATCHED,
    NODE_SCAN_MISS,
    NODE_SCAN_NOT_SCANNED,
    NODE_SCAN_NOT_COVERED,
    NODE_SCAN_SKEW_UNDECLARED,
];
/// The place-holder node of a target set the plan could not determine (not a path component; never read).
pub const UNIDENTIFIED_NODE: &str = "(미정)";

/// `LITE_VOID_REASONS`: the lite verdicts that explain a failed measurement, and the void reason each becomes.
pub const LITE_VOID_REASONS: [(&str, &str); 2] = [
    ("measurement_path_failed", "lite_measurement_path_failed"),
    ("server_failed", "lite_server_failed"),
];

/// What the program writes to stderr while it works (`sys.stderr.write` of the original), in order.
#[derive(Debug, Default)]
pub struct Diagnostics {
    pub stderr: WireText,
}

impl Diagnostics {
    pub fn write(&mut self, text: &WireText) {
        self.stderr.push_text(text);
    }
}

fn text_value(text: WireText) -> Record {
    Record::from_text(text)
}

fn dict_from(entries: Vec<(&str, Record)>) -> Record {
    Record::object(entries)
}

fn dict_of(value: &Record) -> Option<&Record> {
    value.is_object().then_some(value)
}

fn or_none(value: Option<&Record>) -> Record {
    value.cloned().unwrap_or(Record::Null)
}

fn is_text(value: &Record, expected: &str) -> bool {
    value.text_is(expected)
}

fn iterate(value: &Record) -> Result<Vec<Record>, Failure> {
    Ok(ReportValue::items(value)?.into_owned())
}

fn join_values(separator: &str, values: &[Record]) -> Result<WireText, Failure> {
    let mut text = WireText::default();
    for (index, value) in values.iter().enumerate() {
        let value = value.as_text().ok_or_else(|| {
            Failure::builtin(
                ErrorKind::TypeError,
                &format!(
                    "sequence item {index}: expected str instance, {} found",
                    value.type_name()
                ),
            )
        })?;
        if index != 0 {
            text.push_str(separator);
        }
        text.push_text(&crate::wire_text::wire_text(&value));
    }
    Ok(text)
}

fn ensure_hashable(value: &Record) -> Result<(), Failure> {
    if matches!(value, Record::Array(_) | Record::Object(_)) {
        return Err(Failure::builtin(
            ErrorKind::TypeError,
            &format!("unhashable type: '{}'", value.type_name()),
        ));
    }
    Ok(())
}

pub(crate) fn equals(left: &Record, right: &Record) -> bool {
    left.same_value(right)
}

fn equals_zero(value: &Record) -> bool {
    CampaignField::Open(value).number().is_some_and(|number| {
        number
            .order(&crate::campaign_record::RecordNumber::Int(0.into()))
            .is_some_and(std::cmp::Ordering::is_eq)
    })
}

fn type_error(message: &str) -> Failure {
    Failure::builtin(ErrorKind::TypeError, message)
}

fn fspath(value: &Record) -> Result<WireText, Failure> {
    ospath::fspath_field(CampaignField::Open(value))
}

fn str_list(items: &[&str]) -> Record {
    Record::Array(items.iter().map(|item| Record::string(item)).collect())
}

/// `_path_segment(value)`: a name usable as one path component (`..` and separators are refused; a leading `.` too).
pub fn path_segment(value: &Record) -> bool {
    value
        .as_text()
        .is_some_and(|text| segment_text(&text.into()))
}

pub(crate) fn segment_text(text: &WireText) -> bool {
    !text.is_empty()
        && !text
            .code_points()
            .collect::<Vec<_>>()
            .contains(&u32::from('/'))
        && text.code_points().collect::<Vec<_>>().first() != Some(&u32::from('.'))
}

fn timedelta_seconds_micros(seconds: &Record) -> Result<i128, Failure> {
    use crate::campaign_record::RecordNumber;
    use agent_runtime_support::decimal::int_from_float;

    const MICROS_PER_SECOND: i64 = 1_000_000;
    const MICROS_PER_DAY: i64 = 86_400 * MICROS_PER_SECOND;
    const MAX_DAYS: i64 = 999_999_999;

    let total = match CampaignField::Open(seconds).number() {
        Some(RecordNumber::Int(seconds)) => seconds * MICROS_PER_SECOND,
        Some(RecordNumber::Float(seconds)) => {
            let mut total = int_from_float(seconds.trunc())? * MICROS_PER_SECOND;
            let partial = seconds.fract() * MICROS_PER_SECOND as f64;
            total += partial.trunc() as i64;
            let fraction = partial.fract();
            let mut rounded = fraction.round();
            if (rounded - fraction).abs() == 0.5 {
                let odd = f64::from(u8::from(total.magnitude().bit(0)));
                rounded = 2.0 * ((fraction + odd) * 0.5).round() - odd;
            }
            total + BigInt::from(rounded as i64)
        }
        None => {
            return Err(type_error(&format!(
                "unsupported type for timedelta seconds component: {}",
                seconds.type_name(),
            )))
        }
    };
    let mut days: BigInt = &total / MICROS_PER_DAY;
    if (&total % MICROS_PER_DAY).is_negative() {
        days -= 1;
    }
    let days = days.to_i32().ok_or_else(|| {
        Failure::builtin(
            ErrorKind::OverflowError,
            "Python int too large to convert to C int",
        )
    })?;
    if i64::from(days).abs() > MAX_DAYS {
        return Err(Failure::builtin(
            ErrorKind::OverflowError,
            &format!("days={days}; must have magnitude <= {MAX_DAYS}"),
        ));
    }
    Ok(total.to_i128().expect("a validated timedelta fits in i128"))
}

// ── time ────────────────────────────────────────────────────────────────────────

/// `_utc(value, field)`: an ISO-8601 text with a UTC offset as an instant. `ClassifyError` for text that cannot be
/// judged; the `OverflowError` of `astimezone` is a different failure and is not caught by callers that catch the
/// first.
pub fn parse_utc(value: &Record, field: &str) -> Result<UtcInstant, Failure> {
    parse_event_utc(CampaignField::Open(value), field)
}

pub(crate) fn parse_event_utc(
    value: CampaignField<'_>,
    field: &str,
) -> Result<UtcInstant, Failure> {
    parse_instant_field(value).map_err(|why| match why {
        InstantFailure::NotUtf8 => Failure::Classify(format!("{field} is not valid UTF-8")),
        InstantFailure::NotText => Failure::Classify(
            cat!(
                field,
                " 는 ISO-8601 UTC 문자열이어야 한다(받은 값: ",
                &value.repr(),
                ")"
            )
            .to_string(),
        ),
        InstantFailure::Unreadable(reason) => Failure::Classify(
            cat!(
                field,
                " 를 시각으로 읽을 수 없다(",
                &value.repr(),
                "): ",
                &reason
            )
            .to_string(),
        ),
        InstantFailure::NoTimezone => {
            Failure::Classify(cat!(field, " 에 타임존이 없다(", &value.repr(), ")").to_string())
        }
        InstantFailure::OutOfRange => {
            Failure::builtin(ErrorKind::OverflowError, "date value out of range")
        }
    })
}

fn is_classify_error(failure: &Failure) -> bool {
    matches!(failure, Failure::Classify(_))
}

/// A value that stands where the original expects a `datetime`: an instant, or a value of another type whose first use
/// as a `datetime` raises the `TypeError` Python's arithmetic raises (the operation is named when it is used, as
/// Python names it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    At(UtcInstant),
    /// A value of this type (`type(value).__name__`), not a `datetime`.
    Other(&'static str),
}

impl Moment {
    /// `moment + timedelta(microseconds=delta_micros)` (`operator` is `+` or `-` as the original wrote it).
    fn shifted(self, delta_micros: i128, operator: &str) -> Result<UtcInstant, Failure> {
        match self {
            Moment::At(instant) => instant.shifted_by_micros(delta_micros).ok_or_else(|| {
                Failure::builtin(ErrorKind::OverflowError, "date value out of range")
            }),
            Moment::Other(type_name) => Err(type_error(&format!(
                "unsupported operand type(s) for {operator}: '{type_name}' and 'datetime.timedelta'"
            ))),
        }
    }
}

/// `_iso(ts)`.
fn iso(instant: Option<UtcInstant>) -> Record {
    instant.map_or(Record::Null, |ts| Record::string(&ts.evaluated_text()))
}

// ── event windows ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
enum EventKind {
    Kill(&'static str),
    Trip(&'static str),
}

impl EventKind {
    fn from_field(value: CampaignField<'_>) -> Option<Self> {
        KILL_EVENT_KINDS
            .into_iter()
            .find(|name| value.text_is(name))
            .map(Self::Kill)
            .or_else(|| {
                TRIP_EVENT_KINDS
                    .into_iter()
                    .find(|name| value.text_is(name))
                    .map(Self::Trip)
            })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Kill(name) | Self::Trip(name) => name,
        }
    }

    fn executed(self) -> bool {
        matches!(self, Self::Kill(_))
    }
}

struct WindowEvent {
    timestamp: WireText,
    kind: EventKind,
    source: CampaignRecord,
    mode: CampaignRecord,
    targets: CampaignRecord,
    node: Option<CampaignRecord>,
}

impl WindowEvent {
    fn into_record(self) -> Record {
        let mut row = Record::object([
            ("ts", Record::from_text(self.timestamp)),
            ("kind", Record::string(self.kind.name())),
            ("source", self.source.into_open()),
            ("mode", self.mode.into_open()),
            ("targets", self.targets.into_open()),
        ]);
        if let Some(node) = self.node {
            row.set("node", node.into_open());
        }
        row
    }
}

fn order_events(events: &mut [WindowEvent]) {
    // The evidence is ordered by the original timestamp spelling. Stable ties keep scan and line order.
    events.sort_by(|left, right| {
        left.timestamp
            .code_points()
            .cmp(right.timestamp.code_points())
    });
}

/// `json.loads(text)` as the original's callers see it: `ValueError`s (undecodable text, an oversized integer) are
/// `None`; a document nested beyond the recursion limit escapes as `RecursionError`.
fn readable_event(
    decoded: Result<CampaignRecord, wire::Error>,
) -> Result<Option<CampaignRecord>, Failure> {
    crate::pyfs::optional_json(decoded)
}

/// `kill_events_in_window(event_lines, started, ended, tolerance_s)`: the **carried-out** kill events (and trips)
/// inside `[started - tolerance, ended + tolerance]`. A dry-run is observation only and never counts. Damaged lines are
/// skipped, not read as "no events".
pub fn kill_events_in_window(
    event_lines: &Record,
    started: Moment,
    ended: Moment,
    tolerance_s: &Record,
) -> Result<Record, Failure> {
    kill_window_events(
        CampaignField::Open(event_lines),
        started,
        ended,
        tolerance_s,
    )
}

pub(crate) fn kill_window_events(
    lines: CampaignField<'_>,
    started: Moment,
    ended: Moment,
    tolerance_s: &Record,
) -> Result<Record, Failure> {
    events_in_window_fields(lines, started, ended, tolerance_s).map(window_events_value)
}

fn window_events_value(events: Vec<WindowEvent>) -> Record {
    Record::Array(events.into_iter().map(WindowEvent::into_record).collect())
}

fn window_bounds(
    started: Moment,
    ended: Moment,
    tolerance_s: &Record,
) -> Result<(UtcInstant, UtcInstant), Failure> {
    let delta = timedelta_seconds_micros(tolerance_s)?;
    let lo = started.shifted(-delta, "-")?;
    let hi = ended.shifted(delta, "+")?;
    Ok((lo, hi))
}

fn events_in_window(
    event_lines: &Record,
    started: Moment,
    ended: Moment,
    tolerance_s: &Record,
) -> Result<Vec<WindowEvent>, Failure> {
    events_in_window_fields(
        CampaignField::Open(event_lines),
        started,
        ended,
        tolerance_s,
    )
}

fn events_in_window_fields(
    lines: CampaignField<'_>,
    started: Moment,
    ended: Moment,
    tolerance_s: &Record,
) -> Result<Vec<WindowEvent>, Failure> {
    let (lo, hi) = window_bounds(started, ended, tolerance_s)?;
    let mut hits = Vec::new();
    lines.visit_items(|line| {
        let text = line.text_points().ok_or_else(|| {
            Failure::builtin(
                ErrorKind::AttributeError,
                &format!("'{}' object has no attribute 'strip'", line.type_name()),
            )
        })?;
        let Some(event) = readable_event(CampaignRecord::parse_text(&text.strip()))? else {
            return Ok(());
        };
        let event = event.value();
        let Some(kind) = event.get("kind").and_then(EventKind::from_field) else {
            return Ok(());
        };
        if event
            .get("mode")
            .is_some_and(|mode| mode.text_is("dry-run"))
        {
            return Ok(());
        }
        let field = |name| event.get(name).unwrap_or(CampaignField::NULL);
        let timestamp = field("ts");
        let Some(instant) = event_instant(timestamp)? else {
            return Ok(());
        };
        if lo <= instant && instant <= hi {
            hits.push(WindowEvent {
                timestamp: timestamp
                    .text_points()
                    .expect("an accepted timestamp is text"),
                kind,
                source: field("source").to_record(),
                mode: field("mode").to_record(),
                targets: field("targets").to_record(),
                node: None,
            });
        }
        Ok(())
    })?;
    order_events(&mut hits);
    Ok(hits)
}

/// `_newest_event_ts(lines)`: the latest event time among the readable lines, or `None`.
pub fn newest_event_ts(lines: &Record) -> Result<Option<UtcInstant>, Failure> {
    newest_event_field(CampaignField::Open(lines))
}

pub(crate) fn newest_event_field(lines: CampaignField<'_>) -> Result<Option<UtcInstant>, Failure> {
    let mut newest = None;
    lines.visit_items(|line| {
        let text = line.text_points().ok_or_else(|| {
            type_error(&format!(
                "the JSON object must be str, bytes or bytearray, not {}",
                line.type_name()
            ))
        })?;
        if let Some(event) = readable_event(CampaignRecord::parse_text(&text))? {
            if let Some(timestamp) = event.value().get("ts") {
                newest = newest.max(event_instant(timestamp)?);
            }
        }
        Ok(())
    })?;
    Ok(newest)
}

fn event_instant(timestamp: CampaignField<'_>) -> Result<Option<UtcInstant>, Failure> {
    match parse_event_utc(timestamp, "event.ts") {
        Ok(ts) => Ok(Some(ts)),
        Err(error) if is_classify_error(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// `bool(scan.get("remote"))`-style read of an optional entry.
fn truthy(value: Option<&Record>) -> bool {
    value.is_some_and(Record::is_truthy)
}

/// `correlate_nodes(node_scans, lo, hi, tolerance_s, cross_node_tolerance_s, cross_node_tolerance_source)`: each node's
/// window correlation -> `(hits, downgrade_correlation, per_node)`. No file is read here (a scan carries its lines).
pub fn correlate_nodes(
    node_scans: &Record,
    lo: Moment,
    hi: Moment,
    tolerance_s: &Record,
    cross_node_tolerance_s: &Record,
    cross_node_tolerance_source: &Record,
) -> Result<(Vec<Record>, &'static str, Vec<Record>), Failure> {
    let (hits, correlation, per_node) = correlate_node_events(
        node_scans,
        lo,
        hi,
        tolerance_s,
        cross_node_tolerance_s,
        cross_node_tolerance_source,
    )?;
    Ok((
        hits.into_iter().map(WindowEvent::into_record).collect(),
        correlation,
        per_node,
    ))
}

fn correlate_node_events(
    node_scans: &Record,
    lo: Moment,
    hi: Moment,
    tolerance_s: &Record,
    cross_node_tolerance_s: &Record,
    cross_node_tolerance_source: &Record,
) -> Result<(Vec<WindowEvent>, &'static str, Vec<Record>), Failure> {
    let declared = !matches!(cross_node_tolerance_s, Record::Null);
    let mut hits = Vec::new();
    let mut per_node: Vec<Record> = Vec::new();
    for scan_value in iterate(node_scans)? {
        let scan = &scan_value;
        scan.checked_field("remote")?;
        let remote = truthy(scan.get("remote"));
        let tol = if remote {
            if declared {
                cross_node_tolerance_s.clone()
            } else {
                Record::int(0)
            }
        } else {
            tolerance_s.clone()
        };
        let repo = or_none(scan.get("repo"));
        let unidentified = truthy(scan.get("unidentified"));
        let tol_source: WireText = if unidentified {
            wire_text("n/a(대조 대상 미정 — 판독하지 않았다)")
        } else if remote {
            if declared {
                cat!("declared(", (cross_node_tolerance_source).display(), ")")
            } else {
                wire_text(
                    "undeclared(노드 간 시계 허용오차 미선언 — 창을 넓히지 않고 미스를 결론내지 않는다)",
                )
            }
        } else {
            wire_text("same-node-clock(--tolerance-s)")
        };
        let files_value = or_none(scan.get("files"));
        let mut relative: Vec<Record> = Vec::new();
        if files_value.is_truthy() {
            for path in iterate(&files_value)? {
                relative.push(if repo.is_truthy() {
                    let path_text = fspath(&path)?;
                    let start = fspath(&repo)?;
                    Record::from_text(ospath::relpath(&path_text, &start)?)
                } else {
                    path
                });
            }
        }
        let mut entry = Record::Object(Vec::with_capacity(10));
        entry.set("node", or_none(scan.get("node")));
        entry.set("remote", Record::Bool(remote));
        entry.set("files", Record::Array(relative));
        entry.set("tolerance_s", tol.clone());
        entry.set("tolerance_source", text_value(tol_source));
        if truthy(scan.get("fallback")) {
            entry.set("fallback", Record::Bool(true));
        }
        if unidentified {
            entry.set("status", Record::string(NODE_SCAN_NOT_SCANNED));
            entry.set(
                "detail",
                Record::string(
                    "노드 계획 불성립 — 이 노드 밖 대조 대상을 정하지 못했다(보지 못했음)",
                ),
            );
        } else if !files_value.is_truthy() {
            entry.set("status", Record::string(NODE_SCAN_NOT_SCANNED));
            entry.set(
                "detail",
                Record::string(if remote {
                    "회수본 없음 — fetch_sub_docs.sh 로 회수한 뒤 판정 기록을 다시 쓴다"
                } else {
                    "블랙박스 events 파일 0"
                }),
            );
        } else {
            let lines = {
                let given = or_none(scan.get("lines"));
                if given.is_truthy() {
                    given
                } else {
                    Record::Array(Vec::new())
                }
            };
            let mut node_hits = events_in_window(&lines, lo, hi, &tol)?;
            let any_executed = node_hits.iter().any(|event| event.kind.executed());
            let node = or_none(scan.get("node"));
            for event in &mut node_hits {
                event.node = Some(CampaignField::Open(&node).to_record());
            }
            hits.extend(node_hits);
            if any_executed {
                entry.set("status", Record::string(NODE_SCAN_MATCHED));
                if remote {
                    entry.set(
                        "detail",
                        text_value(if declared {
                            cat!("허용오차 ", (&tol).display(), "s declared")
                        } else {
                            wire_text("허용오차 미선언 — 0s · 창 안 매치만 인정")
                        }),
                    );
                }
            } else if remote {
                let newest = newest_event_ts(&lines)?;
                let edge = hi.shifted(timedelta_seconds_micros(&tol)?, "+")?;
                entry.set("newest_event_utc", iso(newest));
                if newest.is_none_or(|known| known < edge) {
                    entry.set("status", Record::string(NODE_SCAN_NOT_COVERED));
                    entry.set(
                        "detail",
                        text_value(cat!(
                            "회수본의 최신 이벤트 ",
                            (&iso(newest)).display(),
                            " < 창 끝+허용오차 ",
                            (&iso(Some(edge))).display(),
                            " — 이 창을 덮는 기록이 아니다(회수가 이르다)",
                        )),
                    );
                } else if !declared {
                    entry.set("status", Record::string(NODE_SCAN_SKEW_UNDECLARED));
                    entry.set(
                        "detail",
                        Record::string(
                            "회수본은 창을 덮지만 노드 간 시계 허용오차가 선언되지 않았다",
                        ),
                    );
                } else {
                    entry.set("status", Record::string(NODE_SCAN_MISS));
                }
            } else {
                entry.set("status", Record::string(NODE_SCAN_MISS));
            }
        }
        per_node.push(entry);
    }
    order_events(&mut hits);
    let statuses: Vec<&Record> = per_node
        .iter()
        .filter_map(|entry| dict_of(entry).and_then(|map| map.get("status")))
        .collect();
    let has = |name: &str| statuses.iter().any(|status| is_text(status, name));
    let correlation = if has(NODE_SCAN_MATCHED) {
        CORRELATION_MATCHED
    } else if per_node.is_empty() || has(NODE_SCAN_NOT_SCANNED) || has(NODE_SCAN_NOT_COVERED) {
        CORRELATION_NOT_SCANNED
    } else if has(NODE_SCAN_SKEW_UNDECLARED) {
        CORRELATION_UNAVAILABLE
    } else {
        CORRELATION_MISS
    };
    Ok((hits, correlation, per_node))
}

/// `events_scan_summary(scan_doc)`: one line describing a record's `events_scan` (`None` when there is nothing to say).
pub fn events_scan_summary(scan_doc: &Record) -> Result<Record, Failure> {
    summarize_events_scan(CampaignField::Open(scan_doc))
        .map(|summary| summary.map_or(Record::Null, Record::from_text))
}

pub(crate) fn summarize_events_scan(scan: CampaignField<'_>) -> Result<Option<WireText>, Failure> {
    let plan = scan.get("plan").unwrap_or(CampaignField::NULL);
    let head = plan
        .get("undeterminable")
        .filter(|reason| reason.truthy())
        .map(|reason| cat!("대조 노드 미정(", &reason.display_text(), ")"));
    let nodes = scan.get("nodes").unwrap_or(CampaignField::NULL);
    if !nodes.is_array() {
        if head.is_some() {
            return Ok(head);
        }
        return match plan.get("nodes").filter(|nodes| nodes.truthy()) {
            Some(nodes) => Ok(Some(cat!(
                "대조 노드 계획[",
                &nodes.join_text(",")?,
                "] · 대조할 창 없음"
            ))),
            None => Ok(None),
        };
    }

    let mut entries = nodes.items().filter(|entry| entry.is_object()).peekable();
    let body = if entries.peek().is_none() {
        wire_text("대조 노드 0")
    } else {
        let mut body = wire_text("대조 노드[");
        for (index, entry) in entries.enumerate() {
            let field = |key| entry.get(key).unwrap_or(CampaignField::NULL);
            let status = field("status");
            if index > 0 {
                body.push_str(" · ");
            }
            body.push_text(&crate::wire_text::wire_text(&field("node").display_text()));
            if field("remote").truthy() {
                body.push_str("(원격)");
            }
            body.push_str("=");
            body.push_text(&crate::wire_text::wire_text(&status.display_text()));
            let detail = field("detail");
            if !status.text_is(NODE_SCAN_MISS) && detail.truthy() {
                body.push_str("(");
                body.push_text(&crate::wire_text::wire_text(&detail.display_text()));
                body.push_str(")");
            }
        }
        body.push_str("]");
        body
    };
    Ok(Some(match head {
        Some(head) => cat!(&head, " · ", &body),
        None => body,
    }))
}

// ── bench_mode records ──────────────────────────────────────────────────────────

/// `bench_mode_record_path(sweep_index_path)`: the sidecar next to the sweep index.
pub fn bench_mode_record_path(sweep_index_path: &Record) -> Result<WireText, Failure> {
    bench_mode_path_for(CampaignField::Open(sweep_index_path))
}

fn bench_mode_path_for(sweep_index_path: CampaignField<'_>) -> Result<WireText, Failure> {
    let absolute = ospath::abspath(&ospath::fspath_field(sweep_index_path)?)?;
    Ok(ospath::join_all(
        &ospath::dirname(&absolute),
        &[BENCH_MODE_RECORD_NAME],
    ))
}

/// Why a stored record could not be read or is not for this sweep (`status` of [`read_bench_mode_record`]).
fn unreadable(name: &WireText, why: WireText) -> WireText {
    cat!("unreadable(", name, " 판독 실패: ", &why, ")")
}

/// `read_bench_mode_record(sweep_index_path, index_doc, record_path)` -> `(record | None, status)` with status `ok`,
/// `absent(...)`, `unreadable(...)` or `stale(...)`. Absence, damage and staleness are never folded into full or lite.
pub fn read_bench_mode_record(
    sweep_index_path: &Record,
    index_doc: &Record,
    record_path: &Record,
) -> Result<Record, Failure> {
    let found = read_bench_mode_record_for(
        CampaignField::Open(sweep_index_path),
        CampaignField::Open(record_path),
        CampaignField::Open(index_doc),
    )?;
    Ok(Record::Array(vec![
        found.record.map_or(Record::Null, CampaignRecord::into_open),
        text_value(found.status),
    ]))
}

pub(crate) struct BenchModeRead {
    pub(crate) record: Option<CampaignRecord>,
    pub(crate) status: WireText,
}

pub(crate) fn read_bench_mode_record_for(
    sweep_index_path: CampaignField<'_>,
    record_path: CampaignField<'_>,
    index: CampaignField<'_>,
) -> Result<BenchModeRead, Failure> {
    let path = if record_path.truthy() {
        ospath::fspath_field(record_path)?
    } else {
        bench_mode_path_for(sweep_index_path)?
    };
    let name = ospath::basename(&path);
    let pair = |record, status| BenchModeRead { record, status };
    if !ospath::isfile(&path) {
        return Ok(pair(
            None,
            cat!("absent(", &name, " 부재 — 이 스윕을 분류한 기록이 없다)"),
        ));
    }
    let os = match os_string(&path) {
        Ok(os) => os,
        Err(error) => return Err(error.into_failure()),
    };
    let bytes = match std::fs::read(std::path::Path::new(&os)) {
        Ok(bytes) => bytes,
        Err(error) => {
            return Ok(pair(
                None,
                unreadable(&name, wire_text(&crate::cli::os_error_text(&error, &path))),
            ))
        }
    };
    let record = match CampaignRecord::parse_file(&bytes) {
        Ok(record) => record,
        Err(error @ wire::Error::TooDeep { .. }) => return Err(wire_load_failure(&error)),
        Err(error) => return Ok(pair(None, unreadable(&name, wire_text(&error.to_string())))),
    };
    if !record.value().is_object() {
        return Ok(pair(None, cat!("unreadable(", &name, " 가 객체가 아니다)")));
    };
    let index_utc = index.get("generated_utc").unwrap_or(CampaignField::NULL);
    let recorded = record
        .value()
        .get("sweep_index_generated_utc")
        .unwrap_or(CampaignField::NULL);
    if !recorded.same_value(index_utc) {
        return Ok(pair(
            None,
            cat!(
                "stale(",
                &name,
                " 는 다른 측정(generated_utc=",
                &recorded.display_text(),
                ")의 분류다 · 이 스윕 ",
                &index_utc.display_text(),
                ")",
            ),
        ));
    }
    Ok(pair(Some(record), wire_text("ok")))
}

/// The pieces `json.dump(value, handle, ensure_ascii=False, indent=2)` hands the file, one by one (`_make_iterencode`):
/// a dict's string values and every key are chunks of their own, a list item is joined with the separator before it.
/// `emit` returns an error to stop, as the file object's `write` does.
fn dump_chunks(
    value: &Record,
    depth: usize,
    emit: &mut dyn FnMut(WireText) -> Result<(), Failure>,
) -> Result<(), Failure> {
    const MAX_DEPTH: usize = 995;
    let scalar = |value: &Record| crate::json_stream::render_indented(value, 2);
    let indent_of = |level: usize| wire_text(&format!("\n{}", "  ".repeat(level)));
    let too_deep = || crate::json_stream::recursion_error();
    match value {
        Record::Array(items) => {
            if items.is_empty() {
                return emit(wire_text("[]"));
            }
            if depth + 1 > MAX_DEPTH {
                return Err(too_deep());
            }
            let level = depth + 1;
            let mut buffer = cat!("[", indent_of(level));
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    buffer = cat!(",", indent_of(level));
                }
                match item {
                    Record::Array(_) | Record::Object(_) => {
                        emit(buffer.clone())?;
                        dump_chunks(item, level, emit)?;
                    }
                    scalar_item => emit(cat!(buffer, scalar(scalar_item)?))?,
                }
            }
            emit(indent_of(depth))?;
            emit(wire_text("]"))
        }
        Record::Object(fields) => {
            if fields.is_empty() {
                return emit(wire_text("{}"));
            }
            if depth + 1 > MAX_DEPTH {
                return Err(too_deep());
            }
            let level = depth + 1;
            emit(wire_text("{"))?;
            emit(indent_of(level))?;
            for (index, (key, item)) in fields.iter().enumerate() {
                if index > 0 {
                    emit(cat!(",", indent_of(level)))?;
                }
                emit(scalar(&Record::String(key.clone()))?)?;
                emit(wire_text(": "))?;
                dump_chunks(item, level, emit)?;
            }
            emit(indent_of(depth))?;
            emit(wire_text("}"))
        }
        other => emit(scalar(other)?),
    }
}

/// The text `write_bench_mode_record` puts in the file: `json.dump(record, ensure_ascii=False, indent=2)` and a
/// newline, encoded as the file's strict UTF-8 stream encodes each chunk as it arrives. The first chunk that cannot be
/// encoded (a lone surrogate) or cannot be produced ends the write; its error is the result.
pub fn encode_record_file(record: &Record) -> Result<Vec<u8>, Failure> {
    let mut bytes: Vec<u8> = Vec::new();
    let mut emit = |chunk: WireText| -> Result<(), Failure> {
        let encoded = crate::pyfs::strict_utf8(&chunk)
            .map_err(|error| Failure::builtin(ErrorKind::UnicodeEncodeError, &error.to_string()))?;
        bytes.extend_from_slice(&encoded);
        Ok(())
    };
    dump_chunks(record, 0, &mut emit)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// `write_bench_mode_record(sweep_index_path, record)`: write the record **atomically** (a temporary file in the same
/// directory, then `os.replace`) so a reader never sees half a record. The temporary file is removed on any failure.
pub fn write_bench_mode_record(
    sweep_index_path: &Record,
    record: &Record,
) -> Result<WireText, Failure> {
    let out = bench_mode_record_path(sweep_index_path)?;
    let directory = ospath::dirname(&out);
    let prefix = format!(".{BENCH_MODE_RECORD_NAME}.");
    let (mut file, temporary) = create_temporary(&directory, &prefix)?;
    let outcome = (|| -> Result<(), Failure> {
        use std::io::Write;
        let bytes = encode_record_file(record);
        // The chunks before a failing one were written, then the file is closed; the file is removed below either way.
        let written = match &bytes {
            Ok(bytes) => file.write_all(bytes),
            Err(_) => Ok(()),
        };
        drop(file);
        bytes?;
        written.map_err(|error| {
            Failure::builtin(
                os_error_kind(&error),
                &crate::cli::os_error_text(&error, &temporary),
            )
        })?;
        replace(&temporary, &out)
    })();
    if let Err(error) = outcome {
        if ospath::lexists(&temporary) {
            if let Ok(os) = os_string(&temporary) {
                let _ = std::fs::remove_file(std::path::Path::new(&os));
            }
        }
        return Err(error);
    }
    Ok(out)
}

/// `os.replace(source, destination)`.
fn replace(source: &WireText, destination: &WireText) -> Result<(), Failure> {
    let source_os = os_string(source).map_err(|error| error.into_failure())?;
    let destination_os = os_string(destination).map_err(|error| error.into_failure())?;
    std::fs::rename(
        std::path::Path::new(&source_os),
        std::path::Path::new(&destination_os),
    )
    .map_err(|error| {
        let mut message = wire_text(&crate::cli::os_error_text(&error, source));
        message.push_str(" -> ");
        message.push_str(&destination.repr());
        Failure::Builtin(os_error_kind(&error), message.to_string())
    })
}

/// `tempfile.mkstemp(prefix=prefix, dir=directory)`: an exclusively created, owner-only file with a random name.
fn create_temporary(
    directory: &WireText,
    prefix: &str,
) -> Result<(std::fs::File, WireText), Failure> {
    use std::os::unix::fs::OpenOptionsExt;
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
    for _ in 0..10_000 {
        let mut random = [0_u8; 8];
        random_bytes(&mut random);
        let suffix: String = random
            .iter()
            .map(|byte| char::from(ALPHABET[usize::from(*byte) % ALPHABET.len()]))
            .collect();
        let name = ospath::join_all(directory, &[&format!("{prefix}{suffix}")]);
        let os = os_string(&name).map_err(|error| error.into_failure())?;
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(std::path::Path::new(&os))
        {
            Ok(file) => return Ok((file, name)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(Failure::builtin(
                    os_error_kind(&error),
                    &crate::cli::os_error_text(&error, &name),
                ))
            }
        }
    }
    Err(Failure::builtin(
        ErrorKind::FileExistsError,
        "No usable temporary file name found",
    ))
}

fn random_bytes(buffer: &mut [u8]) {
    use std::io::Read;
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(buffer))
        .is_err()
    {
        // Only the uniqueness of a temporary name depends on this; fall back to the clock and the address of a local.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        for (index, byte) in buffer.iter_mut().enumerate() {
            *byte = (now >> (index * 8 % 64)) as u8 ^ (index as u8).wrapping_mul(31);
        }
    }
}

/// `bench_mode_kind(record)` -> `full` | `declared-lite` | `downgraded-lite` | `undetermined`.
pub fn bench_mode_kind(record: &Record) -> &'static str {
    bench_mode_kind_field(CampaignField::Open(record))
}

pub(crate) fn bench_mode_kind_value(
    record: &agent_runtime_support::serde_json::Value,
) -> &'static str {
    bench_mode_kind_field(CampaignField::Native(record))
}

pub(crate) fn bench_mode_kind_field(record: CampaignField<'_>) -> &'static str {
    let reason = record.get("downgrade_reason");
    let mode = record.get("bench_mode").and_then(CampaignField::text);
    let reason_text = reason.and_then(CampaignField::text);
    bench_mode_kind_of(
        mode.as_deref(),
        reason_text.as_deref(),
        reason.is_none_or(CampaignField::is_null),
        || {
            let prefix: Vec<_> = BENCH_MODE_SOURCE_DECLARED_PREFIX
                .chars()
                .map(u32::from)
                .collect();
            record
                .get("bench_mode_source")
                .and_then(CampaignField::text_points)
                .is_some_and(|source| {
                    source
                        .code_points()
                        .collect::<Vec<_>>()
                        .starts_with(&prefix)
                })
        },
    )
}

fn bench_mode_kind_of(
    mode: Option<&str>,
    reason: Option<&str>,
    reason_is_null: bool,
    declared: impl FnOnce() -> bool,
) -> &'static str {
    match mode {
        Some(BENCH_MODE_FULL) if reason_is_null => "full",
        Some(BENCH_MODE_LITE)
            if reason.is_some_and(|reason| DOWNGRADE_REASONS.contains(&reason)) =>
        {
            "downgraded-lite"
        }
        Some(BENCH_MODE_LITE) if reason_is_null && declared() => "declared-lite",
        _ => "undetermined",
    }
}

/// The fields of one `bench_mode` record (`_bench_mode_record`'s arguments); [`BenchModeFields::new`] gives the original's
/// defaults.
#[derive(Clone, Debug)]
pub struct BenchModeFields {
    pub mode: Record,
    pub source: Record,
    pub reason: Record,
    pub reason_source: Record,
    pub repetition: Record,
    /// `kill_hits`: a falsy value is recorded as `[]`.
    pub kill_hits: Record,
    pub correlation: Record,
    pub events_scan: Record,
}

impl BenchModeFields {
    pub fn new(mode: Record, source: Record) -> Self {
        BenchModeFields {
            mode,
            source,
            reason: Record::Null,
            reason_source: Record::Null,
            repetition: Record::Null,
            kill_hits: Record::Null,
            correlation: Record::string(CORRELATION_NOT_APPLICABLE),
            events_scan: Record::Null,
        }
    }

    /// `_bench_mode_record(...)`: one record's shape (key order is part of the wire).
    pub fn into_record(self) -> Record {
        let kill_events = if self.kill_hits.is_truthy() {
            self.kill_hits
        } else {
            Record::Array(Vec::new())
        };
        Record::object([
            ("bench_mode", self.mode),
            ("bench_mode_source", self.source),
            ("downgrade_reason", self.reason),
            ("downgrade_reason_source", self.reason_source),
            ("downgrade_correlation", self.correlation),
            ("events_scan", self.events_scan),
            ("repetition", self.repetition),
            ("repetition_kill_events", kill_events),
        ])
    }
}

/// A record with only a mode and its source (the shape of an undetermined or declared decision).
fn plain_record(mode: Record, source: Record) -> Record {
    BenchModeFields::new(mode, source).into_record()
}

/// `declared_lite_record(detail)`: the record of a cell that was **declared** lite-only (no full was attempted).
pub fn declared_lite_record(detail: &Record) -> Result<Record, Failure> {
    let text = if detail.is_truthy() {
        detail.display().trim().to_owned()
    } else {
        String::new()
    };
    if text.is_empty() {
        return Err(Failure::builtin(
            ErrorKind::ValueError,
            "declared_lite_record: 선언 출처 설명이 비었다 — 누가 lite 만 재기로 했는지 적는다",
        ));
    }
    Ok(plain_record(
        Record::string(BENCH_MODE_LITE),
        text_value(cat!(BENCH_MODE_SOURCE_DECLARED_PREFIX, &text, ")")),
    ))
}

// ── cell outcome ────────────────────────────────────────────────────────────────

/// `_miss_source(correlation, events_scanned)`: how a missing cause is described; looked up by hash, so an unhashable
/// `correlation` is a `TypeError`.
pub fn miss_source(correlation: &Record, events_scanned: &Record) -> Result<WireText, Failure> {
    ensure_hashable(correlation)?;
    let prefix = if is_text(correlation, CORRELATION_NOT_SCANNED) {
        WireText::from("not-scanned(")
    } else if is_text(correlation, CORRELATION_UNAVAILABLE) {
        WireText::from("correlation-unavailable(")
    } else {
        WireText::from("correlation-miss(")
    };
    Ok(cat!(
        &prefix,
        (events_scanned).display(),
        &WireText::from(")")
    ))
}

/// `read_cell_lite(raw_path, started)`: the lite raw of this cell as `{lite_verdict, lite_verdict_source,
/// lite_raw_status}`. It reads, it does not judge; a raw measured before the cell began is a leftover and is not read.
pub fn read_cell_lite(raw_path: &Record, started: Option<Moment>) -> Result<Record, Failure> {
    let absent = || {
        dict_from(vec![
            ("lite_verdict", Record::Null),
            ("lite_verdict_source", Record::Null),
            ("lite_raw_status", Record::string("absent")),
        ])
    };
    if !raw_path.is_truthy() {
        return Ok(absent());
    }
    // `open(raw_path, encoding="utf-8")` then `json.load`: a missing file is absence; any other `OSError` or a
    // `ValueError` (not UTF-8, not JSON, an embedded NUL) is unreadable.
    let unreadable = || {
        dict_from(vec![
            ("lite_verdict", Record::Null),
            (
                "lite_verdict_source",
                text_value(cat!("lite_raw(", (raw_path).display(), ") 판독 실패")),
            ),
            ("lite_raw_status", Record::string("unreadable")),
        ])
    };
    let bytes = match open_target(CampaignField::Open(raw_path)) {
        Ok(OpenTarget::Path(path)) => {
            let os = match os_string(&path) {
                Ok(os) => os,
                Err(error) => {
                    let raised = error.into_failure();
                    return if matches!(raised, Failure::Builtin(ErrorKind::ValueError, _))
                        || matches!(raised, Failure::Builtin(ErrorKind::UnicodeEncodeError, _))
                    {
                        Ok(unreadable())
                    } else {
                        Err(raised)
                    };
                }
            };
            match std::fs::read(std::path::Path::new(&os)) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(absent()),
                Err(_) => return Ok(unreadable()),
            }
        }
        Ok(OpenTarget::Descriptor(descriptor)) => match read_descriptor(descriptor) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(absent()),
            Err(_) => return Ok(unreadable()),
        },
        Err(Failure::Builtin(ErrorKind::ValueError, _)) => return Ok(unreadable()),
        Err(error) => return Err(error),
    };
    let raw = match CampaignRecord::parse_file(&bytes) {
        Ok(raw) => raw,
        Err(error @ wire::Error::TooDeep { .. }) => return Err(wire_load_failure(&error)),
        Err(_) => return Ok(unreadable()),
    };
    let reading = raw.value();
    let measured_value = reading
        .is_object()
        .then(|| reading.get("measured_utc").unwrap_or(CampaignField::NULL));
    let measured = match measured_value {
        Some(value) => match parse_event_utc(value, "lite raw measured_utc") {
            Ok(instant) => Some(instant),
            Err(error) if is_classify_error(&error) => None,
            Err(error) => return Err(error),
        },
        None => None,
    };
    let before_start = match (measured, started) {
        (Some(measured), Some(Moment::At(start))) => measured < start,
        (Some(_), Some(Moment::Other(type_name))) => {
            return Err(type_error(&format!(
                "'<' not supported between instances of 'datetime.datetime' and '{type_name}'"
            )))
        }
        _ => false,
    };
    if measured.is_none() || before_start {
        return Ok(dict_from(vec![
            ("lite_verdict", Record::Null),
            ("lite_raw_status", Record::string("stale")),
            (
                "lite_verdict_source",
                text_value(cat!(
                    "lite_raw(",
                    (raw_path).display(),
                    ") measured_utc=",
                    &measured_value.map_or_else(|| "None".to_string(), CampaignField::repr),
                    " 가 셀 시작 전이거나 없다 — 이번 셀의 판정이 아니다",
                )),
            ),
        ]));
    }
    Ok(dict_from(vec![
        (
            "lite_verdict",
            read_lite_verdict_record(reading)
                .map_or(Record::Null, |verdict| Record::string(verdict.label())),
        ),
        ("lite_raw_status", Record::string("fresh")),
        (
            "lite_verdict_source",
            text_value(cat!(
                "lite_raw(",
                (raw_path).display(),
                ") · lite_metrics.read_lite_verdict"
            )),
        ),
    ]))
}

/// `classify(serve_rc, measure_rc, kill_hits, events_scanned, correlation, lite)`: two return codes and the event
/// correlation -> the cell's close. `measure_rc` `None` means the measurement step was **not entered** (absence), which
/// is not success. `correlation` (optional) says why a missing cause is missing; `lite` (optional) carries the lite
/// verdict of this cell's raw and explains a failed measurement after a carried-out kill.
pub fn classify(
    serve_rc: &Record,
    measure_rc: &Record,
    kill_hits: &Record,
    events_scanned: &Record,
    correlation: &Record,
    lite: &Record,
) -> Result<Record, Failure> {
    let hits = ReportValue::items(kill_hits)?;
    let mut executed: Vec<&Record> = Vec::new();
    for hit in hits.iter() {
        let kind = hit.required("kind")?;
        if KILL_EVENT_KINDS.iter().any(|name| is_text(kind, name)) {
            executed.push(hit);
        }
    }
    let unseen = is_text(correlation, CORRELATION_NOT_SCANNED)
        || is_text(correlation, CORRELATION_UNAVAILABLE);
    let events_source = || {
        text_value(cat!(
            &WireText::from("events("),
            (events_scanned).display(),
            &WireText::from(")")
        ))
    };
    if !equals_zero(serve_rc) {
        if !executed.is_empty() {
            let (kind, ts) = first_kill(&executed)?;
            return Ok(cell_result(
                Record::from_text(WireText::from(OUTCOME_SERVE_FAILED)),
                kind.clone(),
                events_source(),
                kill_hits.clone(),
                cat!(
                    &WireText::from("서빙이 성립하지 않았다(rc="),
                    (serve_rc).display(),
                    &WireText::from("). 구간 안에서 "),
                    (kind).display(),
                    &WireText::from(" 가 "),
                    (ts).display(),
                    &WireText::from(" 에 **집행**됐다 — 이 죽음은 모델·빌드 평면의 구동불가가 아니라 호스트 평면의 사살이다."),
                ),
            ));
        }
        let source = miss_source(correlation, events_scanned)?;
        return Ok(cell_result(
            Record::from_text(WireText::from(OUTCOME_SERVE_FAILED)),
            Record::Null,
            text_value(source),
            kill_hits.clone(),
            cat!(
                &WireText::from("서빙이 성립하지 않아 측정 단계에 도달하지 않았다(rc="),
                (serve_rc).display(),
                &WireText::from("). "),
                &if unseen {
                    WireText::from("대조 대상 노드 중 구간을 보지 못한 노드가 있다")
                } else {
                    WireText::from("구간 안에 집행된 사살 이벤트는 없다")
                },
                &WireText::from(" — 사인을 추측하지 않는다."),
            ),
        ));
    }
    if matches!(measure_rc, Record::Null) {
        return Ok(cell_result(
            Record::from_text(WireText::from(OUTCOME_NOT_MEASURED)),
            Record::Null,
            Record::Null,
            kill_hits.clone(),
            WireText::from("서빙은 성립했으나 측정 단계에 들어가지 않았다(rc 부재) — 성공으로 집계하지 않는다."),
        ));
    }
    if !equals_zero(measure_rc) {
        if !executed.is_empty() {
            let (kind, ts) = first_kill(&executed)?;
            return Ok(cell_result(
                Record::from_text(WireText::from(OUTCOME_MEASUREMENT_VOID)),
                kind.clone(),
                events_source(),
                kill_hits.clone(),
                cat!(
                    &WireText::from("서빙은 성립했으나 "),
                    (kind).display(),
                    &WireText::from(" 가 "),
                    (ts).display(),
                    &WireText::from(" 에 집행되어 측정이 파괴됐다."),
                ),
            ));
        }
        let lite_value = if lite.is_truthy() { lite } else { &*EMPTY_DICT };
        let lite_verdict = lite_value.get_or_null("lite_verdict")?;
        ensure_hashable(lite_verdict)?;
        if let Some((_, void_reason)) = LITE_VOID_REASONS
            .iter()
            .find(|(name, _)| is_text(lite_verdict, name))
        {
            let source = lite_value.required("lite_verdict_source")?.clone();
            let explanation = if is_text(lite_verdict, "server_failed") {
                WireText::from("서버가 응답했지만 실패했다(실사용 불가 · 재발동 제안 대상)")
            } else {
                WireText::from("요청이 서버에 닿지 못했다(하네스 결함 · cap 차감 ✗)")
            };
            return Ok(cell_result(
                Record::from_text(WireText::from(OUTCOME_MEASUREMENT_VOID)),
                Record::string(void_reason),
                source,
                kill_hits.clone(),
                cat!(
                    &WireText::from("서빙은 성립했으나 lite 게이트가 불통과였다(rc="),
                    (measure_rc).display(),
                    &WireText::from(" · lite_verdict="),
                    (lite_verdict).display(),
                    &WireText::from(") — "),
                    &explanation,
                    &WireText::from(". 구간 안에 집행된 사살은 없다."),
                ),
            ));
        }
        let source = miss_source(correlation, events_scanned)?;
        return Ok(cell_result(
            Record::from_text(WireText::from(OUTCOME_MEASUREMENT_VOID)),
            Record::from_text(WireText::from("unknown")),
            text_value(source),
            kill_hits.clone(),
            cat!(
                &WireText::from("서빙은 성립했으나 측정이 실패했고(rc="),
                (measure_rc).display(),
                &WireText::from(") "),
                &if unseen {
                    WireText::from("대조 대상 노드 중 구간을 보지 못한 노드가 있다")
                } else {
                    WireText::from("구간 안에 집행된 사살 이벤트가 없다")
                },
                &WireText::from(" — 사인을 추측하지 않는다."),
            ),
        ));
    }
    let note = if executed.is_empty() {
        WireText::from("측정 성립.")
    } else {
        wire_text(&format!(
            "측정 성립. 다만 같은 구간에 집행된 사살 이벤트가 {}건 있다 — 대상이 이 셀이 아니었을 수 있으나 기록으로 남긴다.",
            executed.len()
        ))
    };
    Ok(cell_result(
        Record::from_text(WireText::from(OUTCOME_MEASURED)),
        Record::Null,
        Record::Null,
        kill_hits.clone(),
        note,
    ))
}

/// `first["kind"]`, `first["ts"]` of the first carried-out kill (the `KeyError` of a hit without a time).
fn first_kill<'a>(executed: &[&'a Record]) -> Result<(&'a Record, &'a Record), Failure> {
    let first = executed[0];
    Ok((first.required("kind")?, first.required("ts")?))
}

/// The five-key cell close in the original's key order.
fn cell_result(
    outcome: Record,
    void_reason: Record,
    void_reason_source: Record,
    kill_events: Record,
    note: WireText,
) -> Record {
    Record::object([
        ("cell_outcome", outcome),
        ("void_reason", void_reason),
        ("void_reason_source", void_reason_source),
        ("kill_events", kill_events),
        ("note", text_value(note)),
    ])
}

/// `{}` for `(lite or {})`.
static EMPTY_DICT: std::sync::LazyLock<Record> =
    std::sync::LazyLock::new(|| Record::Object(Vec::new()));

fn or_none_ref(value: Option<&Record>) -> &Record {
    static NONE: Record = Record::Null;
    value.unwrap_or(&NONE)
}

// ── node plan and scan ──────────────────────────────────────────────────────────

/// `_read_events(paths)`: every readable events file's lines (universal newlines, undecodable bytes replaced) and the
/// files that were read. An `OSError` is warned about on stderr and the file is left out; it is never read as "no
/// events".
pub fn read_events(
    paths: &[Record],
    diagnostics: &mut Diagnostics,
) -> Result<(Vec<Record>, Vec<Record>), Failure> {
    let mut lines: Vec<Record> = Vec::new();
    let mut scanned: Vec<Record> = Vec::new();
    for path in paths {
        // `open(path, encoding="utf-8", errors="replace")`: a string is a path, an integer a descriptor. A failure is
        // kept as the `str(OSError)` the warning prints.
        let read: Result<Vec<u8>, String> = match open_target(CampaignField::Open(path))? {
            OpenTarget::Path(text) => {
                let os = os_string(&text).map_err(|error| error.into_failure())?;
                std::fs::read(std::path::Path::new(&os))
                    .map_err(|error| crate::cli::os_error_text(&error, &text))
            }
            OpenTarget::Descriptor(descriptor) => {
                read_descriptor(descriptor).map_err(|error| descriptor_error_text(&error))
            }
        };
        match read {
            Ok(bytes) => {
                let text = decode_replacing_with_newlines(&bytes);
                lines.extend(split_lines_keeping_newlines(&text));
                scanned.push(path.clone());
            }
            Err(why) => {
                diagnostics.write(&cat!(
                    "[classify_cell] WARN events 판독 실패(",
                    (path).display(),
                    "): ",
                    &why,
                    "\n",
                ));
            }
        }
    }
    Ok((lines, scanned))
}

/// `str(OSError)` of an error that names no file (`[Errno 9] Bad file descriptor`).
fn descriptor_error_text(error: &std::io::Error) -> String {
    let detail = error.to_string();
    let message = detail.split(" (os error").next().unwrap_or(&detail);
    match error.raw_os_error() {
        Some(errno) => format!("[Errno {errno}] {message}"),
        None => message.to_string(),
    }
}

/// `bytes.decode("utf-8", errors="replace")` with universal newlines (`\r\n` and `\r` become `\n`).
fn decode_replacing_with_newlines(bytes: &[u8]) -> WireText {
    let decoded = String::from_utf8_lossy(bytes);
    let mut points: Vec<u32> = Vec::with_capacity(decoded.len());
    let mut chars = decoded.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            points.push(u32::from('\n'));
        } else {
            points.push(u32::from(c));
        }
    }
    WireText::from_code_points(points)
}

/// `file.readlines()`: lines end at `\n` and keep it.
fn split_lines_keeping_newlines(text: &WireText) -> Vec<Record> {
    let points = text.code_points().collect::<Vec<_>>();
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, &point) in points.iter().enumerate() {
        if point == '\n' as u32 {
            lines.push(Record::from_text(WireText::from_code_points(
                points[start..=index].to_vec(),
            )));
            start = index + 1;
        }
    }
    if start < points.len() {
        lines.push(Record::from_text(WireText::from_code_points(
            points[start..].to_vec(),
        )));
    }
    lines
}

/// The `TypeError` of `os.path.join(repo, *parts, node, ...)` for a non-string argument: the first argument is checked by
/// `os.fspath` itself, a later one by `genericpath._check_arg_types` (which names its class with `repr`).
fn join_parts_error(first: &Record, node: &Record) -> Failure {
    match (first, node) {
        (Record::String(_), _) => type_error(&format!(
            "join() argument must be str, bytes, or os.PathLike object, not '{}'",
            node.type_name()
        )),
        _ => type_error(&format!(
            "expected str, bytes or os.PathLike object, not {}",
            first.type_name()
        )),
    }
}

/// `read(node, remote)` of `scan_node_events`: the node's events files and their lines.
fn read_node(
    repo: &Record,
    node: &Record,
    remote: bool,
    diagnostics: &mut Diagnostics,
) -> Result<Record, Failure> {
    let (Some(repo_text), Some(node_text)) = (repo.as_text(), node.as_text()) else {
        return Err(join_parts_error(repo, node));
    };
    let locations: Vec<&[&str]> = if remote {
        vec![&EVENTS_RECOVERED_PARTS[..], &EVENTS_LOCAL_PARTS[..]]
    } else {
        vec![&EVENTS_LOCAL_PARTS[..]]
    };
    let mut paths: Vec<WireText> = Vec::new();
    for parts in locations {
        let mut found: Vec<WireText> = Vec::new();
        let mut tail: Vec<&WireText> = Vec::new();
        let owned: Vec<WireText> = parts.iter().map(|part| wire_text(part)).collect();
        tail.extend(owned.iter());
        let events = wire_text("events");
        let node_part = wire_text(&node_text);
        tail.push(&node_part);
        tail.push(&events);
        let directory = ospath::join(&crate::wire_text::wire_text(&repo_text), &tail);
        for candidate in ospath::entries_ending_with(&directory, ".jsonl") {
            if ospath::isfile(&candidate) {
                found.push(candidate);
            }
        }
        found.sort_by(|a, b| a.code_points().cmp(b.code_points()));
        paths.extend(found);
    }
    let path_values: Vec<Record> = paths.into_iter().map(Record::from_text).collect();
    let (lines, got) = read_events(&path_values, diagnostics)?;
    let mut scan = Record::Object(Vec::with_capacity(6));
    scan.set("node", node.clone());
    scan.set("remote", Record::Bool(remote));
    scan.set("files", Record::Array(got));
    scan.set("lines", Record::Array(lines));
    scan.set("repo", repo.clone());
    Ok(scan)
}

/// `scan_node_events(repo, plan)`: reads each planned node's events. When the plan could not be determined only this
/// node's local records are read, and the rest is one `(미정)` entry that is `not_scanned` - never `miss`.
pub fn scan_node_events(
    repo: &Record,
    plan: &Record,
    diagnostics: &mut Diagnostics,
) -> Result<Record, Failure> {
    let mut scans: Vec<Record> = Vec::new();
    let Some(plan_map) = dict_of(plan) else {
        return Ok(Record::Array(scans));
    };
    if truthy(plan_map.get("undeterminable")) {
        let self_node = or_none(plan_map.get("self_node"));
        if path_segment(&self_node) {
            let mut scan = read_node(repo, &self_node, false, diagnostics)?;
            scan.set("fallback", Record::Bool(true));
            scans.push(scan);
        }
        scans.push(dict_from(vec![
            ("node", Record::string(UNIDENTIFIED_NODE)),
            ("remote", Record::Bool(true)),
            ("unidentified", Record::Bool(true)),
            ("files", Record::Array(Vec::new())),
            ("lines", Record::Array(Vec::new())),
            ("repo", repo.clone()),
        ]));
        return Ok(Record::Array(scans));
    }
    let nodes = or_none(plan_map.get("nodes"));
    let nodes = if nodes.is_truthy() {
        nodes
    } else {
        Record::Array(Vec::new())
    };
    for node in iterate(&nodes)? {
        let self_node = or_none(plan_map.get("self_node"));
        let remote = !equals(&node, &self_node);
        scans.push(read_node(repo, &node, remote, diagnostics)?);
    }
    Ok(Record::Array(scans))
}

/// The plan under construction in `events_node_plan` (the same dict the original mutates).
struct Plan(Record);

impl Plan {
    fn new(topology: &Record, manifest_path: &Record) -> Self {
        let mut map = Record::Object(Vec::with_capacity(8));
        map.set("topology", topology.clone());
        map.set("nodes", Record::Array(Vec::new()));
        map.set("self_node", Record::Null);
        map.set("self_node_source", Record::Null);
        map.set("source", Record::Null);
        map.set("undeterminable", Record::Null);
        map.set("excluded_rule", Record::Null);
        map.set("manifest", manifest_path.clone());
        Plan(map)
    }
}

/// The answer of the node-identity resolver, asked at most once per plan.
struct SelfIdentity<'a> {
    owners: &'a Owners,
    repo: &'a Record,
    answer: Option<(Option<WireText>, WireText)>,
}

impl SelfIdentity<'_> {
    fn get(&mut self) -> Result<(Option<WireText>, WireText), Failure> {
        if self.answer.is_none() {
            self.answer = Some(self.owners.resolve_self_node(self.repo)?);
        }
        Ok(self.answer.clone().expect("just set"))
    }
}

/// `events_node_plan(topology, measured_node, measured_node_source, manifest_path, repo)`: which nodes' events a
/// correlation must read. The plan's `undeterminable` is set when none can be named; even then `self_node` (when the
/// resolver names it) is read, because this node's records share the host clock.
pub fn events_node_plan(
    topology: &Record,
    measured_node: &Record,
    measured_node_source: &Record,
    manifest_path: &Record,
    repo: &Record,
    owners: &Owners,
) -> Result<Record, Failure> {
    let mut plan = Plan::new(topology, manifest_path);
    let mut identity = SelfIdentity {
        owners,
        repo,
        answer: None,
    };
    let node_value = |node: &Option<WireText>| node.clone().map_or(Record::Null, Record::from_text);

    // `bad(reason)`
    macro_rules! bad {
        ($reason:expr) => {{
            plan.0.set("undeterminable", text_value($reason));
            let (node, source) = identity.get()?;
            let named = node_value(&node);
            plan.0.set(
                "self_node",
                if path_segment(&named) {
                    named
                } else {
                    Record::Null
                },
            );
            plan.0.set("self_node_source", text_value(source));
            return Ok(plan.0);
        }};
    }

    if is_text(topology, "single") {
        let given = !matches!(measured_node, Record::Null);
        let (node, source): (Record, WireText) = if given {
            let note = if measured_node_source.is_truthy() {
                measured_node_source.clone()
            } else {
                Record::string("출처 미기재")
            };
            (
                measured_node.clone(),
                cat!(
                    "sweep_index.meta.measured_node=",
                    (measured_node).display(),
                    "(",
                    (&note).display(),
                    ")",
                ),
            )
        } else {
            let (node, why) = identity.get()?;
            (node_value(&node), cat!("이 노드 — ", &why))
        };
        if is_text(&node, MEASURED_NODE_CLUSTER) || !path_segment(&node) {
            bad!(cat!(
                "single 인데 측정 노드를 정하지 못했다(",
                &node.repr(),
                " ← ",
                &source,
                ")"
            ));
        }
        plan.0.set("nodes", Record::Array(vec![node.clone()]));
        plan.0.set("self_node", node);
        plan.0.set("self_node_source", text_value(source.clone()));
        plan.0.set(
            "source",
            text_value(cat!("single: 측정 노드만 — ", &source)),
        );
        plan.0.set(
            "excluded_rule",
            Record::string("single 의 노드는 각자 독립 서빙이다 — 다른 노드(docs/logs/<다른 노드>)의 사살은 이 측정의 사인이 아니므로 대조하지 않는다"),
        );
        return Ok(plan.0);
    }
    if is_text(topology, "multi") {
        if !matches!(measured_node, Record::Null) && !is_text(measured_node, MEASURED_NODE_CLUSTER)
        {
            bad!(cat!(
                "multi 인데 measured_node=",
                &measured_node.repr(),
                " — 분산 서빙의 측정 정체성은 쌍(",
                MEASURED_NODE_CLUSTER,
                ")이다",
            ));
        }
        let Some(mut contract) = owners.open_role_contract()? else {
            bad!(wire_text(
                "node_role_contract 부재 — multi 참여 노드를 판정할 소유자가 없다"
            ));
        };
        let manifest_is_file = manifest_path.is_truthy() && isfile_value(manifest_path)?;
        if !manifest_is_file {
            bad!(cat!(
                "manifest 부재(",
                (manifest_path).display(),
                ") — 참여 노드를 읽을 사실이 없다"
            ));
        }
        let manifest_text = fspath(manifest_path)?;
        let doc = match contract.load_yaml(&manifest_text)? {
            Ok(doc) => doc,
            Err(raised) => bad!(cat!(
                "manifest 판독 실패(",
                (manifest_path).display(),
                "): ",
                &raised.message()
            )),
        };
        if !doc.is_dict() {
            bad!(cat!(
                "manifest 가 객체가 아니다(",
                (manifest_path).display(),
                ")"
            ));
        }
        // An exception of `evaluate_manifest` is not caught by the original: it propagates. The documents stay with the
        // owner; only what the next lines read is fetched.
        let result = contract.evaluate_manifest("multi")??;
        if !result.is_dict() {
            return Err(Failure::builtin(
                ErrorKind::AttributeError,
                &format!("'{}' object has no attribute 'get'", result.type_name()),
            ));
        }
        let violations = contract.get(&result, "violations")?;
        if violations.as_ref().is_some_and(Descriptor::is_truthy) {
            let violations = violations.expect("checked");
            let mut codes = Vec::new();
            for violation in contract.items(&violations)? {
                if !violation.is_dict() {
                    return Err(Failure::builtin(
                        ErrorKind::AttributeError,
                        &format!("'{}' object has no attribute 'get'", violation.type_name()),
                    ));
                }
                codes.push(match contract.get(&violation, "code")? {
                    Some(code) => code.type_only(),
                    None => Argument::Text(vec![u32::from('?')]),
                });
            }
            let mut joined = WireText::default();
            for (index, code) in codes.iter().enumerate() {
                let Argument::Text(points) = code.deref() else {
                    return Err(Failure::builtin(
                        ErrorKind::TypeError,
                        &format!(
                            "sequence item {index}: expected str instance, {} found",
                            code.type_name()
                        ),
                    ));
                };
                if index > 0 {
                    joined.push_str("; ");
                }
                joined.push_text(&WireText::from_code_points(points.clone()));
            }
            bad!(cat!("node_role_contract 위반: ", joined));
        }
        let nodes = contract.get(&doc, "nodes")?;
        let node_items = match nodes {
            Some(nodes) if nodes.is_truthy() => contract.items(&nodes)?,
            _ => Vec::new(),
        };
        let mut roles = Vec::new();
        for node in node_items {
            if node.is_dict() {
                roles.push(match contract.get(&node, "role")? {
                    // A tuple's content decides hashing and equality; a list or dict is unhashable whatever it holds.
                    Some(role @ Descriptor::Container { kind: "tuple", .. }) => {
                        contract.materialize_tuple(&role)?
                    }
                    Some(role) => role.type_only(),
                    None => Argument::Null,
                });
            }
        }
        for role in &roles {
            role.ensure_hashable()
                .map_err(|message| Failure::builtin(ErrorKind::TypeError, &message))?;
        }
        let mut seen = std::collections::HashSet::new();
        let slugs = roles
            .iter()
            .map(|role| {
                let Argument::Text(points) = role.deref() else {
                    return None;
                };
                let text = WireText::from_code_points(points.clone());
                (segment_text(&text) && seen.insert(points.as_slice()))
                    .then(|| Record::from_text(text))
            })
            .collect::<Option<Vec<_>>>();
        let Some(roles) = slugs.filter(|roles| !roles.is_empty()) else {
            bad!(cat!(
                "manifest nodes[].role 로 참여 노드를 정할 수 없다(",
                &Argument::List(roles).repr(),
                " — node_id = role 슬러그 · 비었거나 중복)",
            ));
        };
        let (self_node, self_source) = identity.get()?;
        let self_value = node_value(&self_node);
        let joined = join_values(",", &roles)?;
        if !roles.iter().any(|role| equals(&self_value, role)) {
            bad!(cat!(
                "이 노드(",
                &self_value.repr(),
                " ← ",
                &self_source,
                ")가 manifest nodes[].role(",
                &joined,
                ")에 없다 — 어느 노드의 events 가 이 저장소의 것인지 모른다",
            ));
        }
        plan.0.set("nodes", Record::Array(roles));
        plan.0.set("self_node", self_value);
        plan.0.set("self_node_source", text_value(self_source));
        plan.0.set(
            "source",
            text_value(cat!(
                "multi: 서빙 참여 노드 전부 — manifest nodes[].role(",
                &joined,
                ") · node_role_contract 위반 0",
            )),
        );
        return Ok(plan.0);
    }
    bad!(cat!(
        "topology=",
        &topology.repr(),
        " — 대조 대상 노드 규칙이 없다(single|multi)"
    ))
}

/// `os.path.isfile(value)` for a value of any type: a string is a path, an integer is a descriptor, others raise.
fn isfile_value(value: &Record) -> Result<bool, Failure> {
    if let Some(path) = value.as_text() {
        return Ok(ospath::isfile(&crate::wire_text::wire_text(&path)));
    }
    if let Some(crate::campaign_record::RecordNumber::Int(number)) =
        CampaignField::Open(value).number()
    {
        return Ok(number
            .to_i64()
            .and_then(|fd| std::fs::metadata(format!("/proc/self/fd/{fd}")).ok())
            .is_some_and(|data| data.is_file()));
    }
    Err(type_error(&format!(
        "stat: path should be string, bytes, os.PathLike or integer, not {}",
        value.type_name(),
    )))
}

// ── classify_bench_mode ─────────────────────────────────────────────────────────

/// What `classify_bench_mode` is given beyond the sweep index and the explicit events (each as the caller gave it).
pub struct BenchModeRequest<'a> {
    pub index: &'a Record,
    pub event_lines: &'a Record,
    pub events_scanned: &'a Record,
    pub tolerance_s: &'a Record,
    pub node_scans: &'a Record,
    pub plan: &'a Record,
    pub cross_node_tolerance_s: &'a Record,
    pub cross_node_tolerance_source: &'a Record,
}

/// `classify_bench_mode(...)`: the `bench_mode` (full or lite) of a sweep from its raw `runs[]`, the place the sweep
/// stopped, and the blackbox events of that place's time window. Post-hoc, like `void_reason`:
///
/// 1. the repeat summary is **recomputed** from the raw runs (the index's own summary is not trusted);
/// 2. a repeat condition that cannot be judged is not judged (`null`);
/// 3. a place the sweep stopped is correlated with the events: a carried-out kill means lite (`blackbox_kill`);
/// 4. otherwise the repeat condition decides: met -> full, broken -> lite (`run_failed`); and `full` also needs the
///    measurement tool to be the full-bench tool when the index names one.
pub fn classify_bench_mode(request: &BenchModeRequest<'_>) -> Result<Record, Failure> {
    let index = request.index;
    let levels = dict_of(index).and_then(|map| map.get("levels"));
    let Some(map) = dict_of(index)
        .filter(|_| matches!(levels, Some(Record::Array(items)) if !items.is_empty()))
    else {
        return Ok(plain_record(
            Record::Null,
            Record::string("not_evaluated(sweep_index levels 부재 — 측정 레벨이 없다)"),
        ));
    };
    let levels = map.get("levels").expect("checked above");
    static NO_DECLARATION: Record = Record::Object(Vec::new());
    let declared: &Record = match map.get("repetition").and_then(dict_of) {
        Some(declared) => declared,
        None => &NO_DECLARATION,
    };
    let summary = summarize_record(&SummarizeRequest {
        levels,
        requested: or_none_ref(declared.get("requested")),
        requested_source: or_none_ref(declared.get("requested_source")),
        kind: or_none_ref(declared.get("kind")),
        clamp_run: or_none_ref(declared.get("clamp_run")),
    })?;
    let verdict = repetition_field(
        CampaignField::Open(&summary),
        CampaignField::Open(or_none_ref(map.get("verdict_point_level"))),
    )?;
    let why = verdict.reason.clone();
    let Some(established) = verdict.established else {
        return Ok(BenchModeFields {
            repetition: summary,
            ..BenchModeFields::new(Record::Null, text_value(why))
        }
        .into_record());
    };

    // `scanned_txt`: the explicit files list as text ("none" when empty), or the caller's own truthy value.
    let scanned_txt: Record = match request.events_scanned {
        Record::Array(items) => {
            if items.is_empty() {
                Record::string("none")
            } else {
                text_value(join_values(",", items)?)
            }
        }
        other if other.is_truthy() => other.clone(),
        _ => Record::string("none"),
    };
    let scans_given = !matches!(request.node_scans, Record::Null);
    let node_scans: Record = if scans_given {
        request.node_scans.clone()
    } else {
        let lines = if request.event_lines.is_truthy() {
            Record::Array(iterate(request.event_lines)?)
        } else {
            Record::Array(Vec::new())
        };
        let files = if is_text(&scanned_txt, "none") {
            Record::Array(Vec::new())
        } else {
            match scanned_txt.as_text() {
                Some(text) => Record::Array(split_on_comma(&crate::wire_text::wire_text(&text))),
                None => {
                    return Err(Failure::builtin(
                        ErrorKind::AttributeError,
                        &format!(
                            "'{}' object has no attribute 'split'",
                            scanned_txt.type_name()
                        ),
                    ))
                }
            }
        };
        Record::Array(vec![Record::object([
            ("node", Record::from_text(WireText::from("explicit"))),
            ("remote", Record::Bool(false)),
            ("lines", lines),
            ("files", files),
        ])])
    };
    let plan_is_dict = dict_of(request.plan).is_some();
    let plan_value = if plan_is_dict {
        request.plan.clone()
    } else {
        Record::object([(
            "source",
            Record::from_text(WireText::from(
                "explicit(호출자가 대상 events 를 선언했다 — 노드 계획 없음)",
            )),
        )])
    };
    let mut scan_doc = Record::object([
        ("plan", plan_value),
        ("nodes", Record::Null),
        (
            "cross_node_tolerance_s",
            request.cross_node_tolerance_s.clone(),
        ),
        (
            "cross_node_tolerance_source",
            request.cross_node_tolerance_source.clone(),
        ),
    ]);

    let stop = or_none_ref(dict_of(&summary).and_then(|map| map.get("stop")));
    let mut hits = Vec::new();
    let mut correlation = CORRELATION_NOT_APPLICABLE;
    let mut window: Option<WireText> = None;
    let mut signal: Option<WireText> = None;
    if let Some(stop_map) = dict_of(stop) {
        let part = |name: &str| or_none_ref(stop_map.get(name));
        signal = Some(cat!(
            &WireText::from("stop["),
            (part("kind")).display(),
            &WireText::from(" · level="),
            (part("level")).display(),
            &WireText::from(" · run="),
            (part("run")).display(),
            &WireText::from("]("),
            (part("detail")).display(),
            &WireText::from(")"),
        ));
        window = Some(cat!(
            &WireText::from("["),
            (part("window_start_utc")).display(),
            &WireText::from(", "),
            (part("window_end_utc")).display(),
            &WireText::from("] tol="),
            (request.tolerance_s).display(),
            &WireText::from("s"),
        ));
        let bounds = parse_utc(part("window_start_utc"), "stop.window_start_utc").and_then(|lo| {
            parse_utc(part("window_end_utc"), "stop.window_end_utc").map(|hi| (lo, hi))
        });
        match bounds {
            Err(error) if is_classify_error(&error) => {
                correlation = CORRELATION_UNAVAILABLE;
                window = Some(cat!("창 시각 판독 불가: ", &error.message()));
            }
            Err(error) => return Err(error),
            Ok((lo, hi)) => {
                let (found, aggregate, per_node) = correlate_node_events(
                    &node_scans,
                    Moment::At(lo),
                    Moment::At(hi),
                    request.tolerance_s,
                    request.cross_node_tolerance_s,
                    request.cross_node_tolerance_source,
                )?;
                hits = found;
                correlation = aggregate;
                scan_doc.set("nodes", Record::Array(per_node));
            }
        }
    }
    let scope: Option<WireText> = if plan_is_dict {
        summarize_events_scan(CampaignField::Open(&scan_doc))?
    } else {
        None
    };
    let scope_tail = |scope: &Option<WireText>| -> WireText {
        match scope {
            Some(text) if !text.is_empty() => cat!(" · ", text),
            _ => WireText::default(),
        }
    };
    let window_text = window.unwrap_or_else(|| WireText::from("None"));
    let signal_text = signal.unwrap_or_else(|| WireText::from("None"));
    let first_executed = hits.iter().find(|event| event.kind.executed());
    // The text that names the first carried-out kill, built while the hit is still borrowed from `hits`.
    let kill_source: Option<WireText> = first_executed.map(|first| {
        let node_part = if plan_is_dict {
            cat!(
                &WireText::from(" · node="),
                &first
                    .node
                    .as_ref()
                    .map_or(CampaignField::NULL, CampaignRecord::value)
                    .display_text(),
            )
        } else {
            WireText::default()
        };
        cat!(
            &WireText::from("events("),
            (&scanned_txt).display(),
            &WireText::from(") · "),
            first.kind.name(),
            &WireText::from(" @ "),
            &first.timestamp,
            &node_part,
            &WireText::from(" ∈ "),
            &window_text,
            &WireText::from(" · "),
            &signal_text,
            &scope_tail(&scope),
        )
    });
    let trips = hits.len();
    let hits_value = Record::Array(hits.into_iter().map(WindowEvent::into_record).collect());
    if let Some(reason_source) = kill_source {
        return Ok(BenchModeFields {
            reason: Record::from_text(WireText::from(DOWNGRADE_BLACKBOX_KILL)),
            reason_source: text_value(reason_source),
            repetition: summary,
            kill_hits: hits_value,
            correlation: correlation_value(correlation),
            events_scan: scan_doc,
            ..BenchModeFields::new(
                Record::from_text(WireText::from(BENCH_MODE_LITE)),
                text_value(
                    cat!(&why, &WireText::from(" · 멈춘 자리 창 안에 집행된 사살 — kill 이벤트는 레벨·run 순번과 무관한 강등 트리거")),
                ),
            )
        }
        .into_record());
    }
    let tail = scope_tail(&scope);
    let note: WireText = if correlation == CORRELATION_MISS {
        let mut text = cat!(
            WireText::from("correlation-miss("),
            scanned_txt.display(),
            WireText::from(" · 창 "),
            window_text
        );
        if trips > 0 {
            text.push_str(&format!(" · 트립 {trips}건은 집행이 아니라 사인 불충분"));
        }
        cat!(text, tail, WireText::from(")"))
    } else if correlation == CORRELATION_NOT_SCANNED {
        if plan_is_dict {
            cat!(
                "not-scanned(대조 대상 노드 중 이 창을 덮는 기록을 판독하지 못한 노드가 있다 — 보지 못했음이지 사살 없음이 아니다 · 창 ",
                &window_text,
                &tail,
                ")",
            )
        } else {
            cat!(
                "not-scanned(판독한 블랙박스 events 파일 0 — 사살 여부를 보지 못했다 · 창 ",
                &window_text,
                ")"
            )
        }
    } else if correlation == CORRELATION_UNAVAILABLE {
        let nodes_known = dict_of(&scan_doc)
            .and_then(|map| map.get("nodes"))
            .is_some_and(|nodes| !matches!(nodes, Record::Null));
        if dict_of(stop).is_some() && nodes_known {
            cat!(
                "correlation-unavailable(원격 노드 시계 허용오차 미선언 — 미스를 결론내지 않는다 · 창 ",
                &window_text,
                &tail,
                ")",
            )
        } else {
            cat!("correlation-unavailable(", &window_text, ")")
        }
    } else {
        WireText::default()
    };

    // `full` is `lite ∪ GuideLLM × repeats >= 3`: an index that names a measurement tool other than the bound one is
    // not full, and is not a downgrade either, so it is not decided.
    let tool: &Record = or_none_ref(
        map.get("meta")
            .and_then(dict_of)
            .and_then(|meta| meta.get("bench_tool")),
    );
    let tool_unnamed = matches!(tool, Record::Null) || is_text(tool, "") || is_text(tool, "NA");
    if established && !tool_unnamed && !is_text(tool, BENCH_TOOL) {
        return Ok(BenchModeFields {
            repetition: summary,
            kill_hits: hits_value,
            correlation: correlation_value(correlation),
            events_scan: scan_doc,
            ..BenchModeFields::new(
                Record::Null,
                text_value(cat!(
                    "undeterminable(측정 도구 ",
                    (tool).display(),
                    " ≠ full-bench 바인딩 도구 ",
                    BENCH_TOOL,
                    " — 반복은 성립했으나 full 정의 불충족 · ",
                    &why,
                    ")",
                )),
            )
        }
        .into_record());
    }
    if established {
        let source = if note.is_empty() {
            why
        } else {
            cat!(&why, " · ", &note)
        };
        return Ok(BenchModeFields {
            repetition: summary,
            kill_hits: hits_value,
            correlation: correlation_value(correlation),
            events_scan: scan_doc,
            ..BenchModeFields::new(
                Record::from_text(WireText::from(BENCH_MODE_FULL)),
                text_value(source),
            )
        }
        .into_record());
    }
    Ok(BenchModeFields {
        reason: Record::from_text(WireText::from(DOWNGRADE_RUN_FAILED)),
        reason_source: text_value(cat!(&signal_text, &WireText::from(" · "), &note)),
        repetition: summary,
        kill_hits: hits_value,
        correlation: correlation_value(correlation),
        events_scan: scan_doc,
        ..BenchModeFields::new(
            Record::from_text(WireText::from(BENCH_MODE_LITE)),
            text_value(why),
        )
    }
    .into_record())
}

/// The value of one of the correlation vocabulary words.
fn correlation_value(word: &str) -> Record {
    Record::from_text(match word {
        CORRELATION_MATCHED => WireText::from(CORRELATION_MATCHED),
        CORRELATION_MISS => WireText::from(CORRELATION_MISS),
        CORRELATION_NOT_SCANNED => WireText::from(CORRELATION_NOT_SCANNED),
        CORRELATION_UNAVAILABLE => WireText::from(CORRELATION_UNAVAILABLE),
        _ => WireText::from(CORRELATION_NOT_APPLICABLE),
    })
}

/// `text.split(",")`.
fn split_on_comma(text: &WireText) -> Vec<Record> {
    text.code_points()
        .collect::<Vec<_>>()
        .split(|&point| point == ',' as u32)
        .map(|piece| Record::from_text(WireText::from_code_points(piece.to_vec())))
        .collect()
}

/// `generated_by` of every record this program writes.
pub const GENERATED_BY: &str = "classify_cell.py";

/// The constants of the module as one JSON object (what a bridge asks instead of copying them).
pub fn constants() -> Record {
    let mut lite_void = Record::Object(Vec::new());
    for (name, reason) in LITE_VOID_REASONS {
        lite_void.set(name, Record::string(reason));
    }
    dict_from(vec![
        ("OUTCOME_SERVE_FAILED", Record::string(OUTCOME_SERVE_FAILED)),
        (
            "OUTCOME_MEASUREMENT_VOID",
            Record::string(OUTCOME_MEASUREMENT_VOID),
        ),
        ("OUTCOME_MEASURED", Record::string(OUTCOME_MEASURED)),
        ("OUTCOME_NOT_MEASURED", Record::string(OUTCOME_NOT_MEASURED)),
        ("KILL_EVENT_KINDS", str_list(&KILL_EVENT_KINDS)),
        ("TRIP_EVENT_KINDS", str_list(&TRIP_EVENT_KINDS)),
        ("BENCH_MODE_FULL", Record::string(BENCH_MODE_FULL)),
        ("BENCH_MODE_LITE", Record::string(BENCH_MODE_LITE)),
        ("BENCH_MODES", str_list(&BENCH_MODES)),
        ("DOWNGRADE_RUN_FAILED", Record::string(DOWNGRADE_RUN_FAILED)),
        (
            "DOWNGRADE_BLACKBOX_KILL",
            Record::string(DOWNGRADE_BLACKBOX_KILL),
        ),
        ("DOWNGRADE_REASONS", str_list(&DOWNGRADE_REASONS)),
        (
            "BENCH_MODE_SOURCE_DECLARED_PREFIX",
            Record::string(BENCH_MODE_SOURCE_DECLARED_PREFIX),
        ),
        (
            "BENCH_MODE_RECORD_NAME",
            Record::string(BENCH_MODE_RECORD_NAME),
        ),
        ("CORRELATION_MATCHED", Record::string(CORRELATION_MATCHED)),
        ("CORRELATION_MISS", Record::string(CORRELATION_MISS)),
        (
            "CORRELATION_NOT_SCANNED",
            Record::string(CORRELATION_NOT_SCANNED),
        ),
        (
            "CORRELATION_UNAVAILABLE",
            Record::string(CORRELATION_UNAVAILABLE),
        ),
        (
            "CORRELATION_NOT_APPLICABLE",
            Record::string(CORRELATION_NOT_APPLICABLE),
        ),
        ("DOWNGRADE_CORRELATIONS", str_list(&DOWNGRADE_CORRELATIONS)),
        ("EVENTS_LOCAL_PARTS", str_list(&EVENTS_LOCAL_PARTS)),
        ("EVENTS_RECOVERED_PARTS", str_list(&EVENTS_RECOVERED_PARTS)),
        (
            "MEASURED_NODE_CLUSTER",
            Record::string(MEASURED_NODE_CLUSTER),
        ),
        ("NODE_SCAN_MATCHED", Record::string(NODE_SCAN_MATCHED)),
        ("NODE_SCAN_MISS", Record::string(NODE_SCAN_MISS)),
        (
            "NODE_SCAN_NOT_SCANNED",
            Record::string(NODE_SCAN_NOT_SCANNED),
        ),
        (
            "NODE_SCAN_NOT_COVERED",
            Record::string(NODE_SCAN_NOT_COVERED),
        ),
        (
            "NODE_SCAN_SKEW_UNDECLARED",
            Record::string(NODE_SCAN_SKEW_UNDECLARED),
        ),
        ("NODE_SCAN_STATUSES", str_list(&NODE_SCAN_STATUSES)),
        ("UNIDENTIFIED_NODE", Record::string(UNIDENTIFIED_NODE)),
        ("LITE_VOID_REASONS", lite_void),
    ])
}
