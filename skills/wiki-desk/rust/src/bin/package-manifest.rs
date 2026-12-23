use agent_runtime_support::serde_json::{self, json, Value};
use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt};
use wiki_desk::publication::{
    compact_json, digest, exit, node_io, package_root, utf16_cmp, walk, FileEntry,
};

const MANIFEST: &str = "PACKAGE_MANIFEST.json";
const EXCLUDES: &[&str] = &[
    MANIFEST,
    ".git",
    "node_modules",
    ".cache",
    "target",
    "temp",
    "tmp",
    "test",
    "tests",
];

fn run() -> Result<i32, String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let check = args.iter().any(|arg| arg == "--check");
    let root = args
        .iter()
        .find(|arg| *arg != "--check")
        .map_or_else(package_root, |s| Ok(s.into()))?;
    let path = root.join(MANIFEST);
    let have = if check {
        let data = fs::read(&path).map_err(|e| node_io("open", &path.to_string_lossy(), e))?;
        Some(serde_json::from_slice::<Value>(&data).map_err(|e| e.to_string())?)
    } else {
        None
    };
    let mut files = Vec::new();
    walk(&root, EXCLUDES, &mut |kind, path| {
        let relative = path.strip_prefix(&root).unwrap().to_string_lossy();
        match kind {
            FileEntry::Regular => files.push(relative.into_owned()),
            FileEntry::Other => {
                return Err(format!(
                    "Error: 심볼릭링크·특수 파일은 패키지에 둘 수 없다: {relative}"
                ))
            }
        }
        Ok(())
    })?;
    files.sort_by(|a, b| utf16_cmp(a, b));
    let files = files.iter().map(|relative| {
        let path = root.join(relative);
        let data = fs::read(&path).map_err(|e| node_io("open", &path.to_string_lossy(), e))?;
        let meta = fs::metadata(&path).map_err(|e| node_io("stat", &path.to_string_lossy(), e))?;
        let mode = if meta.permissions().mode() & 0o111 == 0 { "0644" } else { "0755" };
        // The release archive's existing manifest format carries this digest across installations.
        Ok(json!({"path": relative, "bytes": data.len(), "mode": mode, "sha256": digest(&data)}))
    }).collect::<Result<Vec<Value>, String>>()?;
    if let Some(have) = have {
        fn by_path(files: &[Value]) -> Result<BTreeMap<&str, String>, String> {
            files
                .iter()
                .map(|file| {
                    let path = file["path"]
                        .as_str()
                        .ok_or("manifest entry path must be a string")?;
                    Ok((path, compact_json(file)))
                })
                .collect()
        }
        let old = by_path(
            have["files"]
                .as_array()
                .ok_or("manifest files must be an array")?,
        )?;
        let new = by_path(&files)?;
        let mut mismatch: Vec<_> = old
            .keys()
            .chain(new.keys())
            .copied()
            .filter(|name| old.get(name) != new.get(name))
            .collect();
        mismatch.sort_by(|a, b| utf16_cmp(a, b));
        mismatch.dedup();
        if mismatch.is_empty() {
            println!("MANIFEST OK ({} files)", files.len());
            return Ok(0);
        }
        println!("MANIFEST MISMATCH: {}", mismatch.join(", "));
        return Ok(1);
    }
    let manifest = json!({"manifest_version": "1.0.0", "package": "wiki-desk",
        "inventory_excludes": EXCLUDES, "file_count": files.len(), "files": files});
    fs::write(
        &path,
        format!("{}\n", serde_json::to_string_pretty(&manifest).unwrap()),
    )
    .map_err(|e| node_io("open", &path.to_string_lossy(), e))?;
    println!("MANIFEST written ({} files)", files.len());
    Ok(0)
}

fn main() {
    exit(run());
}
