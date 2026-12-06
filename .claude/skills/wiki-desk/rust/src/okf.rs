//! OKF 0.2 concept checks and the persisted pointer card.
use crate::contract::{alias_map, compile_pattern};
use crate::doc_naming::valid_date;
use crate::frontmatter::{body_text, emit_yaml, split_frontmatter, Frontmatter};
use crate::{entries, json, nonempty, Object};
use agent_runtime_support::serde_json::{self, Value};
use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

pub const PRODUCER_ACTOR: &str = "process:wiki-desk-ts";
const CARD_KEYS: [&str; 12] = [
    "type",
    "title",
    "description",
    "resource",
    "tags",
    "generated",
    "authority",
    "source_meta",
    "source_meta_unknown",
    "needs_review",
    "review_reasons",
    "source_sha256",
];

static ISO_OFFSET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]+)?(Z|[+-][0-9]{2}:[0-9]{2})$").unwrap()
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Generated {
    pub by: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Authority {
    pub document_type: String,
    pub authority_rank: f64,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Card {
    #[serde(rename = "type")]
    pub kind: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub resource: String,
    pub tags: Vec<String>,
    pub generated: Generated,
    pub authority: Authority,
    pub source_meta: Object,
    pub source_meta_unknown: Object,
    pub needs_review: bool,
    pub review_reasons: Vec<String>,
    pub source_sha256: String,
    pub extra: Object,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct CheckIssue {
    pub code: &'static str,
    pub path: String,
    pub detail: String,
}

pub fn verified_events(data: &Object) -> &[Value] {
    match data.get("verified") {
        None => &[],
        Some(Value::Array(events)) => events,
        Some(event) => std::slice::from_ref(event),
    }
}

pub fn trust_tier(data: &Object) -> &'static str {
    let events = verified_events(data);
    if events.is_empty() {
        "unverified"
    } else if events.iter().any(|event| {
        event["by"]
            .as_str()
            .is_some_and(|by| by.starts_with("human:"))
    }) {
        "human-reviewed"
    } else {
        "machine-confirmed"
    }
}

fn log_headings(body: &str) -> Vec<&str> {
    static HEADING: LazyLock<Regex> =
        LazyLock::new(|| compile_pattern(r"^##[ \t]+(.*?)[ \t]*#*[ \t]*$").unwrap());
    static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ {0,3}(`{3,}|~{3,})").unwrap());
    let mut fence: Option<&str> = None;
    let mut headings = Vec::new();
    for line in body
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
    {
        let marker = FENCE
            .captures(line)
            .unwrap()
            .and_then(|m| m.get(1))
            .map(|m| m.as_str());
        if let Some(open) = fence {
            if marker.is_some_and(|mark| mark.starts_with(open) && crate::trim(line) == mark) {
                fence = None;
            }
        } else if marker.is_some() {
            fence = marker;
        } else if let Some(head) = HEADING.captures(line).unwrap().and_then(|m| m.get(1)) {
            headings.push(head.as_str());
        }
    }
    headings
}

fn iso_date(text: &str) -> bool {
    static DATE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([0-9]{4})-([0-9]{2})-([0-9]{2})$").unwrap());
    DATE.captures(text).unwrap().is_some_and(|m| {
        let n = |i: usize| m[i].parse::<u32>().unwrap();
        valid_date(n(1), n(2), n(3))
    })
}

pub fn check_concept(text: &str, rel: &str) -> Vec<CheckIssue> {
    let fm = split_frontmatter(text);
    let issue = |code, detail: String| CheckIssue {
        code,
        path: rel.into(),
        detail,
    };
    let data = match &fm {
        Frontmatter::Error { error, .. } => {
            return vec![issue("okf.frontmatter_parse", error.clone())]
        }
        Frontmatter::None => None,
        Frontmatter::Ok { data, .. } => Some(data),
    };
    match rel.rsplit('/').next().unwrap() {
        "index.md" => {
            let extra: Vec<_> = data
                .into_iter()
                .flat_map(entries)
                .map(|(key, _)| key.as_str())
                .filter(|key| rel.contains('/') || *key != "okf_version")
                .collect();
            if extra.is_empty() {
                Vec::new()
            } else {
                vec![issue(
                    "okf.index_frontmatter",
                    format!("index.md frontmatter 금지 키: {}", extra.join(", ")),
                )]
            }
        }
        "log.md" => log_headings(body_text(text, &fm))
            .into_iter()
            .filter(|h| !iso_date(h))
            .map(|h| {
                issue(
                    "okf.log_date",
                    format!("로그 날짜 헤딩은 YYYY-MM-DD여야 함: {h}"),
                )
            })
            .collect(),
        _ => {
            let Some(data) = data else {
                return vec![issue(
                    "okf.missing_frontmatter",
                    "concept 문서는 YAML frontmatter 필요".into(),
                )];
            };
            let mut out = Vec::new();
            if !data.get("type").is_some_and(nonempty) {
                out.push(issue(
                    "okf.missing_type",
                    "type(비어있지 않은 문자열) 필수".into(),
                ));
            }
            if data.get("generated").is_some_and(|v| !nonempty(&v["by"])) {
                out.push(issue("okf.generated_by", "generated.by(actor) 필수".into()));
            }
            for (i, event) in verified_events(data).iter().enumerate() {
                if !nonempty(&event["by"]) {
                    out.push(issue(
                        "okf.verified_by",
                        format!("verified[{i}].by(actor) 필수"),
                    ));
                }
            }
            if let Some(sources) = data.get("sources") {
                if let Some(sources) = sources.as_array() {
                    for (i, source) in sources.iter().enumerate() {
                        if !nonempty(&source["resource"]) {
                            out.push(issue(
                                "okf.source_resource",
                                format!("sources[{i}].resource 필수"),
                            ));
                        }
                    }
                } else {
                    out.push(issue("okf.sources_shape", "sources는 리스트여야 함".into()));
                }
            }
            if data
                .get("type")
                .is_some_and(|t| t == "Attested Computation")
                && !data.get("runtime").is_some_and(nonempty)
            {
                out.push(issue(
                    "okf.runtime_missing",
                    "Attested Computation은 runtime 필수".into(),
                ));
            }
            out
        }
    }
}

pub fn round_trip(text: &str) -> Result<String, String> {
    let fm = split_frontmatter(text);
    match &fm {
        Frontmatter::None => Ok(text.into()),
        Frontmatter::Error { error, .. } => Err(format!("YAML 파싱 실패: {error}")),
        Frontmatter::Ok { data, .. } => Ok(format!(
            "---\n{}---\n{}",
            emit_yaml(data),
            body_text(text, &fm)
        )),
    }
}

pub fn render_card(card: &Card) -> Result<String, String> {
    let clash: Vec<_> = entries(&card.extra)
        .into_iter()
        .map(|(k, _)| k.as_str())
        .filter(|k| CARD_KEYS.contains(k))
        .collect();
    if !clash.is_empty() {
        return Err(format!("extra 키가 카드 키와 겹침: {}", clash.join(", ")));
    }
    let mut data = serde_json::to_value(card).map_err(|e| e.to_string())?;
    let data = data.as_object_mut().unwrap();
    let extra = data.shift_remove("extra").unwrap();
    if let Value::Object(extra) = extra {
        data.extend(extra);
    }
    let mut heading = card.title.as_deref().unwrap_or(&card.resource).to_owned();
    // Each replacement consumes surrounding JS whitespace, including consecutive blank lines.
    let mut at = 0;
    while let Some(relative) = heading[at..].find('\n') {
        let i = at + relative;
        let start = heading[..i]
            .trim_end_matches(crate::whitespace)
            .len()
            .max(at);
        let end = heading.len() - heading[i + 1..].trim_start_matches(crate::whitespace).len();
        heading.replace_range(start..end, " ");
        at = start + 1;
    }
    Ok(format!(
        "---\n{}---\n\n# {heading}\n\n- 원문: `{}`\n",
        emit_yaml(data),
        card.resource
    ))
}

type Shape = [(&'static str, fn(&Value) -> bool)];

fn strings(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|list| list.iter().all(Value::is_string))
}

fn shape_error(data: &Value, shape: &Shape) -> Option<&'static str> {
    shape
        .iter()
        .find(|(key, check)| data.get(key).is_none_or(|value| !check(value)))
        .map(|(key, _)| *key)
}

pub fn parse_card(text: &str, rel: &str) -> Result<Card, String> {
    let fail = |detail| format!("{rel}: {detail}");
    let mut data = match split_frontmatter(text) {
        Frontmatter::None => return Err(fail("카드에 frontmatter 없음".into())),
        Frontmatter::Error { error, .. } => {
            return Err(fail(format!("카드 frontmatter 파싱 불가: {error}")))
        }
        Frontmatter::Ok { data, .. } => Value::Object(data),
    };
    let optional_string = |v: &Value| v.is_null() || v.is_string();
    let card: &Shape = &[
        ("type", nonempty),
        ("title", optional_string),
        ("description", optional_string),
        ("resource", nonempty),
        ("tags", strings),
        ("generated", Value::is_object),
        ("authority", Value::is_object),
        ("source_meta", Value::is_object),
        ("source_meta_unknown", Value::is_object),
        ("needs_review", Value::is_boolean),
        ("review_reasons", strings),
        ("source_sha256", nonempty),
    ];
    let generated: &Shape = &[
        ("by", nonempty),
        ("at", |v| {
            v.as_str().is_some_and(|s| ISO_OFFSET.is_match(s).unwrap())
        }),
    ];
    let authority: &Shape = &[
        ("document_type", nonempty),
        ("authority_rank", |v| {
            v.as_f64()
                .is_some_and(|n| n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0)
        }),
        ("role", nonempty),
    ];
    let bad = shape_error(&data, card)
        .map(str::to_owned)
        .or_else(|| {
            shape_error(&data["generated"], generated).map(|key| format!("generated.{key}"))
        })
        .or_else(|| {
            shape_error(&data["authority"], authority).map(|key| format!("authority.{key}"))
        });
    if let Some(key) = bad {
        return Err(fail(format!("카드 필드 형식 오류: {key}")));
    }
    let fields = data.as_object_mut().unwrap();
    let (known, extra) = std::mem::take(fields)
        .into_iter()
        .partition(|(key, _)| CARD_KEYS.contains(&key.as_str()));
    *fields = known;
    fields.insert("extra".into(), Value::Object(extra));
    let card: Card = serde_json::from_value(data).map_err(|e| fail(e.to_string()))?;
    let reasons = card.review_reasons.len();
    if card.needs_review != (reasons > 0) {
        return Err(fail(format!(
            "카드 불변식 위반: needs_review({})와 review_reasons({reasons}건) 불일치",
            card.needs_review
        )));
    }
    if !card.tags.contains(&card.kind) {
        return Err(fail(format!(
            "카드 불변식 위반: type({})이 tags에 없음",
            card.kind
        )));
    }
    Ok(card)
}

fn equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| equal(a, b)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equal(a, b))
        }
        (Value::Number(a), Value::Number(b)) => {
            a.as_f64().unwrap().to_bits() == b.as_f64().unwrap().to_bits()
        }
        _ => a == b,
    }
}

/// Build the pointer metadata from already-read source bytes and a validated contract.
/// The digest and record timestamp come from the caller.
pub(crate) fn infer_filename<'a>(
    pattern: &Regex,
    basename: &'a str,
) -> Result<Option<(&'a str, &'a str)>, String> {
    Ok(pattern
        .captures(basename)
        .map_err(|e| e.to_string())?
        .and_then(|m| {
            m.name("yymmddhh")?;
            Some((m.name("prefix")?.as_str(), m.name("title")?.as_str()))
        }))
}

pub fn build_card(
    path: &str,
    source_sha256: &str,
    fm: &Frontmatter<'_>,
    contract: &Value,
    authority: Authority,
    now: &str,
    decode_error: Option<&str>,
) -> Result<Card, String> {
    if !ISO_OFFSET.is_match(now).unwrap() {
        return Err(format!("nowIso는 UTC offset 포함 ISO 8601이어야 함: {now}"));
    }
    let pattern = compile_pattern(
        contract["filename_pattern"]
            .as_str()
            .expect("validated contract"),
    )
    .map_err(|e| e.to_string())?;
    let basename = path.rsplit('/').next().unwrap();
    let inferred = infer_filename(&pattern, basename)?;
    let mut reasons = Vec::new();
    if let Some(error) = decode_error {
        reasons.push(format!("원문 UTF-8 디코딩 불가: {error}"));
    }
    if inferred.is_none() {
        reasons.push(format!("파일명 규칙 위반: {path}"));
    }
    if let Frontmatter::Error { error, .. } = fm {
        reasons.push(format!("frontmatter 파싱 불가: {error}"));
    }
    let empty = Object::new();
    let data = match fm {
        Frontmatter::Ok { data, .. } => data,
        _ => &empty,
    };
    let aliases = alias_map(
        contract["frontmatter_aliases"]
            .as_object()
            .expect("validated contract"),
    )?;
    let mut meta = Object::new();
    let mut unknown = Object::new();
    let mut conflicts = Vec::new();
    let mut blanks = Vec::new();
    let (mut title, mut description, mut kind) = (None, None, None);
    for (key, value) in entries(data) {
        let canonical = aliases.get(key.as_str()).copied();
        let slot = match canonical {
            Some("title") => Some(&mut title),
            Some("description") => Some(&mut description),
            Some("document_type") => Some(&mut kind),
            _ => None,
        };
        if let Some(slot) = slot {
            if value.is_null() {
                continue;
            }
            if let Some(text) = value.as_str() {
                if crate::trim(text).is_empty() {
                    blanks.push(key);
                    continue;
                }
                if slot.is_none_or(|old| old == text) {
                    *slot = Some(text);
                    continue;
                }
            }
        } else if let Some(canonical) = canonical {
            match meta.get(canonical) {
                None => {
                    meta.insert(canonical.into(), value.clone());
                    continue;
                }
                Some(previous) if equal(previous, value) => continue,
                _ => {}
            }
        }
        if canonical.is_some() {
            conflicts.push(key);
        }
        unknown.insert(key.clone(), value.clone());
    }
    reasons.extend(
        conflicts
            .into_iter()
            .map(|key| format!("frontmatter 키 충돌(원형은 source_meta_unknown): {key}")),
    );
    reasons.extend(
        blanks
            .into_iter()
            .map(|key| format!("frontmatter 값이 비어 있음: {key}")),
    );
    let kind = [
        kind,
        inferred.map(|(prefix, _)| prefix),
        Some(authority.document_type.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|s| !crate::trim(s).is_empty())
    .ok_or_else(|| format!("type 도출 불가(계약 authority.document_type 비어 있음): {path}"))?
    .to_owned();
    let title = title.map(str::to_owned).or_else(|| {
        inferred
            .map(|(_, title)| title.replace('_', " "))
            .filter(|title| !crate::trim(title).is_empty())
    });
    let mut tags = vec![kind.clone()];
    match meta.get("tags").or_else(|| data.get("tags")) {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            let mut bad = Vec::new();
            for item in items {
                if let Some(tag) = item.as_str() {
                    if !tags.iter().any(|existing| existing == tag) {
                        tags.push(tag.into());
                    }
                } else {
                    bad.push(json(item));
                }
            }
            if !bad.is_empty() {
                reasons.push(format!("tags 원소가 문자열이 아님: {}", bad.join(", ")));
            }
        }
        Some(value) => reasons.push(format!("tags가 리스트가 아님: {}", json(value))),
    };
    Ok(Card {
        kind,
        title,
        description: description.map(str::to_owned),
        resource: path.into(),
        tags,
        generated: Generated {
            by: PRODUCER_ACTOR.into(),
            at: now.into(),
        },
        authority,
        source_meta: meta,
        source_meta_unknown: unknown,
        needs_review: !reasons.is_empty(),
        review_reasons: reasons,
        source_sha256: source_sha256.into(),
        extra: Object::new(),
    })
}
