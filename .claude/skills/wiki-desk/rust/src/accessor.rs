//! Resolve the library through the checkout's specialization header and manifest.
use crate::{contract::WIKI_DIRS, frontmatter::parse_yaml, json, Object};
use fancy_regex::Regex;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const SPECIALIZATION: &str = ".claude/rules/strategy.topology.md";

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "transport", rename_all = "lowercase")]
pub enum Accessor {
    Local {
        wiki_dir: String,
        repo_root: PathBuf,
        source: String,
    },
    Ssh(Ssh),
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Ssh {
    pub host: String,
    pub user: String,
    pub repo_root: String,
    pub wiki_dir: String,
    pub identity_file: String,
    pub known_hosts: String,
    pub node_id: String,
    pub source: String,
}

fn read_if_present(path: &Path) -> Result<Option<String>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(crate::cli::file_error(error, &path.to_string_lossy())),
    }
}

pub fn manifest_path(root: &Path) -> Result<Option<PathBuf>, String> {
    static HEADER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\*\*topology:[\x09-\x0d\x20\u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]*([a-z]+)\*\*").unwrap()
    });
    let Some(text) = read_if_present(&root.join(SPECIALIZATION))? else {
        return Ok(None);
    };
    Ok(HEADER
        .captures(text.as_str())
        .unwrap()
        .map(|m| root.join("output").join(&m[1]).join("manifest.yaml")))
}

fn field(
    library: &Object,
    key: &str,
    valid: impl FnOnce(&str) -> bool,
    source: &str,
) -> Result<String, String> {
    let value = library.get(key);
    match value.and_then(|v| v.as_str()).filter(|v| valid(v)) {
        Some(value) => Ok(value.to_owned()),
        None => Err(format!(
            "manifest library.{key} 형식 오류({source}): {}",
            value.map_or_else(|| "undefined".into(), json)
        )),
    }
}

fn absolute_path(path: &str) -> bool {
    path.len() > 1
        && path.starts_with('/')
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
}

fn host(host: &str) -> bool {
    (1..=253).contains(&host.len())
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn user(user: &str) -> bool {
    let mut bytes = user.bytes();
    user.len() <= 32
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b == b'_')
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}

pub fn resolve(root: &Path) -> Result<Accessor, String> {
    let default = |source| Accessor::Local {
        wiki_dir: WIKI_DIRS[0].into(),
        repo_root: root.into(),
        source,
    };
    let no_manifest = || default("default:no-manifest".into());
    let Some(path) = manifest_path(root)? else {
        return Ok(no_manifest());
    };
    let Some(text) = read_if_present(&path)? else {
        return Ok(no_manifest());
    };
    let document = parse_yaml(&text)?;
    let source = path
        .strip_prefix(root)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let Some(library) = document.get("library").filter(|value| !value.is_null()) else {
        return Ok(default(format!("default:no-library-block({source})")));
    };
    let library = library
        .as_object()
        .ok_or_else(|| format!("manifest library 는 객체여야 한다({source})"))?;
    let wiki_dir = match library.get("wiki_dir").filter(|value| !value.is_null()) {
        None => WIKI_DIRS[0],
        Some(v) => v
            .as_str()
            .filter(|dir| WIKI_DIRS.contains(dir))
            .ok_or_else(|| {
                format!(
                    "manifest library.wiki_dir 는 {} 중 하나({source})",
                    WIKI_DIRS.join("|")
                )
            })?,
    }
    .to_owned();
    let repo_root = || field(library, "repo_root", absolute_path, &source);
    match library.get("transport").and_then(|v| v.as_str()) {
        Some("local") => Ok(Accessor::Local {
            repo_root: if library.contains_key("repo_root") {
                repo_root()?.into()
            } else {
                root.into()
            },
            wiki_dir,
            source,
        }),
        Some("ssh") => Ok(Accessor::Ssh(Ssh {
            host: field(library, "host", host, &source)?,
            user: field(library, "user", user, &source)?,
            repo_root: repo_root()?,
            wiki_dir,
            identity_file: field(library, "identity_file", absolute_path, &source)?,
            known_hosts: field(library, "known_hosts", absolute_path, &source)?,
            node_id: field(
                library,
                "node_id",
                |v| crate::shelf::check_owner(v).is_ok(),
                &source,
            )?,
            source,
        })),
        _ => Err(format!(
            "manifest library.transport 는 local|ssh({source}): {}",
            library
                .get("transport")
                .map_or_else(|| "undefined".into(), json)
        )),
    }
}
