//! Local wiki shelf. A shelf handle owns its kernel lock for the lifetime of the handle.
mod files;
mod requests;
mod sources;
mod transaction;

use crate::contract::{is_below, parse_contract, WIKI_DIRS};
use crate::frontmatter::{body_text, emit_yaml, locate, split_frontmatter, Located};
use crate::okf::{build_card, check_concept, parse_card, render_card, Authority, Card, CheckIssue};
use agent_runtime_support::serde_json::{self, json, Value};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::Path;
use std::process::{Command, Stdio};
use transaction::{Plan, Write};

pub(crate) use files::safe as safe_relative;
pub use requests::RETENTION_DAYS;
pub(crate) use requests::{check_id, check_owner, payload_sha, INTAKE_MANIFEST};
pub use sources::{mirror_root, owner_of, DEFAULT_MIRROR_ROOT, MAIN_OWNER};
pub use transaction::Recovery;

pub type Result<T> = std::result::Result<T, String>;

const CONTRACT_FILE: &str = "contract.json";
const GITIGNORE_FILE: &str = ".gitignore";
const INDEX_FILE: &str = "index.md";
const LOG_FILE: &str = "log.md";
const RECEIPT_FILE: &str = "receipt.json";
const INDEX_CACHE_FILE: &str = "index.json";
const LOCK_FILE: &str = ".lock";
const JOURNAL_DIR: &str = ".journal";
const CARD_SUFFIX: &str = ".card.md";
const LOG_HEADER: &str = "# 위키 변경 이력\n";
const VERIFIED: &str = "verified";
pub const LOCK_WAIT_SECONDS: u64 = 120;

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn utf16_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn sort_paths(paths: &mut [String]) {
    paths.sort_by(|a, b| utf16_cmp(a, b));
}

fn depth(path: &str) -> usize {
    path.bytes().filter(|b| *b == b'/').count()
}

fn parse_json(bytes: &[u8], rel: &str) -> Result<Value> {
    serde_json::from_str(&String::from_utf8_lossy(bytes))
        .map_err(|e| format!("JSON 형식 오류({rel}): {e}"))
}

