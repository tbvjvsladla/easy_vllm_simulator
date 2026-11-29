//! Helpers of the pin-resolver checks (included with `#[path]`; not a test target): frozen-case loading, scratch trees in
//! the shape the original-only references use (files, directories, symbolic links), and the comparisons.

#![allow(dead_code)]

pub use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::{self, Format, Text};
use agent_runtime_support::text::CodePointString as PyStr;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
pub use sweep_stop::campaign_record::record_text;
use sweep_stop::pyfs::os_string;

pub fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("checks")
        .join("data")
        .join("resolve_bench_tool")
        .join(name)
}

pub fn loads(text: &str) -> Result<Record, wire::Error> {
    wire::from_str(text).map(|doc| Record::decode(doc.root()))
}

pub fn read_json(name: &str) -> Record {
    let bytes = std::fs::read(data(name)).unwrap_or_else(|e| panic!("NOT_RUN: {name}: {e}"));
    loads(&String::from_utf8(bytes).expect("UTF-8")).expect("JSON")
}

pub fn read_jsonl(name: &str) -> Vec<Record> {
    let text =
        std::fs::read_to_string(data(name)).unwrap_or_else(|e| panic!("NOT_RUN: {name}: {e}"));
    text.lines()
        .map(|line| match loads(line).expect("JSON line") {
            row @ Record::Object(_) => row,
            other => panic!("not an object: {}", other.repr()),
        })
        .collect()
}

pub fn list(value: Record) -> Vec<Record> {
    match value {
        Record::Array(items) => items,
        other => panic!("not an array: {}", other.repr()),
    }
}

pub fn dict(value: &Record) -> &Record {
    match value {
        Record::Object(_) => value,
        other => panic!("not an object: {}", other.repr()),
    }
}

pub fn text(value: &Record) -> String {
    match value {
        Record::String(text) => text.as_str().expect("UTF-8").to_owned(),
        other => panic!("not a string: {}", other.repr()),
    }
}

pub fn field<'a>(map: &'a Record, key: &str) -> &'a Record {
    map.get(key).unwrap_or_else(|| panic!("missing {key}"))
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_decode(input: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut bits, mut count) = (0u32, 0);
    for byte in input.bytes().filter(|b| *b != b'=') {
        let value = ALPHABET.iter().position(|a| *a == byte).expect("base64") as u32;
        bits = (bits << 6) | value;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    out
}

pub fn replace_bytes(data: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut at = 0;
    while at < data.len() {
        if data[at..].starts_with(from) {
            out.extend_from_slice(to);
            at += from.len();
        } else {
            out.push(data[at]);
            at += 1;
        }
    }
    out
}

/// One entry of a recorded tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Directory,
    File(Vec<u8>),
    Link(Vec<u8>),
}

pub type Tree = BTreeMap<Vec<u32>, Entry>;

fn name_of(key: &Text<'_>) -> OsString {
    os_string(&PyStr::from_code_points(key.code_points().collect()))
        .unwrap_or_else(|_| panic!("a tree name must be encodable"))
}

/// A scratch tree under the system temporary directory, removed when dropped.
pub struct Scratch {
    pub root: PathBuf,
}

impl Scratch {
    pub fn new(label: &str) -> Scratch {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "bench-tool-check-{}-{id}-{label}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("scratch root");
        Scratch { root }
    }

    pub fn text(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }

