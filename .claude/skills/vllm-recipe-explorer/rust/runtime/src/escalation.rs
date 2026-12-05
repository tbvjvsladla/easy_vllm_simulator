//! `escalation_predicate.py`: the deterministic judge of escalation predicate one ("the model cannot be served").
//!
//! The judgment is one sentence enforced in code: **a host-plane sign never makes predicate one**. A watchdog or thermal kill, an
//! earlyoom kill or an OOM kill says "this host cannot hold that much resident memory now", not "this vLLM cannot take this model";
//! an executed kill inside the window also refutes the model-plane symptom "dies at serve init" (the death was a kill). The kill
//! vocabulary is owned by the classifier (`KILL_EVENT_KINDS`), reached through the [`Dependency`]; it is never copied here.
//!
//! The order is the original's: arguments are bound, `list(symptoms or [])`, `list(kill_hits or [])`, the classifier is loaded, the
//! kill hits are filtered by kind, then collisions, unknown, host, model, refuted, standing, reasons and the verdict. A bad argument
//! fails before the dependency is touched; a bad kill hit only after it. Every value is handled as Python handles it (truthiness,
//! `dict`/`list`/`str` membership, `%s` of any value, the exceptions of `.get` on a non-dict and of hashing a container).

use crate::error::{Error, ErrorKind};
use crate::operation_record::{
    display, ensure_hashable, equal, items, mapping, string, text, truthy, Members, ObjectFields,
};
use crate::pyexpr::Res;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use num_bigint::BigInt;

/// The module name of the original and of its classifier dependency, as exceptions and traces name them.
pub const MODULE: &str = "escalation_predicate";
pub const CLASSIFIER_MODULE: &str = "_classify_cell";

/// `MODEL_PLANE_SYMPTOMS`: the symptoms that can make predicate one (a closed list: a new symptom is an edit and a review).
pub const MODEL_PLANE_SYMPTOMS: [(&str, &str); 3] = [
    (
        "config_arch_unsupported",
        "config 의 architectures/quant_method 를 이 vLLM 이 모른다",
    ),
    (
        "serve_init_immediate_death",
        "serve init 즉사 — 가중치 로드 이전에 죽는다",
    ),
    (
        "transformers_only_fallback",
        "transformers-only 폴백 신호(네이티브 경로 부재)",
    ),
];

/// `HOST_PLANE_SIGNS`: the signs that cannot make predicate one (host resource plane, independent of model and version).
pub const HOST_PLANE_SIGNS: [(&str, &str); 7] = [
    ("watchdog_kill_ack", "호스트 메모리 워치독이 집행한 사살"),
    ("watchdog_trip", "호스트 메모리 워치독의 트립 판정"),
    ("thermal_kill_ack", "SoC 열 임계 사살"),
    ("thermal_trip", "SoC 열 임계 트립 판정"),
    ("earlyoom_kill", "earlyoom 사살"),
    ("docker_kill", "호스트 감시자가 수행한 컨테이너 kill"),
    ("oom_killer", "커널 OOM killer"),
];

/// `REFUTED_BY_KILL`: the model-plane symptoms an executed kill refutes.
pub const REFUTED_BY_KILL: [&str; 1] = ["serve_init_immediate_death"];

/// The three module globals the judgment reads, as the caller holds them (a caller may mutate them; the judgment reads the
/// values given to each call).
#[derive(Clone, Debug)]
pub struct Vocabulary {
    pub model: Members,
    pub host: Members,
    pub refuted: Vec<Record>,
}

impl Vocabulary {
    /// The globals as the module defines them.
    pub fn canonical() -> Vocabulary {
        let table = |rows: &[(&str, &str)]| {
            let mut map = Members::new();
            for (name, why) in rows {
                map.set(name, string(why));
            }
            map
        };
        Vocabulary {
            model: table(&MODEL_PLANE_SYMPTOMS),
            host: table(&HOST_PLANE_SIGNS),
            refuted: REFUTED_BY_KILL.iter().map(|name| string(name)).collect(),
        }
    }

