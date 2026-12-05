//! The stop decision: `stop <= (no cells remaining) or (cell budget used) or (wall clock used) or (too many
//! consecutive failures)`.
//!
//! Port of `evaluate` from `sweep_stop.py`. Every limit comes from the state's `declared_budget`; nothing here
//! supplies a default budget. Validation order matters because only the first problem is reported, so the
//! sequence of checks follows the original.

use crate::campaign_record::{CampaignField, CampaignRecord};
use crate::error::Failure;
use crate::error::SweepError;
use crate::utc::{parse_utc_field, UtcInstant};
use crate::FULL_REPEATS_MIN;
use agent_runtime_support::json::wire::{Record, Text};
use agent_runtime_support::repr_text::exact::repr_str;
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive};

pub const SCHEMA_VERSION: i64 = 1;

const BUDGET_LIMIT_KEYS: [&str; 3] = [
    "max_cells",
    "wall_clock_budget_s",
    "consecutive_failure_limit",
];
const BUDGET_PROVENANCE_KEYS: [&str; 2] = ["declared_by", "basis"];
const ALLOWED_OUTCOMES: &str = "measured|serve_failed|measurement_void|not_measured";
const REPEATS_ABSENT_SOURCE: &str = "absent(declared_budget 에 반복 수가 없다 — 반복 축 신설 전 상태 파일 · 읽기 경로는 판정하고 측정 진입(broad_search cell)은 거부된다)";

/// How a cell ended. `NotMeasured` is neutral: it neither extends nor resets the consecutive-failure count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CellOutcome {
    Measured,
    ServeFailed,
    MeasurementVoid,
    NotMeasured,
}

impl CellOutcome {
    fn from_value(value: CampaignField<'_>) -> Option<Self> {
        [
            ("measured", CellOutcome::Measured),
            ("serve_failed", CellOutcome::ServeFailed),
            ("measurement_void", CellOutcome::MeasurementVoid),
            ("not_measured", CellOutcome::NotMeasured),
        ]
        .into_iter()
        .find_map(|(name, outcome)| value.text_is(name).then_some(outcome))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    CellsExhausted,
    CellBudgetExhausted,
    WallClockExhausted,
    ConsecutiveFailures,
}

impl StopReason {
    pub fn as_str(self) -> &'static str {
        match self {
            StopReason::CellsExhausted => "cells_exhausted",
            StopReason::CellBudgetExhausted => "cell_budget_exhausted",
            StopReason::WallClockExhausted => "wall_clock_exhausted",
            StopReason::ConsecutiveFailures => "consecutive_failures",
        }
    }
}

/// A cell whose recorded repetition request differs from the declared repeat count.
#[derive(Clone, Debug, PartialEq)]
pub struct RepeatMismatch {
    pub cell_key: String,
    pub(crate) requested: CampaignRecord,
    pub(crate) requested_source: CampaignRecord,
    pub declared_budget_repeats: BigInt,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeclaredLimits {
    pub max_cells: BigInt,
    pub wall_clock_budget_s: BigInt,
    pub consecutive_failure_limit: BigInt,
    pub repeats: Option<BigInt>,
}

/// The verdict. Field order is the key order of the JSON the original prints.
#[derive(Clone, Debug, PartialEq)]
pub struct Evaluation {
    pub stopped_by: Vec<StopReason>,
    pub cells_planned: BigInt,
    pub cells_attempted: usize,
    pub cells_remaining: Vec<String>,
    pub consecutive_failures: usize,
    pub elapsed_s: i64,
    pub declared_budget: DeclaredLimits,
    pub budget_declared_by: String,
    pub budget_basis: String,
    pub(crate) budget_repeats_source: CampaignRecord,
    pub runs_attempted: BigInt,
    /// `None` when no repeat count was declared, so there is nothing to compare against.
    pub repeats_mismatch: Option<Vec<RepeatMismatch>>,
    pub repeats_unrecorded: Vec<String>,
    pub evaluated_utc: String,
}

impl Evaluation {
    pub fn stop(&self) -> bool {
        !self.stopped_by.is_empty()
    }

    /// Complete is decided by the remaining cells alone, not by the stop reasons.
    pub fn is_complete(&self) -> bool {
        self.cells_remaining.is_empty()
    }

    /// CLI exit status: 3 when stopping, otherwise 0.
    pub fn exit_code(&self) -> i32 {
        if self.stop() {
            3
        } else {
            0
        }
    }

    /// The JSON document the original prints, in field order.
    pub fn to_value(&self) -> Record {
        self.to_record().into_open()
    }

    /// Pretty-print the evaluation with its original output layout.
    pub fn render_pretty(&self) -> Result<Text<'static>, Failure> {
        self.to_record().dumps_pretty().map_err(|error| {
            crate::campaign_record::record_encode_failure(error)
                .with_diagnostic(crate::campaign_record::encode_error_text(error))
        })
    }

