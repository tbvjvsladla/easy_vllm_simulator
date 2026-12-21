//! Validation of the version 1 path-reference contract.
use crate::{entries, json, nonempty, trim, Object};
use agent_runtime_support::serde_json::{self, Value};
use fancy_regex::Regex;
use std::collections::{HashMap, HashSet};

pub const WIKI_DIRS: [&str; 2] = ["__llm-wiki", "__llm_wiki"];
pub const FILENAME_GROUPS: [&str; 3] = ["prefix", "yymmddhh", "title"];
const REQUIRED: [&str; 13] = [
    "schema_version",
    "project_name",
    "wiki_dir",
    "source_roots",
    "excluded_roots",
    "source_suffixes",
    "authority_rules",
    "fallback",
    "copy_policy",
    "frontmatter_aliases",
    "filename_pattern",
    "layout",
    "search",
];
const SLOTS: [&str; 3] = ["title", "description", "document_type"];
pub const SCRATCH_PARTS: [&str; 4] = ["temp", "tmp", "test", "tests"];
const BLOCKED_PARTS: [&str; 19] = [
    ".git",
    ".wiki-desk",
    ".agents",
    ".claude",
    ".hermes",
    ".codex",
    ".ssh",
    ".aws",
    "__pycache__",
    ".pytest_cache",
    ".cache",
    ".venv",
    "venv",
    "node_modules",
    "secret",
    "secrets",
    "generated",
    "build",
    "dist",
];
const RESERVED_FILES: [&str; 5] = [
    "contract.json",
    "index.md",
    "log.md",
    ".gitignore",
    "receipt.json",
];

pub(crate) fn alias_map(aliases: &Object) -> Result<HashMap<&str, &str>, String> {
    let mut reverse = HashMap::new();
    let mut claim = |name, canonical| {
        if let Some(prev) = reverse
            .insert(name, canonical)
            .filter(|prev| *prev != canonical)
        {
            return Err(format!(
                "frontmatter_aliases 중복 별칭: {name} ({prev}, {canonical})"
            ));
        }
        Ok(())
    };
    for slot in SLOTS {
        claim(slot, slot)?;
    }
    for (canonical, list) in entries(aliases) {
        claim(canonical, canonical)?;
        for name in list.as_array().expect("validated alias list") {
            claim(name.as_str().expect("validated alias"), canonical)?;
        }
    }
    Ok(reverse)
}

fn fail(label: &str, reason: impl std::fmt::Display) -> String {
    format!("계약 {label}: {reason}")
}

fn string<'a>(value: &'a Value, label: &str) -> Result<&'a str, String> {
    value
        .as_str()
        .filter(|_| nonempty(value))
        .ok_or_else(|| fail(label, "비어 있지 않은 문자열 필요"))
}

fn field_json(value: Option<&Value>) -> String {
    value.map_or_else(|| "undefined".into(), json)
}

fn relative<'a>(value: Option<&'a Value>, label: &str) -> Result<&'a str, String> {
    value
        .and_then(Value::as_str)
        .filter(|s| {
            trim(s) == *s
                && !s.contains([':', '\\'])
                && !s.chars().any(|c| matches!(c, '\0'..='\x1f' | '\x7f'))
                && s.split('/').all(|part| !matches!(part, "" | "." | ".."))
        })
        .ok_or_else(|| {
            fail(
                label,
                format!("안전하지 않은 상대경로 {}", field_json(value)),
            )
        })
}

pub fn is_below(path: &str, scope: &str) -> bool {
    path == scope
        || path
            .strip_prefix(scope)
            .is_some_and(|tail| tail.starts_with('/'))
}

pub fn has_blocked_part(path: &str) -> bool {
    path.split('/').any(|part| {
        let part = part.to_lowercase();
        BLOCKED_PARTS.contains(&part.as_str()) || SCRATCH_PARTS.contains(&part.as_str())
    })
}