    /// The globals as one JSON object (`{"MODEL_PLANE_SYMPTOMS": {...}, "HOST_PLANE_SIGNS": {...}, "REFUTED_BY_KILL": [...]}`).
    pub fn to_value(&self) -> Record {
        let mut all = Members::new();
        all.set("MODEL_PLANE_SYMPTOMS", Record::Object(self.model.clone()));
        all.set("HOST_PLANE_SIGNS", Record::Object(self.host.clone()));
        all.set("REFUTED_BY_KILL", Record::Array(self.refuted.clone()));
        Record::Object(all)
    }

    /// Replaces the globals the object names (`MODEL_PLANE_SYMPTOMS`/`HOST_PLANE_SIGNS`: objects, `REFUTED_BY_KILL`: array); a member
    /// that is not one of the three, or of the wrong shape, is the error text.
    pub fn replace_from(&mut self, given: &Record) -> Result<(), String> {
        let Record::Object(members) = given else {
            return Err("globals must be an object".to_string());
        };
        for (name, value) in members.iter() {
            match (name.as_str(), value) {
                (Some("MODEL_PLANE_SYMPTOMS"), Record::Object(map)) => self.model = map.clone(),
                (Some("HOST_PLANE_SIGNS"), Record::Object(map)) => self.host = map.clone(),
                (Some("REFUTED_BY_KILL"), Record::Array(items)) => self.refuted = items.clone(),
                _ => {
                    return Err(format!(
                        "globals member {} is not usable",
                        (name).clone().into_owned().repr()
                    ))
                }
            }
        }
        Ok(())
    }
}

// ── exceptions with a chain ──────────────────────────────────────────────────────────────────────

/// An exception as the caller sees it: its class, module and message, the exception it was raised from (`raise ... from`), and the
/// `code` of a `SystemExit`.
#[derive(Clone, Debug)]
pub struct Raised {
    kind: RaisedKind,
    pub module: String,
    pub message: Text<'static>,
    pub cause: Option<Box<Raised>>,
    /// The link to `cause` is the implicit context (`__context__`), not an explicit `raise ... from`.
    pub via_context: bool,
    pub suppress_context: bool,
}

#[derive(Clone, Debug)]
enum RaisedKind {
    Error(ErrorKind),
    External(String),
    Exit(ExitCode),
}

#[derive(Clone, Debug)]
enum ExitCode {
    Status(i64),
    Reported { value: Box<Record>, status: i32 },
    Missing,
}

impl RaisedKind {
    fn from_class(class: &str) -> Self {
        match class {
            "SystemExit" => Self::Exit(ExitCode::Missing),
            name => ErrorKind::from_class(name)
                .map_or_else(|| Self::External(name.to_owned()), Self::Error),
        }
    }
}

impl From<Error> for Raised {
    fn from(failure: Error) -> Raised {
        let module = match failure.kind() {
            ErrorKind::JsonDecode => "json.decoder",
            _ => "builtins",
        };
        Raised::with_kind(
            RaisedKind::Error(failure.kind()),
            module,
            failure.wire_message(),
        )
    }
}

impl Raised {
    pub fn new(class: &str, module: &str, message: Text<'static>) -> Raised {
        Self::with_kind(RaisedKind::from_class(class), module, message)
    }

    pub fn plain_kind(kind: ErrorKind, module: &str, message: Text<'static>) -> Raised {
        Self::with_kind(RaisedKind::Error(kind), module, message)
    }

    fn with_kind(kind: RaisedKind, module: &str, message: Text<'static>) -> Raised {
        Raised {
            kind,
            module: module.to_string(),
            message,
            cause: None,
            via_context: false,
            suppress_context: false,
        }
    }

    pub fn plain(class: &str, message: &str) -> Raised {
        Raised::new(class, "builtins", Text::from(message.to_string()))
    }