    pub(crate) fn to_record(&self) -> CampaignRecord {
        let mut doc = CampaignRecord::object();
        doc.set("schema_version", SCHEMA_VERSION.into());
        doc.set("stop", self.stop().into());
        doc.set_record(
            "stopped_by",
            CampaignRecord::array(
                self.stopped_by
                    .iter()
                    .map(|reason| CampaignRecord::Native(reason.as_str().into()))
                    .collect(),
            ),
        );
        doc.set(
            "sweep_status",
            if self.is_complete() {
                "complete"
            } else {
                "incomplete"
            }
            .into(),
        );
        doc.set_record(
            "cells_planned",
            CampaignRecord::from_integer(self.cells_planned.clone()),
        );
        doc.set("cells_attempted", self.cells_attempted.into());
        doc.set_record("cells_remaining", string_list(&self.cells_remaining));
        doc.set("consecutive_failures", self.consecutive_failures.into());
        doc.set("elapsed_s", self.elapsed_s.into());
        let limits = &self.declared_budget;
        let mut budget = CampaignRecord::object();
        budget.set_record(
            "max_cells",
            CampaignRecord::from_integer(limits.max_cells.clone()),
        );
        budget.set_record(
            "wall_clock_budget_s",
            CampaignRecord::from_integer(limits.wall_clock_budget_s.clone()),
        );
        budget.set_record(
            "consecutive_failure_limit",
            CampaignRecord::from_integer(limits.consecutive_failure_limit.clone()),
        );
        budget.set_record(
            "repeats",
            limits
                .repeats
                .clone()
                .map_or(CampaignRecord::NULL, CampaignRecord::from_integer),
        );
        doc.set_record("declared_budget", budget);
        doc.set("budget_declared_by", self.budget_declared_by.clone().into());
        doc.set("budget_basis", self.budget_basis.clone().into());
        doc.set_record("budget_repeats_source", self.budget_repeats_source.clone());
        doc.set_record(
            "runs_attempted",
            CampaignRecord::from_integer(self.runs_attempted.clone()),
        );
        doc.set_record("repeats_mismatch", self.mismatch_record());
        doc.set_record("repeats_unrecorded", string_list(&self.repeats_unrecorded));
        doc.set("evaluated_utc", self.evaluated_utc.clone().into());
        doc
    }

    fn mismatch_record(&self) -> CampaignRecord {
        let Some(mismatches) = &self.repeats_mismatch else {
            return CampaignRecord::NULL;
        };
        CampaignRecord::array(
            mismatches
                .iter()
                .map(|entry| {
                    let mut item = CampaignRecord::object();
                    item.set("cell_key", entry.cell_key.clone().into());
                    item.set_record("requested", entry.requested.clone());
                    item.set_record("requested_source", entry.requested_source.clone());
                    item.set_record(
                        "declared_budget_repeats",
                        CampaignRecord::from_integer(entry.declared_budget_repeats.clone()),
                    );
                    item
                })
                .collect(),
        )
    }
}

fn string_list(items: &[String]) -> CampaignRecord {
    CampaignRecord::array(
        items
            .iter()
            .cloned()
            .map(|text| CampaignRecord::Native(text.into()))
            .collect(),
    )
}

/// `_positive_int`: the field must exist and be a real `int` greater than zero.
fn positive_int(
    container: CampaignField<'_>,
    key: &str,
    owner: &str,
) -> Result<BigInt, SweepError> {
    let Some(value) = container.get(key) else {
        return Err(SweepError::stop_eval(format!(
            "{owner}.{key} 미선언 — 예산은 대화 층(깊이 HITL)이 낳는다(§4.8). 스크립트가 기본값을 발명하면 승인 없이 스윕이 돈다."
        )));
    };
    match value.plain_integer() {
        Some(number) if number.is_positive() => Ok(number),
        _ => Err(SweepError::stop_eval(format!(
            "{owner}.{key} 는 양의 정수여야 한다(받은 값: {})",
            value.repr()
        ))),
    }
}

