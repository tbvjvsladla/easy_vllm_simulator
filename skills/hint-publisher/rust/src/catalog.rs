//! Derives `hints/index.json` and the list in `HINTS.md` from the remote tags, and matches them.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use fancy_regex::Regex;
use role_contract::repo_input::RepoInput;

use crate::git::Git;
use crate::payload::FAILED;
use crate::{civil, fail, name, read, read_json, serde_json::json, write, Result, Value};

const INDEX_REL: &str = RepoInput::main_only("hints/index.json").rel;
const HINTS_MD_REL: &str = "HINTS.md";
const CENTRAL_FLAG: &str = "hints/.central_authority";
const BEGIN_PREFIX: &str = "<!-- HINTS:BEGIN derived";
const BEGIN: &str = "<!-- HINTS:BEGIN derived — `hint.sh catalog derive` 가 이 구간만 다시 쓴다(손으로 고치지 마라 · 구간 밖은 사람이 쓰는 서사다) -->";
const END: &str = "<!-- HINTS:END -->";
const UNRECEIVED: &str = "미수령";
const NO_VALUE: &str = "—";
const ABSENT_LOCAL: &str = "absent-local";
const NOT_ANNOTATED: &str = "not-annotated";

static COMMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("constant"));

fn strip_comments(text: &str) -> String {
    COMMENT.replace_all(text, "").into_owned()
}

