use super::{files, sort_paths, Result};
use crate::contract::{has_blocked_part, is_below};
use crate::okf::Authority;
use agent_runtime_support::serde_json::Value;
use fancy_regex::Regex;
use std::collections::HashSet;
use std::fs;

pub const DEFAULT_MIRROR_ROOT: &str = "sync_staging/library_mirror";
pub const MAIN_OWNER: &str = "main";
const SECRET_NAMES: [&str; 5] = [
    "credentials",
    "credentials.json",
    "secrets.json",
    "secrets.yaml",
    "secrets.yml",
];
const SECRET_SUFFIXES: [&str; 5] = [".pem", ".key", ".p12", ".pfx", ".keystore"];

pub fn owner_of<'a>(source: &'a str, mirror_root: &str) -> &'a str {
    source
        .strip_prefix(mirror_root)
        .and_then(|tail| tail.strip_prefix('/'))
        .map_or(MAIN_OWNER, |tail| tail.split('/').next().unwrap())
}

pub fn mirror_root(contract: &Value) -> &str {
    contract["node_mirror_root"]
        .as_str()
        .unwrap_or(DEFAULT_MIRROR_ROOT)
}

fn glob(pattern: &str) -> Result<Regex> {
    const ANY: &str = r"[^\r\n\x{2028}\x{2029}]";
    let mut rest = pattern;
    let mut regex = String::from(r"\A");
    while let Some((literal, suffix)) = rest.split_once('*') {
        push_literal(&mut regex, literal);
        rest = if let Some(tail) = suffix.strip_prefix("*/") {
            regex.push_str(&format!("(?:{ANY}*/)?"));
            tail
        } else if let Some(tail) = suffix.strip_prefix('*') {
            regex.push_str(ANY);
            regex.push('*');
            tail
        } else {
            regex.push_str("[^/]*");
            suffix
        };
    }
    push_literal(&mut regex, rest);
    regex.push_str(r"\z");
    Regex::new(&regex).map_err(|e| e.to_string())
}

fn push_literal(regex: &mut String, literal: &str) {
    for ch in literal.chars() {
        if r".+?^${}()|[]\".contains(ch) {
            regex.push('\\');
        }
        regex.push(ch);
    }
}

pub(super) struct AuthorityRules {
    rules: Vec<(Regex, Authority)>,
    fallback: Authority,
}

impl AuthorityRules {
    pub fn new(contract: &Value) -> Result<Self> {
        fn read(value: &Value) -> Authority {
            Authority {
                document_type: value["document_type"].as_str().unwrap().into(),
                authority_rank: value["authority_rank"].as_f64().unwrap(),
                role: value["role"].as_str().unwrap().into(),
            }
        }
        let rules = contract["authority_rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|rule| Ok((glob(rule["pattern"].as_str().unwrap())?, read(rule))))
            .collect::<Result<_>>()?;
        Ok(Self {
            rules,
            fallback: read(&contract["fallback"]),
        })
    }

    pub fn classify(&self, rel: &str) -> Result<&Authority> {
        for (pattern, authority) in &self.rules {
            if pattern.is_match(rel).map_err(|e| e.to_string())? {
                return Ok(authority);
            }
        }
        Ok(&self.fallback)
    }
}

fn extension(name: &str) -> &str {
    name.rfind('.')
        .filter(|at| *at > 0 && name != "..")
        .map_or("", |at| &name[at..])
}

struct Scopes<'a> {
    wiki: &'a str,
    mirror: &'a str,
    excluded: Vec<&'a str>,
    excluded_from_nodes: Vec<&'a str>,
    suffixes: Vec<String>,
}

impl Scopes<'_> {
    fn excluded(&self, rel: &str) -> bool {
        let name = rel.rsplit('/').next().unwrap().to_lowercase();
        let in_exclusion = |prefix: &&str| is_below(rel, prefix);
        let node_rel = rel
            .strip_prefix(self.mirror)
            .and_then(|tail| tail.strip_prefix('/'))
            .and_then(|tail| tail.split_once('/'))
            .map(|(_, tail)| tail);
        is_below(rel, self.wiki)
            || self.excluded.iter().any(in_exclusion)
            || node_rel.is_some_and(|tail| {
                self.excluded_from_nodes
                    .iter()
                    .any(|excluded| is_below(tail, excluded))
            })
            || has_blocked_part(rel)
            || name == ".env"
            || name.starts_with(".env.")
            || SECRET_NAMES.contains(&name.as_str())
            || SECRET_SUFFIXES.contains(&extension(&name))
    }

    fn matches_suffix(&self, rel: &str) -> bool {
        let suffix = extension(rel.rsplit('/').next().unwrap()).to_lowercase();
        self.suffixes.contains(&suffix)
    }

    fn walk(&self, files: &files::Files, dir: &str, collected: &mut HashSet<String>) -> Result<()> {
        let path = if dir.is_empty() {
            files.0.clone()
        } else {
            files.resolve(dir)?
        };
        for entry in files::at(&path, fs::read_dir(&path))? {
            let entry = files::at(&path, entry)?;
            let kind = files::at(&entry.path(), entry.file_type())?;
            let name = entry.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| format!("UTF-8 경로 필요: {}", entry.path().display()))?;
            let rel = if dir.is_empty() {
                name.into()
            } else {
                format!("{dir}/{name}")
            };
            if kind.is_symlink() {
                return Err(format!("원문 심볼릭링크 거부: {rel}"));
            }
            if self.excluded(&rel) {
                continue;
            }
            if kind.is_dir() {
                self.walk(files, &rel, collected)?;
            } else if !kind.is_file() {
                return Err(format!("특수 파일 원문 거부: {rel}"));
            } else if self.matches_suffix(&rel) {
                collected.insert(rel);
            }
        }
        Ok(())
    }
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

pub(super) fn list(files: &files::Files, contract: &Value) -> Result<Vec<String>> {
    let scopes = Scopes {
        wiki: contract["wiki_dir"].as_str().unwrap(),
        mirror: mirror_root(contract),
        excluded: strings(&contract["excluded_roots"]).collect(),
        excluded_from_nodes: strings(&contract["node_intake_excluded"]).collect(),
        suffixes: strings(&contract["source_suffixes"])
            .map(str::to_lowercase)
            .collect(),
    };
    let mut collected = HashSet::new();
    for dir in strings(&contract["source_roots"]) {
        if dir == "." {
            scopes.walk(files, "", &mut collected)?;
            continue;
        }
        let target = files.resolve(dir)?;
        let meta = files::at(&target, fs::metadata(&target))?;
        if scopes.excluded(dir) {
            continue;
        }
        if meta.is_dir() {
            scopes.walk(files, dir, &mut collected)?;
        } else if scopes.matches_suffix(dir) {
            collected.insert(dir.to_owned());
        }
    }
    let mut paths: Vec<_> = collected.into_iter().collect();
    sort_paths(&mut paths);
    Ok(paths)
}