/// Reads the three limits, the optional repeat count with its recorded source, and the approval provenance.
fn read_budget(
    state: CampaignField<'_>,
) -> Result<(DeclaredLimits, CampaignRecord, String, String), SweepError> {
    let Some(budget) = state
        .get("declared_budget")
        .filter(|value| value.is_object())
    else {
        return Err(SweepError::stop_eval(
            "declared_budget 부재 — 셀 수·벽시계·연속 실패 한도를 선언 없이 판정하지 않는다(§4.8)",
        ));
    };
    let [max_cells, wall_clock_budget_s, consecutive_failure_limit] =
        BUDGET_LIMIT_KEYS.map(|key| positive_int(budget, key, "declared_budget"));
    let (max_cells, wall_clock_budget_s, consecutive_failure_limit) =
        (max_cells?, wall_clock_budget_s?, consecutive_failure_limit?);

    let (repeats, repeats_source) = if budget.get("repeats").is_some() {
        let repeats = positive_int(budget, "repeats", "declared_budget")?;
        if repeats < BigInt::from(FULL_REPEATS_MIN) {
            return Err(SweepError::stop_eval(format!(
                "declared_budget.repeats={repeats} 는 full 정의(반복 ≥{FULL_REPEATS_MIN}) 위반이다 — 반복 수를 낮춰 예산을 맞추지 않는다(셀 수·벽시계로 맞춘다)"
            )));
        }
        (
            Some(repeats),
            budget
                .get("repeats_source")
                .unwrap_or(CampaignField::NULL)
                .to_record(),
        )
    } else {
        (None, CampaignRecord::Native(REPEATS_ABSENT_SOURCE.into()))
    };

    let [declared_by, basis] = BUDGET_PROVENANCE_KEYS.map(|key| {
        let value = budget.get(key).unwrap_or(CampaignField::NULL);
        match field_text(value, &format!("declared_budget.{key}"))? {
            Some(text) if !text.trim().is_empty() => Ok(text.into_owned()),
            _ => Err(SweepError::stop_eval(format!(
                "declared_budget.{key} 가 비었다 — 누가 언제 왜 이 숫자를 승인했는지가 남지 않으면 '사람이 숫자를 발명하지 않았다'가 검증 불가가 된다(§4.8)"
            ))),
        }
    });
    let limits = DeclaredLimits {
        max_cells,
        wall_clock_budget_s,
        consecutive_failure_limit,
        repeats,
    };
    Ok((limits, repeats_source, declared_by?, basis?))
}

/// Tally of the cells already attempted.
#[derive(Default)]
struct CellTally {
    attempted: usize,
    consecutive_failures: usize,
    runs_attempted: BigInt,
    repeats_mismatch: Vec<RepeatMismatch>,
    repeats_unrecorded: Vec<String>,
}

fn tally_cells(
    cells: CampaignField<'_>,
    declared_repeats: Option<&BigInt>,
) -> Result<CellTally, SweepError> {
    let mut tally = CellTally::default();
    for (position, cell) in cells.items().enumerate() {
        if !cell.is_object() {
            return Err(SweepError::stop_eval(format!(
                "cells[{position}] 는 객체여야 한다"
            )));
        };
        let key = match field_text(
            cell.get("cell_key").unwrap_or(CampaignField::NULL),
            &format!("cells[{position}].cell_key"),
        )? {
            Some(key) if !key.trim().is_empty() => key.into_owned(),
            _ => {
                return Err(SweepError::stop_eval(format!(
                    "cells[{position}].cell_key 가 비었다 — 셀 좌표 없이는 지도가 성립하지 않는다"
                )))
            }
        };
        let outcome_value = cell.get("cell_outcome").unwrap_or(CampaignField::NULL);
        let Some(outcome) = CellOutcome::from_value(outcome_value) else {
            return Err(SweepError::stop_eval(format!(
                "cells[{position}].cell_outcome 이 3분류 밖이다(받은 값: {} · 허용: {ALLOWED_OUTCOMES}). 모르는 분류를 실패로 접지 않는다 — 부재와 결측은 다르다.",
                outcome_value.repr()
            )));
        };
        tally.attempted += 1;

        match cell.get("repetition").filter(|value| value.is_object()) {
            Some(repetition) => {
                if let Some(runs) = repetition
                    .get("runs_attempted")
                    .and_then(CampaignField::plain_integer)
                {
                    tally.runs_attempted += runs;
                }
                let requested = repetition.get("requested").unwrap_or(CampaignField::NULL);
                if let Some(declared) = declared_repeats.filter(|declared| {
                    !requested.same_value(CampaignField::Open(
                        &agent_runtime_support::json::wire::Record::Integer(declared.to_string()),
                    ))
                }) {
                    tally.repeats_mismatch.push(RepeatMismatch {
                        cell_key: key.clone(),
                        requested: requested.to_record(),
                        requested_source: repetition
                            .get("requested_source")
                            .unwrap_or(CampaignField::NULL)
                            .to_record(),
                        declared_budget_repeats: declared.clone(),
                    });
                }
            }
            _ if outcome == CellOutcome::Measured => tally.repeats_unrecorded.push(key.clone()),
            _ => {}
        }

        match outcome {
            CellOutcome::NotMeasured => {}
            CellOutcome::Measured => tally.consecutive_failures = 0,
            CellOutcome::ServeFailed | CellOutcome::MeasurementVoid => {
                tally.consecutive_failures += 1
            }
        }
    }
    Ok(tally)
}

