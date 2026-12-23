//! The git tree a draft publishes, written out again so that the checks read exactly what is pushed.

use std::path::{Path, PathBuf};

use crate::check::Draft;
use crate::git::Git;
use crate::payload::FAILED;
use crate::{fail, read, read_json, write, Result};

const WRITING_SLOT: &str = "<<작성:";

/// One tree of `payload/`, its blobs in a temporary folder, and the tag message made from them.
pub struct Snapshot {
    pub tree: String,
    pub message: String,
    /// Paths that are not plain files, such as symbolic links.
    pub irregular: Vec<String>,
    dir: PathBuf,
}

impl Snapshot {
    /// Writes the tree into the repository `git_dir` and reads it back.
    ///
    /// # Errors
    /// When the folder cannot be stored in git or written out, or `PAYLOAD.json` is not JSON.
    pub fn take(draft: &Draft, git_dir: &Path) -> Result<Self> {
        let git = Git::new(git_dir);
        let tree = git.tree_of(&draft.payload())?;
        let nanos = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("hint-tree-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir)
            .or_else(|e| fail(format!("임시 폴더를 만들지 못했습니다: {e}")))?;
        let mut snapshot = Self {
            tree,
            message: String::new(),
            irregular: Vec::new(),
            dir,
        };
        snapshot.unpack(&git)?;
        let doc = read_json(&snapshot.dir.join("PAYLOAD.json"))?;
        let mut message = doc["summary"].as_str().unwrap_or(&draft.tag).to_owned();
        if draft.failed {
            if let Some(reason) = snapshot.failure_reason()? {
                message = format!("{message} 이유: {reason}");
            }
        }
        snapshot.message = message + "\n";
        Ok(snapshot)
    }

    /// Blobs are written as stored: no filter, and a link becomes a file holding its target.
    fn unpack(&mut self, git: &Git<'_>) -> Result<()> {
        let listing = git.out(&["ls-tree", "-r", "-z", "--full-tree", &self.tree])?;
        for entry in listing.split('\0').filter(|e| !e.is_empty()) {
            let parsed = entry.split_once('\t').and_then(|(meta, path)| {
                let mut meta = meta.split(' ');
                Some((meta.next()?, meta.next()?, meta.next()?, path))
            });
            let Some((mode, kind, object, path)) = parsed else {
                return fail(format!("git ls-tree 출력을 읽지 못했습니다: {entry}"));
            };
            if !matches!(mode, "100644" | "100755") {
                self.irregular.push(path.to_owned());
            }
            if kind == "blob" {
                let blob = git.run(&["cat-file", "blob", object], &[])?;
                if !blob.status.success() {
                    return fail(format!("git 객체를 읽지 못했습니다: {path}"));
                }
                write(&self.dir.join(path), blob.stdout)?;
            }
        }
        Ok(())
    }

    /// The written-out `payload/`.
    pub fn payload(&self) -> &Path {
        &self.dir
    }

    /// # Errors
    /// When `README.md` or `JOURNEY.md` cannot be read as text.
    pub fn has_open_slots(&self) -> Result<bool> {
        let mut open = false;
        for file in ["README.md", "JOURNEY.md"] {
            open |= read(&self.dir.join(file))?.contains(WRITING_SLOT);
        }
        Ok(open)
    }

    /// The reason written on the `서빙 실패. 이유:` line at the head of the README.
    ///
    /// # Errors
    /// When `README.md` cannot be read as text.
    pub fn failure_reason(&self) -> Result<Option<String>> {
        let readme = read(&self.dir.join("README.md"))?;
        Ok(readme
            .lines()
            .take_while(|l| !l.starts_with("## "))
            .find_map(|l| l.strip_prefix(FAILED)?.split_once("이유:"))
            .map(|(_, reason)| reason.trim().to_owned())
            .filter(|r| !r.is_empty() && !r.contains(WRITING_SLOT)))
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.dir) {
            eprintln!(
                "[hint] 임시 폴더를 지우지 못했습니다: {} ({e})",
                self.dir.display()
            );
        }
    }
}