/// First paragraph of a tag message (current names).
fn paragraph_brief(body: &str) -> String {
    strip_comments(body)
        .trim()
        .lines()
        .map(str::trim)
        .take_while(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// First prose line of a tag message (legacy names).
fn line_brief(body: &str) -> String {
    let skipped = [
        "<!--", ">", "#", "|", "-", "*", "```", "object ", "type ", "tag ",
    ];
    let text = strip_comments(body);
    let found = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !skipped.iter().any(|p| l.starts_with(p)));
    found.unwrap_or("").to_owned()
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn shown(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// `(bench_mode, bench_mode_source)` of a `PAYLOAD.json`.
fn bench_mode(doc: &Value) -> (String, String) {
    if !doc.is_object() {
        return (
            "미기재".into(),
            "absent(PAYLOAD.json 을 읽지 못함 — 페이로드가 없는 태그)".into(),
        );
    }
    let config = &doc["measurement_config"];
    if !config.is_object() {
        return (
            "미기재".into(),
            "absent(PAYLOAD.measurement_config 없음 — 측정 구성 기재 신설 전 페이로드)".into(),
        );
    }
    let reason = &config["downgrade_reason"];
    let cell = match config["bench_mode"].as_str() {
        Some("full") => "full".to_owned(),
        Some("lite") if truthy(reason) => format!("lite(강등·{})", shown(reason)),
        Some("lite") if config["bench_mode_kind"] == "declared-lite" => "lite(선언)".to_owned(),
        Some("lite") => "lite".to_owned(),
        _ => "미확정".to_owned(),
    };
    let source = &config["source"];
    let source = if truthy(source) {
        shown(source)
    } else {
        "출처 미표시".to_owned()
    };
    (
        cell,
        format!("payload(PAYLOAD.measurement_config · {source})"),
    )
}

/// `(verdict, verdict_source)` of a `PAYLOAD.json`.
fn verdict(doc: &Value) -> (String, String) {
    if !doc.is_object() {
        return (NO_VALUE.into(), "absent(PAYLOAD.json 을 읽지 못함)".into());
    }
    let measurement = &doc["measurement"];
    let value = measurement["verdict"].as_str();
    let grade = &doc["cell_grade"];
    let lite = match grade.as_str() {
        Some("lite") => true,
        Some("full") => false,
        _ => {
            let config = &doc["measurement_config"];
            measurement["benchmark_mode"] == "lite"
                && config["bench_mode_kind"] != "downgraded-lite"
                && !truthy(&config["downgrade_reason"])
        }
    };
    if lite {
        let origin = if truthy(grade) {
            "PAYLOAD.cell_grade"
        } else {
            "measurement.benchmark_mode/measurement_config(옛 페이로드 · 술어 파생)"
        };
        let machine = value.filter(|v| !v.is_empty()).unwrap_or(NO_VALUE);
        return (
            "lite(기동 가능)".into(),
            format!("payload({origin} = lite · 기계 판정 measurement.verdict = {machine})"),
        );
    }
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return (
            NO_VALUE.into(),
            "absent(PAYLOAD.measurement.verdict 없음 — 판정 기록 전 페이로드)".into(),
        );
    };
    let origin = [&measurement["sources"]["verdict"], &measurement["source"]]
        .into_iter()
        .find(|v| truthy(v))
        .map_or_else(|| "출처 미표시".to_owned(), shown);
    let cell = if ["PASS", "REFUTE", "OBSERVATION-ONLY", FAILED].contains(&value) {
        value.to_owned()
    } else {
        format!("{value}(어휘 밖)")
    };
    (
        cell,
        format!("payload(PAYLOAD.measurement.verdict · {origin})"),
    )
}

fn iso(epoch: i64) -> String {
    let (y, mo, d, h, mi, s) = civil(epoch);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}")
}

#[derive(Default)]
struct Notes {
    absent: Vec<String>,
    not_annotated: Vec<String>,
}

/// One index row from the advertised object and peeled commit of a tag.
fn row(
    git: &Git<'_>,
    tag: &str,
    object: &str,
    peeled: Option<&str>,
    notes: &mut Notes,
) -> Result<Value> {
    let grammar = name::grammar(tag);
    let parts: Vec<&str> = tag.split('/').collect();
    let part = |i: usize| match (grammar, parts.len()) {
        (_, 5) => json!(parts[i]),
        ("legacy-4seg", _) => parts.get(i).map_or(Value::Null, |p| json!(p)),
        _ => Value::Null,
    };
    let current = matches!(grammar, "v7" | "v6");
    let mut row = json!({
        "tag": tag, "grammar": grammar, "vllm": part(1), "model": part(2), "arch": part(3), "recipe": part(4),
        "published": true, "source": "remote-derived",
    });
    if current {
        row["base_model"] = Value::Null;
    }
    if git.try_out(&["cat-file", "-e", object]).is_none() {
        notes.absent.push(tag.to_owned());
        let unread = "absent-local(로컬 태그 오브젝트 부재 — 조회한 원격에서 fetch 전 · 합성 ✗)";
        for (key, value) in [
            ("brief", json!(NO_VALUE)),
            ("anchor", json!(peeled.unwrap_or(object))),
            ("object", json!(ABSENT_LOCAL)),
            ("missing", Value::Null),
            ("bench_mode", json!(UNRECEIVED)),
            ("bench_mode_source", json!(unread)),
            ("verdict", json!(UNRECEIVED)),
            (
                "verdict_source",
                json!("absent-local(로컬 태그 오브젝트 부재 · 합성 ✗)"),
            ),
            ("tagged_utc", Value::Null),
        ] {
            row[key] = value;
        }
        return Ok(row);
    }
    if git.out(&["cat-file", "-t", object])? == "tag" {
        let raw = git.out(&["cat-file", "tag", object])?;
        let (head, body) = raw.split_once("\n\n").unwrap_or((&raw, ""));
        let tagged: Option<i64> = head
            .lines()
            .find(|l| l.starts_with("tagger "))
            .and_then(|l| l.rsplit(' ').nth(1)?.parse().ok());
        row["brief"] = json!(if current {
            paragraph_brief(body)
        } else {
            line_brief(body)
        });
        row["anchor"] = match peeled {
            Some(peeled) => json!(peeled),
            None => json!(git.out(&["rev-parse", &format!("{object}^{{}}")])?),
        };
        row["object"] = json!(object);
        row["tagged_utc"] = json!(tagged.map(|t| format!("{}Z", iso(t))));
    } else {
        notes.not_annotated.push(tag.to_owned());
        row["brief"] = json!(NO_VALUE);
        row["anchor"] = json!(object);
        row["object"] = json!(NOT_ANNOTATED);
        row["tagged_utc"] = Value::Null;
    }
    let doc: Value = git
        .try_out(&["cat-file", "-p", &format!("{object}^{{}}:PAYLOAD.json")])
        .and_then(|t| crate::serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let (mode, mode_source) = bench_mode(&doc);
    let (result, result_source) = verdict(&doc);
    row["bench_mode"] = json!(mode);
    row["bench_mode_source"] = json!(mode_source);
    row["verdict"] = json!(result);
    row["verdict_source"] = json!(result_source);
    row["missing"] = doc["missing"].as_array().map_or(Value::Null, |list| {
        let mut words: Vec<&str> = list.iter().filter_map(Value::as_str).collect();
        words.sort_unstable();
        json!(words)
    });
    if current {
        let base = doc["identity"]["base_model"]
            .as_str()
            .filter(|s| !s.trim().is_empty());
        row["base_model"] = json!(base);
    }
    Ok(row)
}

fn cell_text(value: &str) -> String {
    let text = strip_comments(&value.replace('|', "\\|").replace(['\n', '\r'], " "));
    let text = text.replace("<!--", "&lt;!--").replace("-->", "--&gt;");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn field(row: &Value, key: &str) -> String {
    row[key].as_str().map_or_else(String::new, cell_text)
}

/// The generated block of `HINTS.md`: models newest first, tags newest first.
fn block(rows: &[Value], remote: &str, generated: &str) -> String {
    let mut groups: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for row in rows {
        let model = row["model"]
            .as_str()
            .filter(|m| !m.is_empty())
            .unwrap_or("(모델 미상)");
        groups.entry(model).or_default().push(row);
    }
    let time = |row: &Value| row["tagged_utc"].as_str().unwrap_or("").to_owned();
    let mut groups: Vec<(&str, Vec<&Value>)> = groups.into_iter().collect();
    for (_, rows) in &mut groups {
        rows.sort_by_key(|r| (std::cmp::Reverse(time(r)), r["tag"].as_str()));
    }
    groups.sort_by_cached_key(|(_, rows)| std::cmp::Reverse(rows.iter().map(|r| time(r)).max()));
    let mut extra = String::new();
    for (object, label) in [
        (ABSENT_LOCAL, "로컬 오브젝트 부재(미수령)"),
        (NOT_ANNOTATED, "annotation 없는 태그"),
    ] {
        let count = rows.iter().filter(|r| r["object"] == object).count();
        if count > 0 {
            extra += &format!(" · {label} {count}건");
        }
    }
    let mut out = format!(
        "> 원격 `{}` 의 발행 태그 **{}건** · 모델 {}종에서 파생 · 생성 `{generated}` KST{extra}.\n\n",
        cell_text(remote),
        rows.len(),
        groups.len()
    );
    for (model, rows) in groups {
        out += &format!("### `{}` ({})\n\n| 태그 | arch | vLLM | 판정 | bench_mode | 결손 |\n|---|---|---|---|---|---|\n", cell_text(model), rows.len());
        for row in rows {
            let result = match row["verdict"].as_str() {
                None | Some("" | NO_VALUE) => "미기재(구판)".to_owned(),
                Some(v) => cell_text(v),
            };
            let missing = match row["missing"].as_array() {
                None if row["object"] == ABSENT_LOCAL => UNRECEIVED.to_owned(),
                None => "미선언".to_owned(),
                Some(list) if list.is_empty() => NO_VALUE.to_owned(),
                Some(list) => cell_text(
                    &list
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" · "),
                ),
            };
            out += &format!(
                "| `{}` | {} | {} | {result} | {} | {missing} |\n",
                field(row, "tag"),
                field(row, "arch"),
                field(row, "vllm"),
                field(row, "bench_mode")
            );
        }
        out.push('\n');
    }
    out
}

/// Replaces what is between the single marker pair.
fn splice(text: &str, block: &str) -> Result<String> {
    let (mut begins, mut ends, mut at) = (Vec::new(), Vec::new(), 0);
    for line in text.split_inclusive('\n') {
        if line.starts_with(BEGIN_PREFIX) {
            begins.push(at + line.len());
        } else if line.trim_end() == END {
            ends.push(at);
        }
        at += line.len();
    }
    match (&begins[..], &ends[..]) {
        ([begin], [end]) if begin <= end => Ok(format!("{}{block}{}", &text[..*begin], &text[*end..])),
        _ => fail("HINTS.md 에는 `<!-- HINTS:BEGIN derived` 줄과 `<!-- HINTS:END -->` 줄이 순서대로 하나씩 있어야 합니다."),
    }
}

/// Writes the index and the list from the tags of `remote`.
///
/// # Errors
/// When this checkout does not own the catalog, the remote cannot be queried or has no hint tag.
pub fn derive(repo: &Path, remote: &str, generated_kst: Option<&str>) -> Result<()> {
    if !repo.join(CENTRAL_FLAG).is_file() {
        return fail(format!(
            "`{CENTRAL_FLAG}` 가 없습니다. 목록은 원격을 관리하는 메인 저장소만 갱신합니다."
        ));
    }
    let generated = match generated_kst {
        Some(time) => {
            let shape: String = time
                .chars()
                .map(|c| if c.is_ascii_digit() { '0' } else { c })
                .collect();
            if shape != "0000-00-00T00:00:00" {
                return fail(format!(
                    "--generated-kst 는 YYYY-MM-DDTHH:MM:SS 형식입니다: {time}"
                ));
            }
            time.to_owned()
        }
        None => iso(crate::now() + 9 * 3600),
    };
    let git = Git::authenticated(repo, repo, remote);
    let mut tags: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
    for (object, reference) in git.ls_remote(remote, "refs/tags/hint/*")? {
        let Some(tag) = reference.strip_prefix("refs/tags/") else {
            continue;
        };
        match tag.strip_suffix("^{}") {
            Some(base) => tags.entry(base.to_owned()).or_default().1 = Some(object),
            None => tags.entry(tag.to_owned()).or_default().0 = Some(object),
        }
    }
    if tags.is_empty() {
        return fail(format!(
            "원격 {remote} 에 hint 태그가 없습니다. 빈 목록은 쓰지 않습니다."
        ));
    }
    let mut notes = Notes::default();
    let mut rows = Vec::new();
    for (tag, (object, peeled)) in &tags {
        let Some(object) = object else {
            return fail(format!("원격 광고에 태그 오브젝트가 없습니다: {tag}"));
        };
        rows.push(row(&git, tag, object, peeled.as_deref(), &mut notes)?);
    }
    let named = remote
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    let remote_label = if named {
        remote
    } else {
        "<경로·URL 원격 — 배포 파일에 적지 않는다>"
    };
    let index = json!({
        "_note": "원격의 hint 태그에서 만든 목록이다. 손으로 고치지 않는다(다음 derive 에서 사라진다). object 가 absent-local 인 행은 태그를 받지 않아 읽지 못한 것이고 not-annotated 는 주석 없는 태그다.",
        "schema": 5, "source": "remote-derived", "remote": remote_label, "generated_kst": generated,
        "count": rows.len(), "hints": rows,
    });
    let markdown = repo.join(HINTS_MD_REL);
    let base = if markdown.exists() {
        read(&markdown)?
    } else {
        format!("# hint 태그 카탈로그\n\n{BEGIN}\n{END}\n")
    };
    let text = splice(&base, &block(&rows, remote_label, &generated))?;
    write(&repo.join(INDEX_REL), crate::json_text(&index))?;
    write(&markdown, text)?;
    println!("목록을 갱신했습니다: 태그 {}개", tags.len());
    if !notes.absent.is_empty() {
        println!(
            "받지 않은 태그 {}개는 \"받지 않음\" 행으로 적었습니다. 받는 명령: git fetch {remote} 'refs/tags/hint/*:refs/tags/hint/*'",
            notes.absent.len()
        );
    }
    if !notes.not_annotated.is_empty() {
        println!(
            "주석 없는 태그 {}개는 not-annotated 행으로 적었습니다.",
            notes.not_annotated.len()
        );
    }
    Ok(())
}

/// Lower-case letters and digits of the last path part.
fn slug(text: &str) -> String {
    let last = text
        .trim()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    last.to_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

/// Sort key of a version; unreadable versions come first.
fn version_key(version: &str) -> (Vec<i64>, String) {
    static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^v?(\d+)\.(\d+)\.(\d+)(?:\.(\d+))?(?:\.?(dev|a|b|rc|post)(\d+))?(?:\.post(\d+))?(?:-g([0-9a-f]{12})|\+g([0-9a-f]+))?$")
            .expect("constant")
    });
    let Some(found) = SHAPE.captures(version).ok().flatten() else {
        return (vec![-1; 7], version.to_owned());
    };
    let number = |i: usize, default: i64| {
        found
            .get(i)
            .and_then(|g| g.as_str().parse().ok())
            .unwrap_or(default)
    };
    let stage = match found.get(5).map(|g| g.as_str()) {
        Some("dev") => 0,
        Some("a") => 1,
        Some("b") => 2,
        Some("rc") => 3,
        Some("post") => 5,
        _ => 4,
    };
    let after = i64::from(found.get(8).is_some() || found.get(9).is_some());
    let key = vec![
        number(1, 0),
        number(2, 0),
        number(3, 0),
        number(4, 0),
        stage,
        number(6, 0),
        number(7, -1),
        after,
    ];
    (key, version.to_owned())
}

fn arch_match(arch: &str, query: Option<&str>) -> (&'static str, i64) {
    let Some(query) = query
        .map(|q| q.trim().to_lowercase())
        .filter(|q| !q.is_empty())
    else {
        return ("unspecified", 0);
    };
    let arch = arch.to_lowercase();
    let hardware = |a: &str| {
        let head = a.split('-').next().unwrap_or("");
        match head.rsplit_once('x') {
            Some((name, count))
                if !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()) =>
            {
                name.to_owned()
            }
            _ => head.to_owned(),
        }
    };
    if arch == query {
        ("exact", 3)
    } else if arch.starts_with(&format!("{query}-")) {
        ("prefix", 2)
    } else if !hardware(&arch).is_empty() && hardware(&arch) == hardware(&query) {
        ("hw", 1)
    } else {
        ("none", 0)
    }
}