fn list<'a>(value: &'a Value, label: &str, required: bool) -> Result<&'a [Value], String> {
    let list = value
        .as_array()
        .filter(|a| !required || !a.is_empty())
        .ok_or_else(|| {
            fail(
                label,
                if required {
                    "비어 있지 않은 목록 필요"
                } else {
                    "목록 필요"
                },
            )
        })?;
    for (i, item) in list.iter().enumerate() {
        if !item.is_object()
            && !item.is_array()
            && list[..i].iter().any(|prev| {
                item.as_f64()
                    .zip(prev.as_f64())
                    .map_or_else(|| prev == item, |(a, b)| a == b)
            })
        {
            return Err(fail(label, "중복 항목"));
        }
    }
    Ok(list)
}

fn authority(value: &Value, label: &str, rule: bool) -> Result<(), String> {
    let value = value.as_object().ok_or_else(|| fail(label, "객체 필요"))?;
    if rule {
        relative(value.get("pattern"), &format!("{label}.pattern"))?;
    }
    for field in ["document_type", "role"] {
        string(
            value.get(field).unwrap_or(&Value::Null),
            &format!("{label}.{field}"),
        )?;
    }
    if !value
        .get("authority_rank")
        .and_then(Value::as_f64)
        .is_some_and(|n| n.fract() == 0.0)
    {
        return Err(fail(&format!("{label}.authority_rank"), "정수 필요"));
    }
    Ok(())
}

fn positive(value: &Value, label: &str) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|n| n.is_finite() && *n > 0.0)
        .ok_or_else(|| fail(label, "유한한 양수 필요"))
}

// Use ECMAScript's line terminators and ASCII digit/word classes for the shared contract patterns.
pub(crate) fn compile_pattern(pattern: &str) -> Result<Regex, fancy_regex::Error> {
    let mut output = String::new();
    let mut chars = pattern.chars();
    let mut in_class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('d') if in_class => output.push_str("0-9"),
                Some('w') if in_class => output.push_str("A-Za-z0-9_"),
                Some('d') => output.push_str("[0-9]"),
                Some('D') => output.push_str("[^0-9]"),
                Some('w') => output.push_str("[A-Za-z0-9_]"),
                Some('W') => output.push_str("[^A-Za-z0-9_]"),
                escaped => {
                    output.push('\\');
                    output.extend(escaped);
                }
            },
            '[' => {
                in_class = true;
                output.push(c);
            }
            ']' => {
                in_class = false;
                output.push(c);
            }
            '.' if !in_class => output.push_str("[^\\r\\n\\x{2028}\\x{2029}]"),
            _ => output.push(c),
        }
    }
    Regex::new(&output)
}

/// Decode a UTF-8 contract, retaining unknown extension fields.
pub fn parse_contract(bytes: &[u8]) -> Result<Value, String> {
    validate_contract(
        serde_json::from_str(&String::from_utf8_lossy(bytes)).map_err(|e| e.to_string())?,
    )
}