fn record_bytes(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut writer = serde_json::Serializer::with_formatter(
        &mut bytes,
        serde_json::ser::PrettyFormatter::with_indent(b" "),
    );
    value.serialize(&mut writer).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockMode {
    Shared,
    Exclusive,
}

fn lock(file: &File, mode: LockMode) -> Result<()> {
    // flock(1) locks the open file description inherited on fd 0. The shelf
    // keeps its own descriptor referring to it after the subprocess exits.
    let flag = match mode {
        LockMode::Shared => "-s",
        LockMode::Exclusive => "-x",
    };
    let descriptor = file.try_clone().map_err(|e| e.to_string())?;
    let status = Command::new("flock")
        .args([flag, "-w", &LOCK_WAIT_SECONDS.to_string(), "0"])
        .stdin(Stdio::from(descriptor))
        .status()
        .map_err(|e| format!("flock(1) 실행 실패: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("위키 잠금을 얻지 못했다: flock {status}"))
    }
}

fn discover(files: &files::Files) -> Result<(&'static str, Value)> {
    let mut found = Vec::new();
    for dir in WIKI_DIRS {
        if files.exists(&format!("{dir}/{CONTRACT_FILE}"))? {
            found.push(dir);
        }
    }
    let [wiki] = found.as_slice() else {
        let hint = if found.is_empty() {
            " — 새 clone이면 서고가 없다: references/installation.md 「새 clone의 메인 서고」 절차로 재구축한다"
        } else {
            ""
        };
        return Err(format!(
            "계약 파일은 정확히 하나여야 한다({}): 발견 {}개{hint}",
            WIKI_DIRS.join(", "),
            found.len()
        ));
    };
    let contract = parse_contract(&files.read(&format!("{wiki}/{CONTRACT_FILE}"))?)?;
    if contract["wiki_dir"] != *wiki {
        return Err(format!(
            "계약 wiki_dir: 폴더명 {wiki}와 다름: {}",
            contract["wiki_dir"].as_str().unwrap()
        ));
    }
    Ok((wiki, contract))
}

pub(crate) fn gateway_contract(root: &Path) -> Result<(std::path::PathBuf, String)> {
    let files = files::Files(files::root(root)?);
    let (wiki, contract) = discover(&files)?;
    Ok((
        files.resolve(&format!("{wiki}/{LOCK_FILE}"))?,
        mirror_root(&contract).to_owned(),
    ))
}

pub(crate) fn gateway_mirror(root: &Path, mirror: &str, node: &str) -> Result<std::path::PathBuf> {
    files::Files(root.into()).resolve(&format!("{mirror}/{node}"))
}

pub struct Shelf {
    fs: files::Files,
    wiki: &'static str,
    contract: Value,
    authority: sources::AuthorityRules,
    _lock: File,
    mode: LockMode,
    recovery: Option<Recovery>,
}

#[derive(Debug)]
pub struct Source {
    pub text: String,
    pub sha256: String,
    pub decode_error: Option<&'static str>,
}

#[derive(Debug)]
pub struct CardFiles {
    pub sources: Vec<String>,
    pub unrecognized: Vec<String>,
}

impl Shelf {
    pub fn open(root: impl AsRef<Path>, mut mode: LockMode) -> Result<Self> {
        let fs = files::Files(files::root(root.as_ref())?);
        let (wiki, _) = discover(&fs)?;
        let lock_path = fs.resolve(&format!("{wiki}/{LOCK_FILE}"))?;
        let mut handle = files::lock_file(&lock_path)?;
        lock(&handle, mode)?;
        if mode == LockMode::Shared && fs.exists(&transaction::journal_path(wiki))? {
            // Drop the shared descriptor before competing for exclusive access.
            drop(handle);
            handle = files::lock_file(&lock_path)?;
            mode = LockMode::Exclusive;
            lock(&handle, mode)?;
        }
        let (locked_wiki, contract) = discover(&fs)?;
        if wiki != locked_wiki {
            return Err("잠금 대기 중에 위키 폴더가 바뀌었다".into());
        }
        let recovery = if mode == LockMode::Exclusive {
            transaction::recover(&fs, wiki)?
        } else {
            None
        };
        let authority = sources::AuthorityRules::new(&contract)?;
        Ok(Self {
            fs,
            wiki,
            contract,
            authority,
            _lock: handle,
            mode,
            recovery,
        })
    }

    pub fn wiki_dir(&self) -> &str {
        self.wiki
    }

    pub fn contract(&self) -> &Value {
        &self.contract
    }

    pub fn recovery(&self) -> Option<&Recovery> {
        self.recovery.as_ref()
    }

    pub fn sources(&self) -> Result<Vec<String>> {
        sources::list(&self.fs, &self.contract)
    }

    pub fn authority_for(&self, source: &str) -> Result<&Authority> {
        self.authority.classify(source)
    }

    pub fn read_source(&self, source: &str) -> Result<Source> {
        files::safe(source)?;
        if !self.sources()?.iter().any(|rel| rel == source) {
            return Err(format!("원문 범위 밖 경로: {source}"));
        }
        self.read_listed_source(source)
    }

    pub(crate) fn read_listed_source(&self, source: &str) -> Result<Source> {
        source_data(&self.fs, source)
    }

    pub(crate) fn parsed_card(&self, source: &str) -> Result<Option<Result<Card>>> {
        Ok(self
            .read_card(source)?
            .map(|text| parse_card(&text, &self.card_path(source, false))))
    }

    pub fn status(&self) -> Result<Value> {
        Ok(json!({
            "wiki_dir": self.wiki, "project_name": self.contract["project_name"],
            "sources": self.sources()?.len(), "cards": self.card_files(false)?.sources.len(),
            "archived": self.card_files(true)?.sources.len(), "index_cache": self.fs.exists(&self.cache_path())?,
        }))
    }

    pub fn check(&self) -> Result<Value> {
        let mut markdown = Vec::new();
        let skip = [
            layout(&self.contract, "cache_dir"),
            requests::LEDGER_DIR,
            JOURNAL_DIR,
        ];
        self.fs.list(self.wiki, &skip, &mut |rel| {
            if rel.ends_with(".md") {
                markdown.push(rel);
            }
            Ok(())
        })?;
        sort_paths(&mut markdown);
        let mut issues = Vec::new();
        for rel in markdown {
            let path = self.in_wiki(&rel);
            let text = self.fs.text(&path)?;
            issues.extend(
                check_concept(&text, &rel)
                    .into_iter()
                    .map(|issue| CheckIssue {
                        path: path.clone(),
                        ..issue
                    }),
            );
        }
        let sources = self.sources()?;
        let CardFiles {
            sources: card_sources,
            unrecognized,
        } = self.card_files(false)?;
        for path in unrecognized {
            issues.push(CheckIssue {
                code: "card.unrecognized",
                path,
                detail: format!("카드 이름 규칙(*{CARD_SUFFIX}) 밖 파일"),
            });
        }
        let card_set: HashSet<_> = card_sources.iter().collect();
        let mut needs_review = 0;
        for source in &sources {
            let issue = |code, detail| CheckIssue {
                code,
                path: source.clone(),
                detail,
            };
            if !card_set.contains(source) {
                issues.push(issue("card.missing", "원문은 있으나 카드 없음".into()));
                continue;
            }
            let text = self.fs.text(&self.card_path(source, false))?;
            match parse_card(&text, &self.card_path(source, false)) {
                Ok(card) => {
                    needs_review += usize::from(card.needs_review);
                    if card.source_sha256 != self.read_listed_source(source)?.sha256 {
                        issues.push(issue("card.stale", "원문 해시가 카드와 다름".into()));
                    }
                }
                Err(error) => issues.push(issue("card.invalid", error)),
            }
        }
        let source_set: HashSet<_> = sources.iter().collect();
        for path in &card_sources {
            if !source_set.contains(path) {
                issues.push(CheckIssue {
                    code: "card.orphan",
                    path: path.clone(),
                    detail: "카드는 있으나 원문 없음".into(),
                });
            }
        }
        Ok(json!({
            "ok": issues.is_empty(), "issues": issues,
            "counts": { "sources": sources.len(), "cards": card_sources.len(), "archived": self.card_files(true)?.sources.len(), "needs_review": needs_review },
        }))
    }

    pub fn card_files(&self, archived: bool) -> Result<CardFiles> {
        let dir = self.in_wiki(layout(
            &self.contract,
            if archived { "archive_dir" } else { "cards_dir" },
        ));
        let mut paths = Vec::new();
        self.fs.list(&dir, &[], &mut |rel| {
            paths.push(rel);
            Ok(())
        })?;
        sort_paths(&mut paths);
        let mut result = CardFiles {
            sources: Vec::new(),
            unrecognized: Vec::new(),
        };
        for path in paths {
            if let Some(source) = path.strip_suffix(CARD_SUFFIX) {
                result.sources.push(source.to_owned());
            } else {
                result.unrecognized.push(format!("{dir}/{path}"));
            }
        }
        Ok(result)
    }

    pub fn read_card(&self, source: &str) -> Result<Option<String>> {
        files::safe(source)?;
        let rel = self.card_path(source, false);
        self.fs
            .exists(&rel)?
            .then(|| self.fs.text(&rel))
            .transpose()
    }

    /// The ranker owns the cache payload. The shelf owns its location and replacement.
    pub fn read_cache(&self) -> Result<Option<Vec<u8>>> {
        let rel = self.cache_path();
        self.fs
            .exists(&rel)?
            .then(|| self.fs.read(&rel))
            .transpose()
    }

    pub fn replace_cache(&self, bytes: &[u8]) -> Result<()> {
        let target = self.fs.resolve(&self.cache_path())?;
        files::make_parents(target.parent().unwrap())?;
        files::atomic_write(&target, bytes, files::FILE_MODE)
    }

    pub fn mirror_payload_sha(&self, owner: &str) -> Result<String> {
        requests::mirror_payload(&self.fs, mirror_root(&self.contract), owner)
    }

    fn in_wiki(&self, path: &str) -> String {
        format!("{}/{path}", self.wiki)
    }

    fn card_path(&self, source: &str, archived: bool) -> String {
        let dir = if archived { "archive_dir" } else { "cards_dir" };
        self.in_wiki(&format!(
            "{}/{source}{CARD_SUFFIX}",
            layout(&self.contract, dir)
        ))
    }

    fn cache_path(&self) -> String {
        self.in_wiki(&format!(
            "{}/{INDEX_CACHE_FILE}",
            layout(&self.contract, "cache_dir")
        ))
    }

    fn require_exclusive(&self, apply: bool) -> Result<()> {
        if apply && self.mode != LockMode::Exclusive {
            return Err("위키 적용은 배타 잠금 아래에서만 한다".into());
        }
        Ok(())
    }
}

fn layout<'a>(contract: &'a Value, field: &str) -> &'a str {
    contract["layout"][field].as_str().unwrap()
}