    /// Builds the tree of a frozen case; `@ROOT@` inside files and link targets becomes this root. A path that ends
    /// in `/docker` keeps the executable bit a command needs (the recorded bytes carry no mode).
    pub fn populate(&self, tree: &Record) {
        // The recorded `.fixture-bin/docker` execs the native stand-in named here (no fixture runs Python).
        std::env::set_var(
            "SELFTEST_FIXTURE_DOCKER_BIN",
            env!("CARGO_BIN_EXE_selftest_fixture_docker"),
        );
        for (name, item) in dict(tree).members() {
            let path = self.root.join(name_of(name));
            let item = dict(item);
            match text(field(item, "kind")).as_str() {
                "directory" => std::fs::create_dir_all(&path).expect("directory"),
                "file" => {
                    std::fs::create_dir_all(path.parent().expect("parent")).expect("parent");
                    let bytes = replace_bytes(
                        &base64_decode(&text(field(item, "bytes_base64"))),
                        b"@ROOT@",
                        self.text().as_bytes(),
                    );
                    std::fs::write(&path, bytes).expect("file");
                    if path.file_name().is_some_and(|n| n == "docker") {
                        use std::os::unix::fs::PermissionsExt;
                        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                            .expect("mode");
                    }
                }
                "symlink" => {
                    let target = text(field(item, "target")).replace("@ROOT@", &self.text());
                    std::os::unix::fs::symlink(target, &path).expect("symlink");
                }
                other => panic!("unsupported fixture kind {other}"),
            }
        }
    }

    /// The tree as the references record it (the root written as `@ROOT@`).
    pub fn snapshot(&self) -> Tree {
        fn walk(base: &Path, dir: &Path, out: &mut Tree, root: &str) {
            for entry in std::fs::read_dir(dir).expect("read_dir") {
                let path = entry.expect("entry").path();
                let relative = path.strip_prefix(base).expect("inside");
                let name = PyStr::from_surrogateescape(relative.as_os_str().as_bytes())
                    .code_points()
                    .to_vec();
                let kind = std::fs::symlink_metadata(&path)
                    .expect("metadata")
                    .file_type();
                if kind.is_symlink() {
                    let target = std::fs::read_link(&path)
                        .expect("link")
                        .into_os_string()
                        .into_vec();
                    out.insert(
                        name,
                        Entry::Link(replace_bytes(&target, root.as_bytes(), b"@ROOT@")),
                    );
                } else if kind.is_dir() {
                    out.insert(name, Entry::Directory);
                    walk(base, &path, out, root);
                } else {
                    let bytes = std::fs::read(&path).expect("file");
                    out.insert(
                        name,
                        Entry::File(replace_bytes(&bytes, root.as_bytes(), b"@ROOT@")),
                    );
                }
            }
        }
        let mut out = Tree::new();
        walk(&self.root, &self.root, &mut out, &self.text());
        out
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The tree a frozen case expects, in the same shape as [`Scratch::snapshot`].
pub fn expected_tree(tree: &Record) -> Tree {
    dict(tree)
        .members()
        .iter()
        .map(|(name, item)| {
            let item = dict(item);
            let entry = match text(field(item, "kind")).as_str() {
                "directory" => Entry::Directory,
                "symlink" => Entry::Link(text(field(item, "target")).into_bytes()),
                _ => Entry::File(base64_decode(&text(field(item, "bytes_base64")))),
            };
            (name.code_points().collect(), entry)
        })
        .collect()
}

/// The `after` tree of a case: `"same"` stands for the `before` tree.
pub fn after_tree(case: &Record) -> Tree {
    match field(case, "after") {
        Record::String(_) => expected_tree(field(case, "before")),
        other => expected_tree(other),
    }
}

pub fn rebase(value: &Record, from: &str, to: &str) -> Record {
    match value {
        Record::String(text) => {
            record_text(&text.as_str().expect("UTF-8").to_owned().replace(from, to))
        }
        Record::Array(items) => Record::Array(items.iter().map(|i| rebase(i, from, to)).collect()),
        Record::Object(map) => Record::Object(
            map.iter()
                .map(|(key, item)| {
                    let key = key.as_str().expect("UTF-8").replace(from, to);
                    (key.into(), rebase(item, from, to))
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// `json.dumps(value)` as the comparison key of a value (NaN-safe, order-preserving).
pub fn key(value: &Record) -> String {
    value
        .encode(Format::Ascii)
        .map(|text| text.to_utf8().unwrap())
        .unwrap_or_else(|e| format!("<{e:?}>"))
}