    /// `SystemExit(message)`: its code is the message.
    pub fn system_exit(message: Text<'static>) -> Raised {
        let value = Box::new(Record::String(text(&message)));
        Self::with_kind(
            RaisedKind::Exit(ExitCode::Reported { value, status: 1 }),
            "builtins",
            message,
        )
    }

    pub fn exit(status: impl Into<i64>) -> Raised {
        let status = status.into();
        Self::with_kind(
            RaisedKind::Exit(ExitCode::Status(status)),
            "builtins",
            Text::from(status.to_string()),
        )
    }

    pub fn exit_status(&self) -> Option<i32> {
        match &self.kind {
            RaisedKind::Exit(ExitCode::Status(status)) => Some(i32::try_from(*status).unwrap_or(1)),
            RaisedKind::Exit(ExitCode::Reported { status, .. }) => Some(*status),
            RaisedKind::Exit(ExitCode::Missing) => Some(0),
            _ => None,
        }
    }

    pub fn code(&self) -> Option<Record> {
        match &self.kind {
            RaisedKind::Exit(ExitCode::Status(status)) => Some(Record::Integer(status.to_string())),
            RaisedKind::Exit(ExitCode::Reported { value, .. }) => Some(value.as_ref().clone()),
            _ => None,
        }
    }

    pub fn kind(&self) -> Option<ErrorKind> {
        match self.kind {
            RaisedKind::Error(kind) => Some(kind),
            _ => None,
        }
    }

    pub fn class(&self) -> &str {
        match &self.kind {
            RaisedKind::Error(kind) => kind.class(),
            RaisedKind::Exit(_) => "SystemExit",
            RaisedKind::External(name) => name,
        }
    }

    /// `raise self from cause`.
    pub fn from_cause(mut self, cause: Raised) -> Raised {
        self.cause = Some(Box::new(cause));
        self.suppress_context = true;
        self
    }

    pub(crate) fn chain(&self) -> impl Iterator<Item = &Self> {
        std::iter::successors(Some(self), |link| link.cause.as_deref())
    }

    /// `exception_chain`: this exception first, then each cause.
    pub fn chain_record(&self) -> Record {
        let mut rows = Vec::new();
        for link in self.chain() {
            let mut row = Members::new();
            row.set("type", string(link.class()));
            row.set("module", string(&link.module));
            row.set("message", Record::String(text(&link.message)));
            row.set("suppress_context", Record::Bool(link.suppress_context));
            row.set(
                "relation",
                if link.cause.is_some() {
                    string(if link.via_context { "context" } else { "cause" })
                } else {
                    Record::Null
                },
            );
            if let Some(code) = link.code() {
                row.set("code", code);
            }
            rows.push(Record::Object(row));
        }
        Record::Array(rows)
    }