fn source_data(files: &files::Files, rel: &str) -> Result<Source> {
    let bytes = files.read(rel)?;
    let text = String::from_utf8_lossy(&bytes);
    let decode_error = matches!(text, std::borrow::Cow::Owned(_))
        .then_some("원문이 UTF-8이 아님(손실 디코딩으로 색인)");
    Ok(Source {
        text: text.into_owned(),
        sha256: digest(&bytes),
        decode_error,
    })
}

type Receipt = HashMap<String, String>;
type OwnershipOverrides = HashMap<String, Option<String>>;

fn receipt_bytes(files: Receipt) -> Result<Vec<u8>> {
    let mut sorted: Vec<_> = files.into_iter().collect();
    sorted.sort_by(|a, b| utf16_cmp(&a.0, &b.0));
    let files: serde_json::Map<_, _> = sorted
        .into_iter()
        .map(|(k, v)| (k, Value::String(v)))
        .collect();
    record_bytes(&json!({ "files": files }))
}

fn commit(
    fs: &files::Files,
    wiki: &str,
    mut writes: Vec<Write>,
    mut receipt: Receipt,
    overrides: OwnershipOverrides,
) -> Result<()> {
    for write in &writes {
        if let Some(data) = &write.data {
            receipt.insert(write.rel.clone(), digest(data));
        } else {
            receipt.remove(&write.rel);
        }
    }
    for (path, owner) in overrides {
        if let Some(owner) = owner {
            receipt.insert(path, owner);
        } else {
            receipt.remove(&path);
        }
    }
    writes.push(Write::put(
        format!("{wiki}/{RECEIPT_FILE}"),
        receipt_bytes(receipt)?,
    ));
    Plan::new(fs, wiki, writes)?.apply(true)
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Initialization {
    pub applied: bool,
    pub wiki_dir: String,
    pub writes: Vec<String>,
}

/// Prepare an empty shelf using the exact contract bytes supplied by the caller.
pub fn initialize(
    root: impl AsRef<Path>,
    contract_bytes: &[u8],
    apply: bool,
    now: &str,
) -> Result<Initialization> {
    let fs = files::Files(files::root(root.as_ref())?);
    let contract = parse_contract(contract_bytes)?;
    for dir in WIKI_DIRS {
        if fs.exists(dir)? {
            return Err(format!("위키가 이미 존재한다(덮어쓰기 없음): {dir}"));
        }
    }
    let wiki = contract["wiki_dir"].as_str().unwrap();
    let writes = vec![
        Write::put(format!("{wiki}/{CONTRACT_FILE}"), contract_bytes),
        Write::put(format!("{wiki}/{GITIGNORE_FILE}"), ignore_bytes(&contract)),
        Write::put(format!("{wiki}/{INDEX_FILE}"), render_index(&contract, &[])),
        Write::put(
            format!("{wiki}/{LOG_FILE}"),
            append_log(LOG_HEADER, now, &["init: 위키 생성".into()]),
        ),
    ];
    let paths = writes
        .iter()
        .map(|w| w.rel.clone())
        .chain([format!("{wiki}/{RECEIPT_FILE}")])
        .collect();
    if apply {
        commit(&fs, wiki, writes, Receipt::new(), OwnershipOverrides::new())?;
    }
    Ok(Initialization {
        applied: apply,
        wiki_dir: wiki.into(),
        writes: paths,
    })
}

fn ignore_bytes(contract: &Value) -> String {
    format!("{}/\n", layout(contract, "cache_dir"))
}

fn render_index(contract: &Value, cards: &[(String, Card)]) -> String {
    let mut groups: HashMap<&str, Vec<String>> = HashMap::new();
    for (source, card) in cards {
        let label = card
            .title
            .as_deref()
            .unwrap_or(&card.resource)
            .replace(['[', ']', '\n'], " ");
        let href = format!("{}/{source}{CARD_SUFFIX}", layout(contract, "cards_dir"));
        let description = card
            .description
            .as_ref()
            .map_or_else(String::new, |s| format!(" - {}", s.replace('\n', " ")));
        groups
            .entry(&card.kind)
            .or_default()
            .push(format!("* [{label}]({href}){description}"));
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by(|a, b| utf16_cmp(a.0, b.0));
    let header = emit_yaml(json!({ "okf_version": "0.2" }).as_object().unwrap());
    let mut index = format!("---\n{header}---\n\n");
    if groups.is_empty() {
        index.push_str(&format!(
            "# {}\n\n카드 없음\n",
            contract["project_name"].as_str().unwrap()
        ));
    } else {
        let sections: Vec<_> = groups
            .into_iter()
            .map(|(kind, rows)| format!("# {kind}\n\n{}\n", rows.join("\n")))
            .collect();
        index.push_str(&sections.join("\n"));
    }
    index
}

fn append_log(current: &str, now: &str, entries: &[String]) -> String {
    fn heading(line: &str) -> bool {
        line.strip_prefix("##")
            .and_then(|tail| tail.chars().next())
            .is_some_and(crate::whitespace)
    }
    let date: String = now.chars().take(10).collect();
    let label = format!("## {date}");
    let mut lines: Vec<_> = current
        .trim_end_matches('\n')
        .split('\n')
        .map(str::to_owned)
        .collect();
    let first = lines.iter().position(|line| heading(line));
    let mut bullets = entries.iter().map(|e| format!("- {e}")).collect::<Vec<_>>();
    if let Some(first) = first.filter(|i| crate::trim(&lines[*i]) == label) {
        let mut end = first + 1;
        while end < lines.len() && !heading(&lines[end]) {
            end += 1;
        }
        while end > first + 1 && crate::trim(&lines[end - 1]).is_empty() {
            end -= 1;
        }
        lines.splice(end..end, bullets);
    } else {
        let at = first.unwrap_or(lines.len());
        bullets.insert(0, label);
        if at > 0 && !crate::trim(&lines[at - 1]).is_empty() {
            bullets.insert(0, String::new());
        }
        if first.is_some() {
            bullets.push(String::new());
        }
        lines.splice(at..at, bullets);
    }
    lines.join("\n") + "\n"
}

#[derive(PartialEq, Eq)]
enum Ownership {
    Owned,
    HumanKeys,
    Edited,
}

fn pure_render(card: &Card) -> Result<String> {
    let mut card = card.clone();
    card.extra.clear();
    render_card(&card)
}

fn ownership(want: Option<&String>, text: &str, card: Option<&Card>) -> Result<Ownership> {
    if want.is_some_and(|sha| *sha == digest(text.as_bytes())) {
        return Ok(Ownership::Owned);
    }
    let Some(card) = card.filter(|c| !c.extra.is_empty()) else {
        return Ok(Ownership::Edited);
    };
    let rendered = render_card(card)?;
    if body_text(text, &split_frontmatter(text))
        != body_text(&rendered, &split_frontmatter(&rendered))
    {
        return Ok(Ownership::Edited);
    }
    if let (Located::Found { raw, .. }, Located::Found { raw: canonical, .. }) =
        (locate(text), locate(&rendered))
    {
        let lines: HashSet<_> = canonical.split('\n').collect();
        if raw.split('\n').all(|line| lines.contains(line))
            && want == Some(&digest(pure_render(card)?.as_bytes()))
        {
            return Ok(Ownership::HumanKeys);
        }
    }
    Ok(Ownership::Edited)
}

#[derive(Debug, Default)]
pub struct ReconcileOptions<'a> {
    pub apply: bool,
    pub now: &'a str,
    pub owner: Option<&'a str>,
    pub accept_removed: &'a [String],
    pub relocate: &'a [(String, String)],
    pub request: Option<Request<'a>>,
}

#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub id: &'a str,
    pub payload_sha256: &'a str,
}

