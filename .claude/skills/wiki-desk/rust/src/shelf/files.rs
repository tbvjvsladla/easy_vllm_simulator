use super::Result;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const FILE_MODE: u32 = 0o644;
pub(super) const DIR_MODE: u32 = 0o755;
pub(super) const PERMISSIONS: u32 = 0o777;
pub(super) const TEMP_PREFIX: &str = ".wiki-desk-txn-";
const REGULAR_FLAGS: i32 = libc::O_NOFOLLOW | libc::O_NONBLOCK;

pub(crate) fn safe(rel: &str) -> Result<()> {
    if rel.split('/').any(|part| matches!(part, "" | "." | ".."))
        || rel.split('/').next().unwrap().contains(':')
        || rel.contains('\\')
        || rel.chars().any(|c| matches!(c, '\0'..='\x1f' | '\x7f'))
    {
        return Err(format!(
            "안전하지 않은 상대경로: {}",
            crate::json(&rel.into())
        ));
    }
    Ok(())
}

pub(super) fn at<T>(path: &Path, result: io::Result<T>) -> Result<T> {
    result.map_err(|error| format!("{}: {error}", path.display()))
}

pub(super) fn optional<T>(path: &Path, result: io::Result<T>) -> Result<Option<T>> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        result => at(path, result).map(Some),
    }
}

pub(super) fn metadata(path: &Path) -> Result<Option<Metadata>> {
    optional(path, fs::symlink_metadata(path))
}

pub(super) fn root(path: &Path) -> Result<PathBuf> {
    if path
        .to_string_lossy()
        .split(['/', '\\'])
        .any(|part| part == "..")
    {
        return Err(format!("루트에 '..' 금지: {}", path.display()));
    }
    let absolute = at(path, std::path::absolute(path))?;
    if absolute.parent().is_none() {
        return Err("파일시스템 루트는 프로젝트 루트가 아니다".into());
    }
    let mut cursor = PathBuf::new();
    for part in absolute.components() {
        cursor.push(part);
        if !matches!(part, Component::Normal(_)) {
            continue;
        }
        let meta = metadata(&cursor)?
            .ok_or_else(|| format!("프로젝트 루트가 존재해야 한다: {}", absolute.display()))?;
        if meta.is_symlink() {
            return Err(format!("루트/조상 심볼릭링크 거부: {}", cursor.display()));
        }
        if !meta.is_dir() {
            return Err(format!(
                "루트/조상이 디렉터리가 아니다: {}",
                cursor.display()
            ));
        }
    }
    at(&absolute, fs::canonicalize(&absolute))
}

#[derive(Debug)]
pub(super) struct Files(pub PathBuf);

impl Files {
    pub fn resolve(&self, rel: &str) -> Result<PathBuf> {
        safe(rel)?;
        let mut cursor = self.0.clone();
        let mut deepest = cursor.clone();
        let mut parts = rel.split('/').peekable();
        while let Some(part) = parts.next() {
            cursor.push(part);
            let Some(meta) = metadata(&cursor)? else {
                break;
            };
            if meta.is_symlink() {
                return Err(format!("심볼릭링크 거부: {rel}"));
            }
            if !meta.is_file() && !meta.is_dir() {
                return Err(format!("특수 파일 거부: {rel}"));
            }
            if parts.peek().is_some() && !meta.is_dir() {
                return Err(format!("디렉터리가 아닌 상위 경로: {rel}"));
            }
            deepest.clone_from(&cursor);
        }
        let real = at(&deepest, fs::canonicalize(&deepest))?;
        if !real.starts_with(&self.0) {
            return Err(format!("루트 밖 경로: {rel}"));
        }
        Ok(self.0.join(rel))
    }

    pub fn exists(&self, rel: &str) -> Result<bool> {
        Ok(metadata(&self.resolve(rel)?)?.is_some())
    }

    pub fn read(&self, rel: &str) -> Result<Vec<u8>> {
        read_file(&self.resolve(rel)?).map(|(bytes, _)| bytes)
    }