    /// The exception a chain encodes, decoded strictly against the encoding [`Raised::chain_record`] writes: a non-empty list of objects,
    /// top exception first, each with exactly `type`, `module`, `message` (text), `suppress_context` (a bool), `relation` (`null`,
    /// `"cause"` or `"context"`), and `code` if and only if `type` is `SystemExit`. A row has a relation exactly when another row follows
    /// it; `"cause"` is an explicit `__cause__` (with either `suppress_context`: Python sets it on assignment and the caller may set it
    /// back) and `"context"` the implicit one (`suppress_context` false); a last row may have either (`raise ... from None`). Anything else (an empty or
    /// non-list value, a row that is not an object, a missing, extra or wrongly typed member, an unknown relation, an inconsistent link)
    /// is `None`: a caller's acknowledgement is never coerced into an ordinary exception.
    pub fn from_chain_record(rows: &Record) -> Option<Raised> {
        let Record::Array(rows) = rows else {
            return None;
        };
        if rows.is_empty() {
            return None;
        }
        let mut chain: Option<Raised> = None;
        for (position, row) in rows.iter().enumerate().rev() {
            let Record::Object(map) = row else {
                return None;
            };
            let text = |key: &str| match map.field(key) {
                Some(Record::String(text)) => Some((text).clone().into_owned()),
                _ => None,
            };
            let mut kind = RaisedKind::from_class(text("type")?.as_str()?);
            let has_code = matches!(kind, RaisedKind::Exit(_));
            if map.len() != 5 + usize::from(has_code) || has_code != map.field("code").is_some() {
                return None;
            }
            let suppress_context = match map.field("suppress_context") {
                Some(Record::Bool(flag)) => *flag,
                _ => return None,
            };
            let is_last = position + 1 == rows.len();
            let via_context = match (map.field("relation")?, is_last) {
                (Record::Null, true) => false,
                // An explicit `__cause__` is legal with either flag: Python sets `__suppress_context__` when it is assigned, and the
                // caller may set it back; the collector reports `cause` whenever `__cause__` is set.
                (Record::String(relation), false) if relation.as_str() == Some("cause") => false,
                (Record::String(relation), false)
                    if relation.as_str() == Some("context") && !suppress_context =>
                {
                    true
                }
                _ => return None,
            };
            if let Some(code) = map.field("code") {
                let status = match code {
                    Record::Integer(value) => value.parse().unwrap_or(1),
                    Record::Null => 0,
                    _ => 1,
                };
                kind = RaisedKind::Exit(ExitCode::Reported {
                    value: Box::new(code.clone()),
                    status,
                });
            }
            let mut raised = Raised::with_kind(
                kind,
                &text("module")?.as_str().map(str::to_owned)?,
                text("message")?,
            );
            raised.suppress_context = suppress_context;
            raised.via_context = via_context;
            raised.cause = chain.take().map(Box::new);
            chain = Some(raised);
        }
        chain
    }

    /// `Class: message` as an uncaught report names the class (a class of another module is qualified by it).
    fn final_line(&self) -> Text<'static> {
        let name = if self.module == "builtins" || self.module == "__main__" {
            self.class().to_owned()
        } else {
            format!("{}.{}", self.module, self.class())
        };
        let mut line = Text::from(name.to_string());
        if !self.message.is_empty() {
            line.push_str(": ");
            line.push_text(&self.message);
        }
        line
    }

    /// The report of an uncaught exception without the traceback frames: each exception's final `Class: message` block, a cause
    /// before the exception raised from it, with the interpreter's separators.
    pub fn report(&self) -> Text<'static> {
        let mut blocks = Vec::new();
        let mut current = Some(self);
        while let Some(link) = current {
            blocks.push(link);
            current = link.cause.as_deref();
        }
        let mut text = Text::default();
        for (position, link) in blocks.iter().rev().enumerate() {
            if position > 0 {
                // The link joining this block to the one before it is the relation of the block raised from it (top first).
                let joined = blocks[blocks.len() - 1 - position];
                text.push_str(if joined.via_context {
                    "\nDuring handling of the above exception, another exception occurred:\n\n"
                } else {
                    "\nThe above exception was the direct cause of the following exception:\n\n"
                });
            }
            text.push_text(&link.final_line());
            text.push_str("\n");
        }
        text
    }
}

// ── the dependency ───────────────────────────────────────────────────────────────────────────────

/// What `_load_classifier()` returned that the judgment uses: the `KILL_EVENT_KINDS` the module holds (`None` when it holds none:
/// reading it is an `AttributeError`, raised only where the original reads it).
#[derive(Clone, Debug, Default)]
pub struct Loaded {
    pub kill_event_kinds: Option<Vec<Record>>,
}