/// A receiver's question.
pub struct Query<'a> {
    pub vllm: &'a str,
    pub model: &'a str,
    pub arch: Option<&'a str>,
    pub include_other: bool,
}

/// Index rows ordered by relation, vLLM match, arch match and version, and the number of rows in the index.
///
/// # Errors
/// When the query is empty or the index cannot be read.
pub fn find(repo: &Path, query: &Query<'_>) -> Result<(Vec<Value>, usize)> {
    let wanted = slug(query.model);
    if query.vllm.trim().is_empty() || wanted.is_empty() {
        return fail("match 에는 --vllm 과 --model 이 필요합니다.");
    }
    let index = read_json(&repo.join(INDEX_REL))?;
    let Some(entries) = index["hints"].as_array() else {
        return fail(format!("{INDEX_REL} 에 hints 목록이 없습니다."));
    };
    let text = |e: &Value, k: &str| e[k].as_str().unwrap_or("").to_owned();
    let mut bases: Vec<String> = entries
        .iter()
        .filter(|e| slug(&text(e, "model")) == wanted)
        .filter_map(|e| e["base_model"].as_str().map(str::to_owned))
        .collect();
    bases.sort();
    bases.dedup();
    let base_slugs: Vec<String> = bases.iter().map(|b| slug(b)).collect();
    let version = |v: &str| {
        let v = v.trim();
        v.strip_prefix(['v', 'V'])
            .filter(|r| r.starts_with(|c: char| c.is_ascii_digit()))
            .unwrap_or(v)
            .to_owned()
    };
    let mut found = Vec::new();
    for entry in entries.iter().filter(|e| e["tag"].is_string()) {
        let model = slug(&text(entry, "model"));
        let base = text(entry, "base_model");
        let (relation, rank, basis) = if !model.is_empty() && model == wanted {
            (
                "same-slug",
                3,
                json!(format!("slug≡{}", text(entry, "model"))),
            )
        } else if !base.is_empty() && slug(&base) == wanted {
            ("derived-from-query", 2, json!(format!("base_model={base}")))
        } else if !model.is_empty() && base_slugs.contains(&model) {
            (
                "base-of-query",
                2,
                json!(format!("질의 모델의 base_model={}", bases.join(" · "))),
            )
        } else if !base.is_empty() && base_slugs.contains(&slug(&base)) {
            ("shared-base", 1, json!(format!("base_model={base}")))
        } else if query.include_other {
            ("other-model", 0, Value::Null)
        } else {
            continue;
        };
        let same_version = version(&text(entry, "vllm")) == version(query.vllm);
        let (arch, arch_rank) = arch_match(&text(entry, "arch"), query.arch);
        let mut row = entry.clone();
        row["relation"] = json!(relation);
        row["relation_basis"] = basis;
        row["vllm_match"] = json!(same_version);
        row["arch_match"] = json!(arch);
        let key = (
            -rank,
            !same_version,
            -arch_rank,
            version_key(&text(entry, "vllm")),
            text(entry, "tag"),
        );
        found.push((key, row));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok((
        found.into_iter().map(|(_, row)| row).collect(),
        entries.len(),
    ))
}

/// Lines for a person, with what to re-check for each tag.
pub fn format_match(rows: &[Value], total: usize, query: &Query<'_>) -> String {
    let mut lines = Vec::new();
    for row in rows {
        let relation = field(row, "relation");
        let same_version = row["vllm_match"] == true;
        let arch = field(row, "arch_match");
        let arch_ok = arch == "exact" || arch == "unspecified";
        let mut guide = Vec::new();
        if relation == "same-slug" && same_version && arch_ok {
            guide.push(if arch == "exact" {
                "정확 일치 — 그래도 네 스모크로 재검증".to_owned()
            } else {
                "모델·vLLM 일치(arch 미지정) — arch 를 대조하고 네 스모크로 재검증".to_owned()
            });
        } else {
            if relation == "other-model" {
                guide.push("다른 모델→서빙전략 독립(참고만)".to_owned());
            } else if relation != "same-slug" {
                guide.push(format!(
                    "관계 모델({relation}: {})→서빙전략은 다시 세운다",
                    field(row, "relation_basis")
                ));
            }
            if !same_version {
                guide.push("다른 vLLM→릴리스 노트 재확인(carry-forward ✗)".to_owned());
            }
            if !arch_ok {
                guide.push(
                    "다른 arch→빌드트랙·벽지도 이식 가능 · KV/gmu/TORCH_CUDA_ARCH 재도출"
                        .to_owned(),
                );
            }
        }
        match row["object"].as_str() {
            Some(ABSENT_LOCAL) => guide.push(
                "카탈로그 저장소에 오브젝트 미수령(brief 없음) — 원격에서 받아 읽는다".to_owned(),
            ),
            Some(NOT_ANNOTATED) => guide.push(
                "annotation 없는 태그(brief 없음 · 발행 경로 밖) — 트리를 받아 직접 확인한다"
                    .to_owned(),
            ),
            _ => {}
        }
        lines.push(format!(
            "[{relation}] {}  ({})  ·  {}",
            field(row, "tag"),
            field(row, "grammar"),
            guide.join(" · ")
        ));
    }
    let hidden = if query.include_other {
        0
    } else {
        total - rows.len()
    };
    if rows.iter().all(|r| r["relation"] == "other-model") {
        let more = if hidden == 0 {
            String::new()
        } else {
            format!(" · 다른 모델 {hidden}건은 --include-other 로.")
        };
        lines.push(format!(
            "같은 모델(정규화 슬러그 · base_model) 태그 없음: {}{more}",
            query.model
        ));
    } else if hidden != 0 {
        lines.push(format!("(관계없는 모델 {hidden}건 숨김 — --include-other)"));
    }
    lines.join("\n")
}