#[derive(Default, Serialize)]
struct ReconcileReport {
    applied: bool,
    owner: String,
    sources: usize,
    created: Vec<String>,
    updated: Vec<String>,
    archived: Vec<String>,
    unchanged: usize,
    protected: Vec<String>,
    invalid: Vec<String>,
    reverify: Vec<String>,
    orphans_blocked: Vec<String>,
    needs_review: Vec<String>,
    writes: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Removal {
    pub applied: bool,
    pub deletes: Vec<String>,
    pub preserved: Vec<String>,
    pub kept: [String; 2],
}

impl Shelf {
    fn receipt(&self) -> Result<Receipt> {
        let rel = self.in_wiki(RECEIPT_FILE);
        if !self.fs.exists(&rel)? {
            return Err(format!(
                "receipt 없음({rel}) — 생성물 소유 근거가 없어 적용 거부. init으로 만든 위키인지 확인"
            ));
        }
        let raw = parse_json(&self.fs.read(&rel)?, &rel)?;
        let files = raw["files"]
            .as_object()
            .ok_or_else(|| format!("receipt 형식 오류: files 객체 필요 ({rel})"))?;
        let mut receipt = Receipt::new();
        for (path, sha) in files {
            let sha = sha
                .as_str()
                .filter(|s| is_digest(s) && is_below(path, self.wiki) && files::safe(path).is_ok());
            let Some(sha) = sha else {
                return Err(format!(
                    "receipt 형식 오류: 위키 밖 경로이거나 해시가 아님 — {path} ({rel})"
                ));
            };
            receipt.insert(path.clone(), sha.into());
        }
        Ok(receipt)
    }