/// The classifier module as the escalation owner reaches it: its load, and the two functions the command line calls.
pub trait Dependency {
    /// `_load_classifier()`: a fresh load every call.
    fn load(&mut self) -> Result<Loaded, Raised>;
    /// `classify._utc(value, field)`: the owner's UTC wire object `{"datetime_utc": ISO}`.
    fn utc(&mut self, value: &Text<'static>, field: &str) -> Result<Record, Raised>;
    /// `classify.kill_events_in_window(lines, started, ended, tolerance_s)`: the hits (a JSON array).
    fn kill_events(
        &mut self,
        lines: &[Text<'static>],
        started: &Record,
        ended: &Record,
        tolerance_s: &BigInt,
    ) -> Result<Record, Raised>;
    /// What the dependency wrote to standard error since the last call (a transport record's own `stderr`).
    fn take_stderr(&mut self) -> Vec<Text<'static>> {
        Vec::new()
    }
    /// Records an ordered observation of the caller (a check's control record); nothing in a production run.
    fn record_event(&mut self, _name: &str, _fields: Vec<(&str, Record)>) {}
}

// ── judge ────────────────────────────────────────────────────────────────────────────────────────

/// `list(value or [])`.
fn listed(value: &Record) -> Res<Vec<Record>> {
    if truthy(value) {
        items(value).map(std::borrow::Cow::into_owned)
    } else {
        Ok(Vec::new())
    }
}

/// `key in dict` for a dictionary whose keys are strings: only an equal string is a member (a container is unhashable).
fn in_names(names: &Members, key: &Record) -> Res<bool> {
    ensure_hashable(key)?;
    Ok(match key {
        Record::String(text) => names.iter().any(|(name, _)| name == text),
        _ => false,
    })
}

fn in_values(values: &[Record], item: &Record) -> bool {
    values.iter().any(|value| equal(value, item))
}

fn attribute_error() -> Raised {
    Raised::plain(
        "AttributeError",
        &format!("module '{CLASSIFIER_MODULE}' has no attribute 'KILL_EVENT_KINDS'"),
    )
}

/// `%s` of the description a table holds for a name that is in it.
fn describe(names: &Members, key: &Record) -> Text<'static> {
    match key {
        Record::String(text) => names
            .iter()
            .find(|(name, _)| name == text)
            .map(|(_, value)| display(value))
            .unwrap_or_default(),
        _ => Text::default(),
    }
}