    pub fn text(&self, rel: &str) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.read(rel)?).into_owned())
    }

    pub fn list(
        &self,
        dir: &str,
        skip: &[&str],
        visit: &mut impl FnMut(String) -> Result<()>,
    ) -> Result<()> {
        let path = self.resolve(dir)?;
        if metadata(&path)?.is_none() {
            return Ok(());
        }
        fn walk(
            project: &Path,
            base: &Path,
            prefix: &str,
            skip: &[&str],
            visit: &mut impl FnMut(String) -> Result<()>,
        ) -> Result<()> {
            let dir = base.join(prefix);
            for entry in at(&dir, fs::read_dir(&dir))? {
                let entry = at(&dir, entry)?;
                let name = entry.file_name();
                let name = name
                    .to_str()
                    .ok_or_else(|| format!("UTF-8 경로 필요: {}", entry.path().display()))?;
                let rel = if prefix.is_empty() {
                    name.into()
                } else {
                    format!("{prefix}/{name}")
                };
                if skip.contains(&rel.as_str()) {
                    continue;
                }
                let kind = at(&entry.path(), entry.file_type())?;
                if kind.is_symlink() {
                    return Err(format!(
                        "위키 안 심볼릭링크 거부: {}",
                        base.join(&rel).strip_prefix(project).unwrap().display()
                    ));
                }
                if kind.is_dir() {
                    walk(project, base, &rel, skip, visit)?;
                } else if kind.is_file() {
                    visit(rel)?;
                }
            }
            Ok(())
        }
        walk(&self.0, &path, "", skip, visit)
    }
}

pub(super) fn read_file(path: &Path) -> Result<(Vec<u8>, u32)> {
    let mut file = at(
        path,
        OpenOptions::new()
            .read(true)
            .custom_flags(REGULAR_FLAGS)
            .open(path),
    )?;
    let meta = at(path, file.metadata())?;
    if !meta.is_file() {
        return Err(format!("일반 파일이 아니다: {}", path.display()));
    }
    let mut bytes = Vec::new();
    at(path, file.read_to_end(&mut bytes))?;
    Ok((bytes, meta.permissions().mode() & PERMISSIONS))
}

pub(super) fn lock_file(path: &Path) -> Result<File> {
    let mut read = OpenOptions::new();
    read.read(true).custom_flags(REGULAR_FLAGS);
    let file = match read.open(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let create = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o666)
                .open(path);
            match create {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    at(path, read.open(path))?
                }
                result => at(path, result)?,
            }
        }
        result => at(path, result)?,
    };
    if !at(path, file.metadata())?.is_file() {
        return Err(format!("일반 잠금 파일이 아니다: {}", path.display()));
    }
    Ok(file)
}

pub(super) fn sync_directory(dir: &Path) -> Result<()> {
    at(dir, File::open(dir).and_then(|file| file.sync_all()))
}

pub(super) fn unlink(path: &Path) -> Result<()> {
    at(path, fs::remove_file(path))?;
    sync_directory(path.parent().unwrap())
}

pub(super) fn rmdir(path: &Path) -> Result<()> {
    at(path, fs::remove_dir(path))?;
    sync_directory(path.parent().unwrap())
}

pub(super) fn prune(path: &Path) -> Result<()> {
    if metadata(path)?.is_some()
        && at(path, fs::read_dir(path))?
            .next()
            .transpose()
            .map_err(|e| e.to_string())?
            .is_none()
    {
        rmdir(path)?;
    }
    Ok(())
}

pub(super) fn mkdir(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(DIR_MODE).create(path)
}

pub(super) fn make_parents(dir: &Path) -> Result<()> {
    if metadata(dir)?.is_some() {
        return Ok(());
    }
    let parent = dir.parent().unwrap();
    make_parents(parent)?;
    match mkdir(dir) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if !at(dir, fs::symlink_metadata(dir))?.is_dir() {
                return Err(format!("디렉터리가 아닌 상위 경로: {}", dir.display()));
            }
        }
        result => at(dir, result)?,
    }
    sync_directory(parent)
}

pub(super) fn atomic_write(target: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let parent = target.parent().unwrap();
    let (temp, mut file) = loop {
        let seq = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!("{TEMP_PREFIX}{}-{seq}", std::process::id()));
        match OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(mode)
            .open(&temp)
        {
            Ok(file) => break (temp, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return at(&temp, Err(error)),
        }
    };
    let written = (|| {
        at(&temp, file.set_permissions(Permissions::from_mode(mode)))?;
        at(&temp, file.write_all(bytes))?;
        at(&temp, file.sync_all())?;
        drop(file);
        at(target, fs::rename(&temp, target))?;
        sync_directory(parent)
    })();
    let cleanup = optional(&temp, fs::remove_file(&temp));
    written.and(cleanup.map(|_| ()))
}