    fn user_edited(&self, receipt: &Receipt, rel: &str) -> Result<bool> {
        if !self.fs.exists(rel)? {
            return Ok(false);
        }
        Ok(receipt.get(rel) != Some(&digest(&self.fs.read(rel)?)))
    }

    fn build(&self, source: &str, now: &str) -> Result<Card> {
        let data = source_data(&self.fs, source)?;
        build_card(
            source,
            &data.sha256,
            &split_frontmatter(&data.text),
            &self.contract,
            self.authority_for(source)?.clone(),
            now,
            data.decode_error,
        )
    }

    /// Plan or apply the per-owner shelf reconciliation and commit its request record with its effects.
    pub fn reconcile_sources(&self, opts: ReconcileOptions<'_>) -> Result<Value> {
        self.require_exclusive(opts.apply)?;
        if let Some(owner) = opts.owner {
            requests::check_owner(owner)?;
        }
        let request_entry = if let Some(request) = opts.request {
            requests::check_id(request.id)?;
            let owner = opts
                .owner
                .ok_or("멱등 요청(--request-id)은 소유자(--as)와 함께만 쓴다")?;
            let rel = requests::path(self.wiki, owner, request.id);
            if let Some(prior) =
                requests::replay(&self.fs, &rel, request.id, request.payload_sha256)?
            {
                return Ok(prior);
            }
            if owner != MAIN_OWNER {
                let actual = self.mirror_payload_sha(owner)?;
                if actual != request.payload_sha256 {
                    return Err(format!(
                        "미러 payload 불일치(반입 미완 또는 손상): 보낸 {} ≠ 미러 {actual}",
                        request.payload_sha256
                    ));
                }
            }
            Some((rel, owner, request))
        } else {
            None
        };
        let receipt = self.receipt()?;
        let sources = self.sources()?;
        let owns = |source| {
            opts.owner
                .is_none_or(|owner| owner_of(source, mirror_root(&self.contract)) == owner)
        };
        let ours: HashSet<_> = sources
            .iter()
            .map(String::as_str)
            .filter(|src| owns(src))
            .collect();
        let existing = self.card_files(false)?.sources;
        let orphans: Vec<_> = existing
            .iter()
            .map(String::as_str)
            .filter(|src| owns(src) && !ours.contains(src))
            .collect();
        let mut resolved = HashSet::new();
        for old in opts
            .accept_removed
            .iter()
            .chain(opts.relocate.iter().map(|(old, _)| old))
        {
            files::safe(old)?;
            if !resolved.insert(old.as_str()) {
                return Err(format!("수용 지정 중복: {old}"));
            }
            if !orphans.contains(&old.as_str()) {
                return Err(format!(
                    "수용 지정이 고아가 아님(원문 존재 또는 카드 없음): {old}"
                ));
            }
        }
        for (_, new) in opts.relocate {
            files::safe(new)?;
            if !ours.contains(new.as_str()) {
                return Err(format!("이동 목적지가 원문 범위에 없음: {new}"));
            }
        }
        let mut report = ReconcileReport {
            applied: opts.apply,
            owner: opts.owner.unwrap_or("all").to_owned(),
            sources: ours.len(),
            orphans_blocked: orphans
                .into_iter()
                .filter(|o| !resolved.contains(o))
                .map(str::to_owned)
                .collect(),
            ..Default::default()
        };
        let mut writes = Vec::new();
        let mut overrides = OwnershipOverrides::new();
        let mut index_cards = Vec::new();
        let mut foreign = HashMap::new();
        for source in existing.iter().filter(|src| !owns(src)) {
            let rel = self.card_path(source, false);
            if let Ok(card) = parse_card(&self.fs.text(&rel)?, &rel) {
                foreign.insert(source.as_str(), card);
            }
        }
        for source in &sources {
            if !owns(source) {
                if let Some(card) = foreign.remove(source.as_str()) {
                    index_cards.push((source.clone(), card));
                }
                continue;
            }
            let mut card = self.build(source, opts.now)?;
            if card.needs_review {
                report.needs_review.push(source.clone());
            }
            let rel = self.card_path(source, false);
            let text = self
                .fs
                .exists(&rel)?
                .then(|| self.fs.text(&rel))
                .transpose()?;
            let previous = text.as_ref().and_then(|text| parse_card(text, &rel).ok());
            if let Some(text) = &text {
                if ownership(receipt.get(&rel), text, previous.as_ref())? == Ownership::Edited {
                    if previous.is_none() {
                        report.invalid.push(rel.clone());
                    }
                    report.protected.push(rel);
                    index_cards.push((source.clone(), previous.unwrap_or(card)));
                    continue;
                }
            }
            let mut changed = true;
            if let Some(previous) = previous {
                let mut comparison = card.clone();
                comparison.generated.at.clone_from(&previous.generated.at);
                changed = pure_render(&comparison)? != pure_render(&previous)?;
                if changed && previous.extra.contains_key(VERIFIED) {
                    report.reverify.push(source.clone());
                    index_cards.push((source.clone(), previous));
                    continue;
                }
                card.extra = previous.extra;
            }
            if changed {
                if !card.extra.is_empty() {
                    overrides.insert(rel.clone(), Some(digest(pure_render(&card)?.as_bytes())));
                }
                writes.push(Write::put(rel, render_card(&card)?));
                if text.is_none() {
                    &mut report.created
                } else {
                    &mut report.updated
                }
                .push(source.clone());
            }
            index_cards.push((source.clone(), card));
        }
        let mut log_entries = Vec::new();
        for (old, note) in opts
            .accept_removed
            .iter()
            .map(|old| (old, format!("{old} (원문 삭제 수용)")))
            .chain(
                opts.relocate
                    .iter()
                    .map(|(old, new)| (old, format!("{old} → {new} (이동)"))),
            )
        {
            let from = self.card_path(old, false);
            let target = self.card_path(old, true);
            if self.fs.exists(&target)? {
                return Err(format!(
                    "보존 위치에 이미 파일이 있다(덮어쓰기 없음): {target}"
                ));
            }
            overrides.insert(target.clone(), receipt.get(&from).cloned());
            writes.push(Write::put(target, self.fs.read(&from)?));
            writes.push(Write::delete(from));
            report.archived.push(old.clone());
            log_entries.push(format!("보존이동: {note}"));
        }
        if !(report.created.is_empty() && report.updated.is_empty() && report.archived.is_empty()) {
            let log = self.in_wiki(LOG_FILE);
            if self.user_edited(&receipt, &log)? {
                report.protected.push(log);
            } else {
                log_entries.insert(
                    0,
                    format!(
                        "sync: 생성 {} · 갱신 {} · 보존이동 {}",
                        report.created.len(),
                        report.updated.len(),
                        report.archived.len()
                    ),
                );
                let current = if self.fs.exists(&log)? {
                    self.fs.text(&log)?
                } else {
                    LOG_HEADER.into()
                };
                writes.push(Write::put(
                    log,
                    append_log(&current, opts.now, &log_entries),
                ));
            }
        }
        let ignore = self.in_wiki(GITIGNORE_FILE);
        if !self.fs.exists(&ignore)? {
            writes.push(Write::put(ignore, ignore_bytes(&self.contract)));
        }
        let index = self.in_wiki(INDEX_FILE);
        let text = render_index(&self.contract, &index_cards);
        if !self.fs.exists(&index)? || text != self.fs.text(&index)? {
            if self.user_edited(&receipt, &index)? {
                report.protected.push(index);
            } else {
                writes.push(Write::put(index, text));
            }
        }
        report.unchanged = report.sources
            - report.created.len()
            - report.updated.len()
            - report.reverify.len()
            - report
                .protected
                .iter()
                .filter(|p| p.ends_with(CARD_SUFFIX))
                .count();
        report.writes = writes.iter().map(|w| w.rel.clone()).collect();
        if opts.apply && !report.orphans_blocked.is_empty() {
            return Err(format!(
                "원문 없는 고아 카드가 있어 적용 거부(--accept-removed 또는 --relocate로 명시 조정): {}",
                report.orphans_blocked.join(", ")
            ));
        }
        let result = serde_json::to_value(report).map_err(|e| e.to_string())?;
        if opts.apply {
            for rel in requests::expired(&self.fs, self.wiki, opts.now)? {
                overrides.insert(rel.clone(), None);
                writes.push(Write::delete(rel));
            }
            if let Some((rel, node, request)) = request_entry {
                let record = requests::Record {
                    node,
                    request_id: request.id,
                    payload_sha256: request.payload_sha256,
                    recorded_at: opts.now,
                    result: &result,
                };
                overrides.insert(rel.clone(), None);
                writes.push(Write::put(rel, record_bytes(&record)?));
            }
            if !writes.is_empty() {
                commit(&self.fs, self.wiki, writes, receipt, overrides)?;
            }
        }
        Ok(result)
    }