fn quoted(parts: &[&Text<'static>]) -> Text<'static> {
    let mut text = Text::default();
    for part in parts {
        text.push_text(part);
    }
    text
}

pub(crate) struct Judgment<Symptom> {
    collisions: Vec<Text<'static>>,
    model_standing: Vec<Symptom>,
    refuted: Vec<Symptom>,
    host_used: Vec<Symptom>,
    unknown: Vec<Symptom>,
    executed: Vec<Record>,
    pub reasons: Vec<Text<'static>>,
}

impl<Symptom> Judgment<Symptom> {
    pub fn holds(&self) -> bool {
        !self.model_standing.is_empty() && self.unknown.is_empty()
    }

    fn explain(
        &mut self,
        name: impl Fn(&Symptom) -> Text<'static>,
        model_description: impl Fn(&Symptom) -> Text<'static>,
        host_description: impl Fn(&Symptom) -> Text<'static>,
    ) -> Res<()> {
        for symptom in &self.host_used {
            self.reasons.push(quoted(&[
                &Text::from("호스트 평면 사인 '"),
                &name(symptom),
                &Text::from("'("),
                &host_description(symptom),
                &Text::from(")은 술어 ① 을 만들지 못한다 — 그것은 '이 모델을 이 vLLM 이 못 받는다' 가 아니라 '이 호스트가 지금 이만큼의 상주를 감당하지 못한다' 는 진술이다. 처방은 예산·KV 클램프·PLE 모드이지 버전핀·포크가 아니다."),
            ]));
        }
        if !self.refuted.is_empty() {
            let first = mapping(&self.executed[0])?;
            let field = |key: &str| display(first.field(key).unwrap_or(&Record::Null));
            let (kind, stamp) = (field("kind"), field("ts"));
            for symptom in &self.refuted {
                self.reasons.push(quoted(&[
                    &Text::from("'"),
                    &name(symptom),
                    &Text::from("' 은 구간 안에 집행된 사살("),
                    &kind,
                    &Text::from(" @ "),
                    &stamp,
                    &Text::from(")이 있어 **반증된다** — 그 죽음은 즉사가 아니라 사살이다."),
                ]));
            }
        }
        for symptom in &self.unknown {
            self.reasons.push(quoted(&[
                &Text::from("'"),
                &name(symptom),
                &Text::from("' 은 닫힌 목록 어디에도 없다 — 증상 어휘를 늘리려면 MODEL_PLANE_SYMPTOMS 를 고쳐라(조용히 통과시키지 않는다)."),
            ]));
        }
        for symptom in &self.model_standing {
            self.reasons.push(quoted(&[
                &Text::from("모델 평면 증상 '"),
                &name(symptom),
                &Text::from("'("),
                &model_description(symptom),
                &Text::from(") 성립."),
            ]));
        }
        for collision in &self.collisions {
            self.reasons.push(quoted(&[
                &Text::from("배선 오류: '"),
                collision,
                &Text::from("' 이 MODEL_PLANE_SYMPTOMS 와 HOST_PLANE_SIGNS 양쪽에 있다 — 판정에서는 호스트 평면이 이긴다(가드는 목록 위생에 의존하지 않는다). 두 목록 중 한쪽에서 지워라."),
            ]));
        }
        if !self.holds() && self.reasons.is_empty() {
            self.reasons.push(Text::from(
                "증상이 하나도 제시되지 않았다 — ① 은 부재로 미충족이다(추측 ✗).",
            ));
        }
        Ok(())
    }

    pub fn into_wire(self, source: Record, symptom: impl Fn(Symptom) -> Record) -> Members {
        let mut result = Members::new();
        result.set("predicate_1", Record::Bool(self.holds()));
        let texts = |values: Vec<Text<'static>>| {
            Record::Array(
                values
                    .iter()
                    .map(|value| Record::String(text(value)))
                    .collect(),
            )
        };
        let symptoms =
            |values: Vec<Symptom>| Record::Array(values.into_iter().map(&symptom).collect());
        result.set("vocabulary_collisions", texts(self.collisions));
        result.set("model_plane_standing", symptoms(self.model_standing));
        result.set("model_plane_refuted", symptoms(self.refuted));
        result.set("host_plane_ignored", symptoms(self.host_used));
        result.set("unknown_symptoms", symptoms(self.unknown));
        result.set("kill_events_executed", Record::Array(self.executed));
        result.set("evidence_source", source);
        result.set("reasons", texts(self.reasons));
        result.set(
            "note",
            string(
                "술어 ① 만 판정한다. escalation 발동은 ① ∧ ② 이며 ② 는 외부 교차검증이다(§5.5).",
            ),
        );
        result
    }
}

fn executed_hits(
    dependency: &mut dyn Dependency,
    hits: Vec<Record>,
) -> Result<Vec<Record>, Raised> {
    let loaded = dependency.load()?;
    let mut executed = Vec::new();
    for hit in hits {
        let kind = mapping(&hit)?.field("kind").unwrap_or(&Record::Null);
        let kinds = loaded
            .kill_event_kinds
            .as_ref()
            .ok_or_else(attribute_error)?;
        if in_values(kinds, kind) {
            executed.push(hit);
        }
    }
    Ok(executed)
}

fn description<'a>(table: &'a [(&str, &str)], name: &Text<'static>) -> Option<&'a str> {
    table
        .iter()
        .find_map(|(key, meaning)| name.as_str().eq(&Some(key)).then_some(*meaning))
}

/// Judges CLI symptom names against the declared vocabulary. The classifier owns
/// the hit payload, including arbitrary JSON evidence fields carried into the report.
pub(crate) fn judge_names(
    dependency: &mut dyn Dependency,
    symptoms: Vec<Text<'static>>,
    hits: Record,
) -> Result<Judgment<Text<'static>>, Raised> {
    let hits = match hits {
        Record::Array(hits) => hits,
        other => listed(&other)?,
    };
    let executed = executed_hits(dependency, hits)?;
    let mut collisions: Vec<_> = MODEL_PLANE_SYMPTOMS
        .iter()
        .filter(|(kind, _)| HOST_PLANE_SIGNS.iter().any(|(host, _)| host == kind))
        .map(|(kind, _)| Text::from(kind.to_string()))
        .collect();
    collisions.sort_by(|a, b| a.code_points().cmp(b.code_points()));
    let mut report = Judgment {
        collisions,
        model_standing: Vec::new(),
        refuted: Vec::new(),
        host_used: Vec::new(),
        unknown: Vec::new(),
        executed,
        reasons: Vec::new(),
    };
    for symptom in symptoms {
        if description(&HOST_PLANE_SIGNS, &symptom).is_some() {
            report.host_used.push(symptom);
        } else if description(&MODEL_PLANE_SYMPTOMS, &symptom).is_none() {
            report.unknown.push(symptom);
        } else if !report.executed.is_empty()
            && REFUTED_BY_KILL
                .iter()
                .any(|kind| symptom.as_str().eq(&Some(kind)))
        {
            report.refuted.push(symptom);
        } else {
            report.model_standing.push(symptom);
        }
    }
    report.explain(
        Text::clone,
        |name| {
            Text::from((description(&MODEL_PLANE_SYMPTOMS, name).unwrap_or_default()).to_string())
        },
        |name| Text::from((description(&HOST_PLANE_SIGNS, name).unwrap_or_default()).to_string()),
    )?;
    Ok(report)
}

