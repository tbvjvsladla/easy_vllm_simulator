//! The file-writing operations of the repeat axis: [`record_run`] writes a run's boundary facts and
//! [`aggregate_level`] adds the repeat axis to a level's representative `measured.json`, in place.
//!
//! Observable behaviour kept from the original: `record_run` creates the run directory (and its parents) before it
//! writes, so an unwritable file leaves the directory behind; both writers open (create or truncate) the file
//! *before* the text is encoded, so text with a lone surrogate leaves an empty file; every document is
//! `json.dumps(doc, ensure_ascii=False, indent=2) + "\n"`; `aggregate_level` is idempotent because it drops the
//! keys it owns before it adds them again (at the end of the document, in a fixed order).
use crate::error::ErrorKind;

use agent_runtime_support::decimal;

use crate::campaign_record::record_text;
use crate::campaign_record::{CampaignField, CampaignRecord};
use crate::guidellm::Failure;
use crate::pyfs::native as fs;
use crate::repeat_axis::{
    band_pct, repeat_axis_error, AGGREGATE_KEYS, BAND_FORMULA, BAND_METRIC,
    IMPLEMENTED_REPEAT_KINDS, REPEAT_KINDS, RUN_META_NAME, RUN_METRIC_KEYS,
};
use crate::repeat_text::native_text as cat;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::exact::repr_str;
use num_bigint::BigInt;
use std::path::{Path, PathBuf};

const MEASURED_NAME: &str = "measured.json";
const RUN_PROVENANCE: &str = "measured(sweep_bench 반복 루프 · 시각은 run 경계에서 잰 벽시계)";
const REPRESENTATIVE_RUN_RULE: &str =
    "첫 완주 run — 최상위 측정 필드·판정점·인증서가 이 run 하나에 묶인다(합성 ✗)";

/// `Path(value)`: a string is the path; any other type is the `TypeError` pathlib raises.
pub fn path_from_value(value: &Record) -> Result<PathBuf, Failure> {
    match value {
        Record::String(_) => CampaignField::Open(value).path().map(|path| fs::normalize(&path)),
        _ => Err(Failure::builtin(ErrorKind::TypeError,
            &format!(
                "argument should be a str or an os.PathLike object where __fspath__ returns a str, not '{}'",
                value.type_name()
            ),
        )),
    }
}

/// The indented document followed by its terminating newline.
fn document_text(
    document: &Record,
) -> Result<agent_runtime_support::json::wire::Text<'static>, Failure> {
    let mut text = crate::json_stream::render_indented(document, 2)?;
    text.push_str("\n");
    Ok(text)
}

// ── record_run ──────────────────────────────────────────────────────────────────

/// A run's boundary facts as the sweep driver reports them. The values are written as given: the original does
/// not look at their type.
#[derive(Clone, Debug)]
pub struct RunBoundary {
    pub level: Record,
    pub run: Record,
    pub started_utc: Record,
    pub ended_utc: Record,
    pub run_bench_rc: Record,
    pub parse_rc: Record,
}