    /// Remove receipt-owned files and the derived cache. Human edits and the contract survive.
    pub fn remove_owned(&self, apply: bool) -> Result<Removal> {
        self.require_exclusive(apply)?;
        let receipt = self.receipt()?;
        let keep = self.in_wiki(CONTRACT_FILE);
        let mut removal = Removal {
            applied: apply,
            deletes: Vec::new(),
            preserved: Vec::new(),
            kept: [keep.clone(), self.in_wiki(RECEIPT_FILE)],
        };
        let mut paths: Vec<_> = receipt.keys().collect();
        paths.sort_by(|a, b| utf16_cmp(a, b));
        let mut remaining = Receipt::new();
        for rel in paths {
            if *rel == keep || !self.fs.exists(rel)? {
                continue;
            }
            let sha = &receipt[rel];
            let bytes = self.fs.read(rel)?;
            if digest(&bytes) == *sha {
                removal.deletes.push(rel.clone());
                continue;
            }
            removal.preserved.push(rel.clone());
            if rel.ends_with(CARD_SUFFIX) {
                let text = String::from_utf8_lossy(&bytes);
                let parsed = parse_card(&text, rel).ok();
                if ownership(Some(sha), &text, parsed.as_ref())? == Ownership::HumanKeys {
                    remaining.insert(rel.clone(), sha.clone());
                }
            }
        }
        let cache = self.cache_path();
        if self.fs.exists(&cache)? {
            removal.deletes.push(cache);
        }
        if apply {
            let mut writes: Vec<_> = removal.deletes.iter().cloned().map(Write::delete).collect();
            writes.push(Write::put(
                self.in_wiki(RECEIPT_FILE),
                receipt_bytes(remaining)?,
            ));
            Plan::new(&self.fs, self.wiki, writes)?.apply(false)?;
            let mut seen = HashSet::new();
            let mut dirs = Vec::new();
            for rel in &removal.deletes {
                let mut rel = rel.as_str();
                while let Some((parent, _)) = rel.rsplit_once('/') {
                    if parent == self.wiki || !seen.insert(parent) {
                        break;
                    }
                    dirs.push(parent);
                    rel = parent;
                }
            }
            dirs.sort_by_key(|dir| std::cmp::Reverse(depth(dir)));
            for dir in dirs {
                files::prune(&self.fs.resolve(dir)?)?;
            }
        }
        Ok(removal)
    }
}