/// `judge(symptoms, kill_hits, events_scanned="none")`: the verdict dictionary (`predicate_1` and the evidence behind it).
pub fn judge(
    dependency: &mut dyn Dependency,
    vocabulary: &Vocabulary,
    symptoms: &Record,
    kill_hits: &Record,
    events_scanned: &Record,
) -> Result<Members, Raised> {
    let report = judge_record(dependency, vocabulary, symptoms, kill_hits)?;
    Ok(report.into_wire(events_scanned.clone(), |value| value))
}

pub(crate) fn judge_record(
    dependency: &mut dyn Dependency,
    vocabulary: &Vocabulary,
    symptoms: &Record,
    kill_hits: &Record,
) -> Result<Judgment<Record>, Raised> {
    let symptoms = listed(symptoms)?;
    let kill_hits = listed(kill_hits)?;
    let executed = executed_hits(dependency, kill_hits)?;
    let (model, host) = (&vocabulary.model, &vocabulary.host);
    let mut collisions: Vec<Text<'static>> = model
        .iter()
        .filter(|(name, _)| host.iter().any(|(other, _)| other == name))
        .map(|(name, _)| (name).clone().into_owned())
        .collect();
    collisions.sort_by(|a, b| a.code_points().cmp(b.code_points()));
    let mut unknown = Vec::new();
    for symptom in &symptoms {
        if !in_names(model, symptom)? && !in_names(host, symptom)? {
            unknown.push(symptom.clone());
        }
    }
    let mut host_used = Vec::new();
    let mut model_claimed = Vec::new();
    for symptom in &symptoms {
        if in_names(host, symptom)? {
            host_used.push(symptom.clone());
        }
    }
    for symptom in &symptoms {
        if in_names(model, symptom)? && !in_names(host, symptom)? {
            model_claimed.push(symptom.clone());
        }
    }
    let refuted: Vec<Record> = if executed.is_empty() {
        Vec::new()
    } else {
        model_claimed
            .iter()
            .filter(|symptom| in_values(&vocabulary.refuted, symptom))
            .cloned()
            .collect()
    };
    let model_standing: Vec<Record> = model_claimed
        .iter()
        .filter(|symptom| !in_values(&refuted, symptom))
        .cloned()
        .collect();

    let mut report = Judgment {
        collisions,
        model_standing,
        refuted,
        host_used,
        unknown,
        executed,
        reasons: Vec::new(),
    };
    report.explain(
        display,
        |key| describe(model, key),
        |key| describe(host, key),
    )?;
    Ok(report)
}