fn field_text<'a>(
    value: CampaignField<'a>,
    field: &str,
) -> Result<Option<std::borrow::Cow<'a, str>>, SweepError> {
    let text = value.text();
    if value.type_name() == "str" && text.is_none() {
        return Err(SweepError::stop_eval(format!(
            "{field} 는 UTF-8 텍스트여야 한다"
        )));
    }
    Ok(text)
}

/// The keys still to run. Python takes `state.get("cells_remaining") or []`, iterates it, drops non-strings and
/// only afterwards checks that the field is a list; duplicates and blanks are kept.
fn remaining_cells(state: CampaignField<'_>) -> Result<Vec<String>, SweepError> {
    let not_a_list = || SweepError::stop_eval("cells_remaining 은 리스트여야 한다");
    match state.get("cells_remaining") {
        None => Ok(Vec::new()),
        Some(items) if items.is_array() => items
            .items()
            .filter(|item| item.type_name() == "str")
            .map(|item| {
                Ok(field_text(item, "cells_remaining 의 셀 좌표")?
                    .expect("filtered string field")
                    .into_owned())
            })
            .collect(),
        Some(other) if !other.truthy() => Err(not_a_list()),
        Some(other) if matches!(other.type_name(), "int" | "float" | "bool") => {
            Err(SweepError::NotIterable {
                type_name: other.type_name(),
            })
        }
        Some(_) => Err(not_a_list()),
    }
}

fn count_reached(count: usize, limit: &BigInt) -> bool {
    limit.to_u64().is_some_and(|limit| count as u64 >= limit)
}

/// Judges the state at `now`. Pure: no files, clock or environment are read.
pub fn evaluate(state: &Record, now: &UtcInstant) -> Result<Evaluation, SweepError> {
    evaluate_record(CampaignField::Open(state), now)
}

pub(crate) fn evaluate_record(
    state: CampaignField<'_>,
    now: &UtcInstant,
) -> Result<Evaluation, SweepError> {
    if !state.is_object() {
        return Err(SweepError::stop_eval("상태는 JSON 객체여야 한다"));
    };
    let (limits, repeats_source, declared_by, basis) = read_budget(state)?;

    let planned = state.get("cells_planned").unwrap_or(CampaignField::NULL);
    let cells_planned = match planned.plain_integer() {
        Some(planned) if !planned.is_negative() => planned,
        _ => {
            return Err(SweepError::stop_eval(format!(
                "cells_planned 는 0 이상 정수여야 한다(받은 값: {})",
                planned.repr()
            )))
        }
    };
    let cells = match state.get("cells") {
        Some(cells) if cells.is_array() => cells,
        other => {
            return Err(SweepError::stop_eval(format!(
                "cells 는 리스트여야 한다(받은 값: {})",
                repr_str(other.unwrap_or(CampaignField::NULL).type_name())
            )))
        }
    };
    let tally = tally_cells(cells, limits.repeats.as_ref())?;
    let remaining = remaining_cells(state)?;

    let started = parse_utc_field(
        state.get("started_utc").unwrap_or(CampaignField::NULL),
        "started_utc",
    )?;
    let elapsed_s = now.whole_seconds_since(&started);
    if elapsed_s < 0 {
        return Err(SweepError::stop_eval(format!(
            "started_utc 가 --now-utc 보다 미래다(경과 {elapsed_s}s) — 시각 주입이 뒤엉켰다"
        )));
    }

    let mut stopped_by = Vec::new();
    if remaining.is_empty() {
        stopped_by.push(StopReason::CellsExhausted);
    }
    if count_reached(tally.attempted, &limits.max_cells) {
        stopped_by.push(StopReason::CellBudgetExhausted);
    }
    if count_reached(elapsed_s as usize, &limits.wall_clock_budget_s) {
        stopped_by.push(StopReason::WallClockExhausted);
    }
    if count_reached(
        tally.consecutive_failures,
        &limits.consecutive_failure_limit,
    ) {
        stopped_by.push(StopReason::ConsecutiveFailures);
    }

    let repeats_mismatch = limits.repeats.is_some().then_some(tally.repeats_mismatch);
    Ok(Evaluation {
        stopped_by,
        cells_planned,
        cells_attempted: tally.attempted,
        cells_remaining: remaining,
        consecutive_failures: tally.consecutive_failures,
        elapsed_s,
        declared_budget: limits,
        budget_declared_by: declared_by,
        budget_basis: basis,
        budget_repeats_source: repeats_source,
        runs_attempted: tally.runs_attempted,
        repeats_mismatch,
        repeats_unrecorded: tally.repeats_unrecorded,
        evaluated_utc: now.evaluated_text(),
    })
}