/// Validate the JSON in place, preserving insertion order and extension fields.
pub fn validate_contract(raw: Value) -> Result<Value, String> {
    let object = raw.as_object().ok_or("계약은 JSON 객체여야 한다")?;
    for key in REQUIRED {
        if !object.contains_key(key) {
            return Err(fail(key, "필수 필드 누락"));
        }
    }
    if raw["schema_version"].as_f64() != Some(1.0) {
        return Err(fail("schema_version", "정수 1만 지원"));
    }
    string(&raw["project_name"], "project_name")?;
    let wiki = raw["wiki_dir"]
        .as_str()
        .filter(|dir| WIKI_DIRS.contains(dir))
        .ok_or_else(|| fail("wiki_dir", format!("{} 중 하나", WIKI_DIRS.join(" | "))))?;
    if raw["copy_policy"] != "path_reference" {
        return Err(fail("copy_policy", "path_reference만 지원"));
    }
    for root in list(&raw["source_roots"], "source_roots", true)? {
        if root == "." {
            continue;
        }
        let rel = relative(Some(root), "source_roots")?;
        if is_below(rel, wiki) || has_blocked_part(rel) {
            return Err(fail(
                "source_roots",
                format!("위키·제어·생성·비밀·scratch 경로는 원문 root가 될 수 없다: {rel}"),
            ));
        }
    }
    for root in list(&raw["excluded_roots"], "excluded_roots", false)? {
        relative(Some(root), "excluded_roots")?;
    }
    let mut suffixes = HashSet::new();
    let suffix_list = list(&raw["source_suffixes"], "source_suffixes", true)?;
    for suffix in suffix_list {
        let suffix = suffix
            .as_str()
            .and_then(|s| s.strip_prefix('.'))
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric()))
            .ok_or_else(|| fail("source_suffixes", "\".md\" 형식 필요"))?;
        suffixes.insert(suffix.to_ascii_lowercase());
    }
    if suffixes.len() != suffix_list.len() {
        return Err(fail("source_suffixes", "대소문자만 다른 중복"));
    }
    let rules = raw["authority_rules"]
        .as_array()
        .ok_or_else(|| fail("authority_rules", "순서 있는 목록 필요"))?;
    for (i, rule) in rules.iter().enumerate() {
        authority(rule, &format!("authority_rules[{i}]"), true)?;
    }
    authority(&raw["fallback"], "fallback", false)?;

    let aliases = raw["frontmatter_aliases"]
        .as_object()
        .ok_or_else(|| fail("frontmatter_aliases", "객체 필요"))?;
    for (key, list) in entries(aliases) {
        if !list
            .as_array()
            .is_some_and(|items| items.iter().all(nonempty))
        {
            return Err(fail(
                &format!("frontmatter_aliases.{key}"),
                "비어 있지 않은 문자열 목록 필요",
            ));
        }
    }
    alias_map(aliases).map_err(|e| fail("frontmatter_aliases", e))?;
    let pattern = string(&raw["filename_pattern"], "filename_pattern")?;
    let regex = compile_pattern(pattern)
        .map_err(|e| fail("filename_pattern", format!("정규식 오류 — {e}")))?;
    let missing: Vec<_> = FILENAME_GROUPS
        .into_iter()
        .filter(|g| !regex.capture_names().flatten().any(|n| n == *g))
        .collect();
    if !missing.is_empty() {
        return Err(fail(
            "filename_pattern",
            format!("named group 필요: {}", missing.join(", ")),
        ));
    }

    let layout = raw["layout"]
        .as_object()
        .ok_or_else(|| fail("layout", "객체 필요"))?;
    let mut dirs = Vec::new();
    for key in ["cards_dir", "cache_dir", "archive_dir"] {
        let dir = relative(layout.get(key), &format!("layout.{key}"))?;
        let head = dir.split('/').next().unwrap();
        if RESERVED_FILES.contains(&head.to_lowercase().as_str()) {
            return Err(fail(
                &format!("layout.{key}"),
                format!("예약 파일명 {head}와 같은 이름"),
            ));
        }
        dirs.push((key, dir, dir.to_lowercase()));
    }
    for (i, (ak, a, lower_a)) in dirs.iter().enumerate() {
        for (bk, b, lower_b) in &dirs[i + 1..] {
            if is_below(lower_a, lower_b) || is_below(lower_b, lower_a) {
                return Err(fail(
                    "layout",
                    format!("{ak}({a})와 {bk}({b})가 겹친다(대소문자 무시)"),
                ));
            }
        }
    }
    let search = &raw["search"];
    if !search.is_object() {
        return Err(fail("search", "객체 필요"));
    }
    for key in ["bm25_k1", "bm25_b", "authority_weight"] {
        positive(&search[key], &format!("search.{key}"))?;
    }
    if search["bm25_b"].as_f64().unwrap() > 1.0 {
        return Err(fail("search.bm25_b", "1 이하 필요"));
    }
    for key in ["span_max_lines", "result_limit", "spans_per_result"] {
        let label = format!("search.{key}");
        if positive(&search[key], &label)?.fract() != 0.0 {
            return Err(fail(&label, "양의 정수 필요"));
        }
    }
    if !search["field_boost"].is_object() {
        return Err(fail("search.field_boost", "객체 필요"));
    }
    for key in ["title", "heading", "meta", "body"] {
        positive(
            &search["field_boost"][key],
            &format!("search.field_boost.{key}"),
        )?;
    }
    Ok(raw)
}