impl RunBoundary {
    fn fields(&self) -> [(&'static str, &Record); 6] {
        [
            ("level", &self.level),
            ("run", &self.run),
            ("started_utc", &self.started_utc),
            ("ended_utc", &self.ended_utc),
            ("run_bench_rc", &self.run_bench_rc),
            ("parse_rc", &self.parse_rc),
        ]
    }

    fn to_document(&self) -> Record {
        let mut fields = Record::Object(Vec::with_capacity(8));
        fields.set("schema_version", Record::Integer((1).to_string()));
        for (key, field) in self.fields() {
            fields.set(key, field.clone());
        }
        fields.set("provenance", record_text(RUN_PROVENANCE));
        fields
    }
}

/// Writes `repeat_run.json` into `run_dir` (created with its parents if needed) and returns the file's path.
///
/// Failure state: a directory that could not be made leaves what was made; a file that could not be written leaves
/// the directory (and, for text that cannot be encoded, an empty file).
pub fn record_run(run_dir: &Record, boundary: &RunBoundary) -> Result<PathBuf, Failure> {
    write_run_boundary(&path_from_value(run_dir)?, || boundary.to_document())
}

pub(crate) fn record_run_from_cli(
    run_dir: &Path,
    boundary: &RunBoundary,
) -> Result<PathBuf, Failure> {
    write_run_boundary(&fs::normalize(run_dir), || boundary.to_document())
}

fn write_run_boundary(
    run_dir: &Path,
    document: impl FnOnce() -> Record,
) -> Result<PathBuf, Failure> {
    fs::mkdir_parents_exist_ok(run_dir)?;
    let text = document_text(&document())?;
    let out = fs::join(run_dir, RUN_META_NAME);
    fs::write_json_text(&out, &text)?;
    Ok(out)
}

// ── aggregate_level ─────────────────────────────────────────────────────────────

/// One run directory of a level: its number and its path. Run 1 is the level directory itself (the layout older
/// consumers expect); `run_NN` directories with `NN >= 2` are the others.
struct RunDirectory {
    number: BigInt,
    path: PathBuf,
    /// The `dir` field of the run's entry: `.` for the level directory, the directory name otherwise.
    label: String,
    is_level_dir: bool,
}

/// `^run_(\d{2,})$` on a directory name: the run number. `$` also matches before one trailing newline.
fn run_directory_number(name: &str) -> Option<BigInt> {
    let body = name.strip_suffix('\n').unwrap_or(name);
    let digits = body.strip_prefix("run_")?;
    if digits.chars().count() < 2 || !digits.chars().all(decimal::is_decimal) {
        return None;
    }
    agent_runtime_support::decimal::int_from_code_points(digits.chars().map(u32::from)).ok()
}

fn run_directories(level_dir: &Path) -> Result<Vec<RunDirectory>, Failure> {
    let mut found = vec![RunDirectory {
        number: BigInt::from(1),
        path: level_dir.to_path_buf(),
        label: ".".to_owned(),
        is_level_dir: true,
    }];
    if fs::is_dir(level_dir)? {
        for name in fs::list_dir(level_dir)? {
            let path = fs::join(level_dir, &name);
            let number = name.to_str().and_then(run_directory_number);
            if fs::is_dir(&path)? {
                if let Some(number) = number.filter(|number| *number >= BigInt::from(2)) {
                    found.push(RunDirectory {
                        number,
                        path,
                        label: name.into_string().expect("valid run directory name"),
                        is_level_dir: false,
                    });
                }
            }
        }
    }
    found.sort_by(|left, right| left.number.cmp(&right.number));
    Ok(found)
}

/// `value == 0` for a JSON value (`0`, `0.0` and `False` are equal to it).
fn is_zero(value: Option<CampaignField<'_>>) -> bool {
    value.is_some_and(|value| {
        value.boolean() == Some(false)
            || value.number().is_some_and(|number| {
                number.order(&crate::campaign_record::RecordNumber::Int(BigInt::from(0)))
                    == Some(std::cmp::Ordering::Equal)
            })
    })
}

fn load_run_record(path: &Path) -> Result<Option<CampaignRecord>, Failure> {
    Ok(CampaignRecord::load_path(path)?.filter(|record| record.value().is_object()))
}

fn field_or_null(record: Option<CampaignField<'_>>, key: &str) -> Record {
    record
        .and_then(|record| record.get(key))
        .map_or(Record::Null, |field| field.to_record().into_open())
}

fn index_error() -> Failure {
    Failure::builtin(ErrorKind::IndexError, "list index out of range")
}

/// What the aggregation asks of a level: the request the sweep recorded and the repeat kind.
#[derive(Clone, Copy, Debug)]
pub struct AggregateRequest<'a> {
    pub requested: &'a Record,
    pub requested_source: &'a Record,
    pub kind: &'a Record,
}

fn kind_is_implemented(kind: &Record) -> bool {
    IMPLEMENTED_REPEAT_KINDS
        .iter()
        .any(|known| CampaignField::Open(kind).text_is(known))
}

fn tuple_text(names: &[&str]) -> String {
    let inner: Vec<String> = names.iter().map(|name| repr_str(name)).collect();
    if inner.len() == 1 {
        format!("({},)", inner[0])
    } else {
        format!("({})", inner.join(", "))
    }
}

