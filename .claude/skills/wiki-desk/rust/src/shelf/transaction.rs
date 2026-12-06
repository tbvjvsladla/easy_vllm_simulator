use super::{depth, digest, files, utf16_cmp, Result, JOURNAL_DIR};
use agent_runtime_support::serde_json::{self, json, Map, Value};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const JOURNAL_FILE: &str = "txn.json";
const JOURNAL_VERSION: u32 = 1;

pub(super) fn journal_path(wiki: &str) -> String {
    format!("{wiki}/{JOURNAL_DIR}/{JOURNAL_FILE}")
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Recovery {
    pub rolled_back: Vec<String>,
    pub debris_removed: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
struct Image {
    bytes: Vec<u8>,
    mode: u32,
}

impl Image {
    fn read(target: &Path) -> Result<Option<Self>> {
        if files::metadata(target)?.is_none() {
            return Ok(None);
        }
        let (bytes, mode) = files::read_file(target)?;
        Ok(Some(Self { bytes, mode }))
    }
}

pub(super) struct Write {
    pub rel: String,
    pub data: Option<Vec<u8>>,
}

impl Write {
    pub fn put(rel: String, data: impl Into<Vec<u8>>) -> Self {
        Self {
            rel,
            data: Some(data.into()),
        }
    }

    pub fn delete(rel: String) -> Self {
        Self { rel, data: None }
    }
}

struct Change {
    rel: String,
    before: Option<Image>,
    after: Option<Image>,
}

pub(super) struct Plan<'a> {
    fs: &'a files::Files,
    wiki: &'a str,
    changes: Vec<Change>,
}

impl<'a> Plan<'a> {
    pub fn new(fs: &'a files::Files, wiki: &'a str, mut writes: Vec<Write>) -> Result<Self> {
        writes.sort_by(|a, b| utf16_cmp(&a.rel, &b.rel));
        let mut paths = HashSet::new();
        for w in &writes {
            in_scope(&w.rel, wiki)?;
            if !paths.insert(w.rel.as_str()) {
                return Err(format!("중복 경로: {}", w.rel));
            }
        }
        for w in &writes {
            if let Some(parent) = parents(&w.rel).find(|p| paths.contains(p)) {
                return Err(format!("파일/조상 경로 충돌: {parent} ↔ {}", w.rel));
            }
        }
        let changes = writes
            .into_iter()
            .map(|Write { rel, data }| {
                let before = Image::read(&fs.resolve(&rel)?)?;
                if data.is_none() && before.is_none() {
                    return Err(format!("삭제 대상이 없다: {rel}"));
                }
                let mode = before.as_ref().map_or(files::FILE_MODE, |image| image.mode);
                Ok(Change {
                    rel,
                    before,
                    after: data.map(|bytes| Image { bytes, mode }),
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self { fs, wiki, changes })
    }

    fn verify(&self, written: bool, reason: &str) -> Result<()> {
        for change in &self.changes {
            let expected = if written {
                &change.after
            } else {
                &change.before
            };
            if Image::read(&self.fs.resolve(&change.rel)?)? != *expected {
                return Err(format!("{reason}: {}", change.rel));
            }
        }
        Ok(())
    }

    fn journal(&self) -> Result<()> {
        let mut created_dirs = Vec::new();
        let mut seen = HashSet::new();
        let mut preimages = Map::new();
        let mut rows = Vec::new();
        let mut entries = Vec::new();
        for change in &self.changes {
            let rel = &change.rel;
            let (pre, summary) = match &change.before {
                Some(image) => (
                    Preimage::File {
                        mode: image.mode,
                        b64: STANDARD.encode(&image.bytes),
                    },
                    json!({"kind": "file", "sha256": digest(&image.bytes), "mode": image.mode, "size": image.bytes.len()}),
                ),
                None => (Preimage::Missing, json!({"kind": "missing"})),
            };
            entries.push(Entry {
                rel: rel.clone(),
                pre,
            });
            preimages.insert(rel.clone(), summary);
            if let Some(image) = &change.after {
                rows.push(json!([rel, digest(&image.bytes), image.mode]));
                for dir in parents(rel) {
                    if seen.insert(dir) && !self.fs.exists(dir)? {
                        created_dirs.push(dir.to_owned());
                    }
                }
            } else {
                rows.push(json!([rel, null, null]));
            }
        }
        // The version 1 journal carries the TS plan fingerprint for interoperability.
        let fingerprint = digest(
            crate::json(&Value::Array(vec![
                Value::Array(rows),
                Value::Object(preimages),
            ]))
            .as_bytes(),
        );
        let journal = Journal {
            version: JOURNAL_VERSION,
            fingerprint,
            entries,
            created_dirs,
        };
        let target = self.fs.resolve(&journal_path(self.wiki))?;
        files::make_parents(target.parent().unwrap())?;
        let bytes = serde_json::to_vec(&journal).map_err(|e| e.to_string())?;
        files::atomic_write(&target, &bytes, files::FILE_MODE)
    }

    pub fn apply(self, durable_journal: bool) -> Result<()> {
        self.verify(false, "계획 이후 경합 변경")?;
        if durable_journal {
            self.journal()?;
        }
        let mut touched = Vec::new();
        let mut created = Vec::new();
        let write = (|| {
            for change in self
                .changes
                .iter()
                .filter(|c| c.after.is_some())
                .chain(self.changes.iter().filter(|c| c.after.is_none()))
            {
                if change.before == change.after {
                    continue;
                }
                if change.after.is_some() {
                    for rel in parents(&change.rel) {
                        let dir = self.fs.resolve(rel)?;
                        if files::metadata(&dir)?.is_some() {
                            continue;
                        }
                        files::at(&dir, files::mkdir(&dir))?;
                        created.push(dir);
                        let dir = created.last().unwrap();
                        files::at(
                            dir,
                            fs::set_permissions(dir, Permissions::from_mode(files::DIR_MODE)),
                        )?;
                        files::sync_directory(dir.parent().unwrap())?;
                    }
                }
                touched.push(change);
                restore(self.fs, &change.rel, change.after.as_ref())?;
            }
            self.verify(true, "읽기 재확인 불일치")
        })();
        if let Err(failure) = write {
            let mut errors = Vec::new();
            for change in touched.into_iter().rev() {
                if let Err(e) = restore(self.fs, &change.rel, change.before.as_ref()) {
                    errors.push(format!("{}: {e}", change.rel));
                }
            }
            for dir in created.into_iter().rev() {
                if let Err(e) = files::rmdir(&dir) {
                    errors.push(e);
                }
            }
            if let Err(e) = self.verify(false, "복원 확인 preimage 불일치") {
                errors.push(e);
            }
            if !errors.is_empty() {
                return Err(format!("롤백 불완전: {} ({failure})", errors.join("; ")));
            }
            if durable_journal {
                clear(self.fs, self.wiki)?;
            }
            return Err(failure);
        }
        if durable_journal {
            clear(self.fs, self.wiki)?;
        }
        Ok(())
    }
}

fn parents(rel: &str) -> impl DoubleEndedIterator<Item = &str> {
    rel.match_indices('/').map(|(i, _)| &rel[..i])
}

fn in_scope(rel: &str, wiki: &str) -> Result<()> {
    files::safe(rel)?;
    if !crate::contract::is_below(rel, wiki) {
        return Err(format!("쓰기 범위 밖 경로: {rel}"));
    }
    Ok(())
}

fn restore(fs: &files::Files, rel: &str, image: Option<&Image>) -> Result<()> {
    let target = fs.resolve(rel)?;
    if let Some(image) = image {
        files::atomic_write(&target, &image.bytes, image.mode)
    } else if files::metadata(&target)?.is_some() {
        files::unlink(&target)
    } else {
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
struct Journal {
    version: u32,
    fingerprint: String,
    entries: Vec<Entry>,
    created_dirs: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    rel: String,
    pre: Preimage,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Preimage {
    Missing,
    File { mode: u32, b64: String },
}

fn clear(fs: &files::Files, wiki: &str) -> Result<()> {
    let target = fs.resolve(&journal_path(wiki))?;
    if files::metadata(&target)?.is_some() {
        files::unlink(&target)?;
    }
    files::prune(target.parent().unwrap())
}

fn collect_debris(base: &Path, rel: &str, out: &mut Vec<String>) -> Result<()> {
    let path = base.join(rel);
    for entry in files::at(&path, fs::read_dir(&path))? {
        let entry = files::at(&path, entry)?;
        let kind = files::at(&entry.path(), entry.file_type())?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let rel = format!("{rel}/{name}");
        if kind.is_dir() {
            collect_debris(base, &rel, out)?;
        } else if name.starts_with(files::TEMP_PREFIX) {
            out.push(rel);
        }
    }
    Ok(())
}

pub(super) fn recover(fs: &files::Files, wiki: &str) -> Result<Option<Recovery>> {
    let rel = journal_path(wiki);
    let had_journal = fs.exists(&rel)?;
    let mut recovery = Recovery {
        rolled_back: Vec::new(),
        debris_removed: Vec::new(),
    };
    collect_debris(&fs.0, wiki, &mut recovery.debris_removed)?;
    if !had_journal && recovery.debris_removed.is_empty() {
        return Ok(None);
    }
    if had_journal {
        let mut journal: Journal =
            serde_json::from_str(&fs.text(&rel)?).map_err(|e| format!("{rel}: {e}"))?;
        if journal.version != JOURNAL_VERSION {
            return Err(format!("저널 포맷 버전 불일치: {}", journal.version));
        }
        let mut entries = Vec::new();
        for entry in journal.entries {
            in_scope(&entry.rel, wiki)?;
            let image = match entry.pre {
                Preimage::Missing => None,
                Preimage::File { mode, b64 } if mode <= files::PERMISSIONS => {
                    let bytes = STANDARD.decode(b64).map_err(|e| format!("{rel}: {e}"))?;
                    Some(Image { bytes, mode })
                }
                Preimage::File { .. } => return Err(format!("잘못된 mode: {}", entry.rel)),
            };
            entries.push((entry.rel, image));
        }
        for dir in &journal.created_dirs {
            in_scope(dir, wiki)?;
            fs.resolve(dir)?;
        }
        for (rel, image) in entries {
            let target = fs.resolve(&rel)?;
            let live = Image::read(&target)?;
            // TS recovery rewrites only absent files or changed bytes. A rewrite restores the recorded mode.
            if live.as_ref().map(|i| &i.bytes) == image.as_ref().map(|i| &i.bytes) {
                continue;
            }
            if image.is_some() {
                files::make_parents(target.parent().unwrap())?;
            }
            restore(fs, &rel, image.as_ref())?;
            recovery.rolled_back.push(rel);
        }
        journal
            .created_dirs
            .sort_by_key(|dir| std::cmp::Reverse(depth(dir)));
        for dir in journal.created_dirs {
            files::prune(&fs.resolve(&dir)?)?;
        }
    }
    for debris in &recovery.debris_removed {
        // unlink does not follow a debris symlink.
        let (parent, name) = debris.rsplit_once('/').unwrap();
        files::unlink(&fs.resolve(parent)?.join(name))?;
    }
    if had_journal {
        clear(fs, wiki)?;
    }
    Ok(Some(recovery))
}

#[cfg(test)]
mod checks {
    use super::*;

    #[test]
    fn shared_cli_recovers_a_partial_native_transaction() {
        let root =
            std::env::temp_dir().join(format!("wiki-transaction-recovery-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("docs")).unwrap();
        let now = "2026-10-01T00:00:00.000Z";
        let contract = include_bytes!("../../../checks/fixtures/contract/valid.json");
        super::super::initialize(&root, contract, true, now).unwrap();
        let fs = files::Files(files::root(&root).unwrap());
        let wiki = "__llm-wiki";
        let index = format!("{wiki}/index.md");
        let log = format!("{wiki}/log.md");
        let index_before = files::read_file(&fs.resolve(&index).unwrap()).unwrap();
        let log_before = files::read_file(&fs.resolve(&log).unwrap()).unwrap();
        let plan = Plan::new(
            &fs,
            wiki,
            vec![
                Write::put(index.clone(), b"partial"),
                Write::put(log.clone(), b"pending"),
            ],
        )
        .unwrap();
        plan.journal().unwrap();
        let change = &plan.changes[0];
        restore(&fs, &change.rel, change.after.as_ref()).unwrap();
        assert_ne!(
            files::read_file(&fs.resolve(&index).unwrap()).unwrap(),
            index_before
        );
        let report = crate::cli::run(&["status".into(), "--local".into()], &root, now).unwrap();
        let report: Value = serde_json::from_str(&report.stdout).unwrap();
        assert_eq!(report["journal_recovered"]["rolled_back"], json!([index]));
        assert_eq!(
            files::read_file(&fs.resolve(&index).unwrap()).unwrap(),
            index_before
        );
        assert_eq!(
            files::read_file(&fs.resolve(&log).unwrap()).unwrap(),
            log_before
        );
        assert!(!fs.exists(&journal_path(wiki)).unwrap());
        assert!(super::super::Shelf::open(&root, super::super::LockMode::Exclusive).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn chmod_after_planning_refuses_to_write_or_create_a_journal() {
        let base =
            std::env::temp_dir().join(format!("wiki-transaction-mode-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let fs = files::Files(files::root(&base).unwrap());
        let wiki = "__llm-wiki";
        let rel = format!("{wiki}/index.md");
        let target = fs.resolve(&rel).unwrap();
        std::fs::create_dir(target.parent().unwrap()).unwrap();
        files::atomic_write(&target, b"original", 0o644).unwrap();
        let plan = Plan::new(&fs, wiki, vec![Write::put(rel, b"changed")]).unwrap();
        std::fs::set_permissions(&target, Permissions::from_mode(0o600)).unwrap();
        assert!(plan
            .apply(true)
            .unwrap_err()
            .contains("계획 이후 경합 변경"));
        assert_eq!(
            files::read_file(&target).unwrap(),
            (b"original".to_vec(), 0o600)
        );
        assert!(!fs.exists(&journal_path(wiki)).unwrap());
        std::fs::remove_dir_all(base).unwrap();
    }
}