/// Adds the repeat axis to the representative run's `measured.json` of `level_dir`, in place, and returns the
/// document written. The representative run is the first completed run - always run 1, since a level whose first
/// run broke is a clamp, not a measured level - so the top-level fields the judgment point and the certificate read
/// stay that run's parser output (never an average).
///
/// Failure state: nothing is written when the aggregation fails; a write that fails after the file was opened
/// leaves it truncated (see the module documentation).
pub fn aggregate_level(
    level_dir: &Record,
    request: &AggregateRequest<'_>,
) -> Result<Record, Failure> {
    let level_dir = path_from_value(level_dir)?;
    if !kind_is_implemented(request.kind) {
        return Err(repeat_axis_error(cat!(
            "repeat_kind=",
            request.kind.repr(),
            " 는 구현되지 않았다(구현: ",
            tuple_text(&IMPLEMENTED_REPEAT_KINDS),
            " · 선언 슬롯: ",
            tuple_text(&REPEAT_KINDS),
            ")"
        )));
    }
    let measured_path = fs::join(&level_dir, MEASURED_NAME);
    let measurement_ok = |record: CampaignField<'_>| {
        record
            .get("measurement_ok")
            .and_then(CampaignField::boolean)
            == Some(true)
    };
    let representative = match load_run_record(&measured_path)? {
        Some(document) if measurement_ok(document.value()) => document,
        _ => {
            return Err(repeat_axis_error(cat!(
                crate::cli::path_display(&measured_path),
                " 가 완주한 대표 run 이 아니다 — 절삭 레벨은 집계 대상이 아니다"
            )))
        }
    };

    let mut runs: Vec<Record> = Vec::new();
    let mut completed: Vec<usize> = Vec::new();
    for directory in run_directories(&level_dir)? {
        let meta_path = fs::join(&directory.path, RUN_META_NAME);
        let meta = match load_run_record(&meta_path)? {
            Some(meta) => meta,
            _ => {
                return Err(repeat_axis_error(cat!(
                    crate::cli::path_display(&meta_path),
                    " 부재·파손 — run 경계 사실이 없으면 시각 대조가 성립하지 않는다"
                )))
            }
        };
        let meta = meta.value();
        let loaded;
        let measured = if directory.is_level_dir {
            Some(representative.value())
        } else {
            loaded = load_run_record(&fs::join(&directory.path, MEASURED_NAME))?;
            loaded.as_ref().map(CampaignRecord::value)
        };
        let ok = is_zero(meta.get("run_bench_rc"))
            && is_zero(meta.get("parse_rc"))
            && measured.is_some_and(measurement_ok);
        let mut entry = Record::Object(Vec::with_capacity(7 + RUN_METRIC_KEYS.len()));
        entry.set("run", Record::Integer(directory.number.to_string()));
        entry.set("dir", record_text(&directory.label));
        for key in ["started_utc", "ended_utc", "run_bench_rc", "parse_rc"] {
            entry.set(key, field_or_null(Some(meta), key));
        }
        entry.set("measurement_ok", Record::Bool(ok));
        for key in RUN_METRIC_KEYS {
            entry.set(key, field_or_null(measured, key));
        }
        if ok {
            completed.push(runs.len());
        }
        runs.push(entry);
    }

    let metric_values: Vec<Record> = completed
        .iter()
        .map(|&index| entry_field(&runs[index], BAND_METRIC))
        .collect();
    let band = band_pct(&Record::Array(metric_values))?;
    let first_completed = completed.first().ok_or_else(index_error)?;

    let Record::Object(mut fields) = representative.into_open() else {
        unreachable!("the representative run is an object")
    };
    fields.retain(|(key, _)| {
        !AGGREGATE_KEYS
            .iter()
            .any(|owned| key.as_str() == Some(owned))
    });
    let mut document = Record::Object(fields);
    document.set("runs", Record::Array(runs.clone()));
    document.set("repeats_requested", request.requested.clone());
    document.set("repeats_requested_source", request.requested_source.clone());
    document.set(
        "repeats_completed",
        Record::Integer(completed.len().to_string()),
    );
    document.set("repeat_kind", request.kind.clone());
    document.set(
        "representative_run",
        entry_field(&runs[*first_completed], "run"),
    );
    document.set(
        "representative_run_rule",
        record_text(REPRESENTATIVE_RUN_RULE),
    );
    document.set(
        "repro_band_pct",
        band.percent.map_or(Record::Null, Record::Float),
    );
    document.set("repro_band_source", record_text(&band.source));
    document.set("repro_band_metric", record_text(BAND_METRIC));
    document.set("repro_band_formula", record_text(BAND_FORMULA));

    let text = document_text(&document)?;
    fs::write_json_text(&measured_path, &text)?;
    Ok(document)
}

fn entry_field(entry: &Record, key: &str) -> Record {
    entry.get(key).cloned().unwrap_or(Record::Null)
}
