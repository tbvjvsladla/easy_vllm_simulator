use agent_runtime_support::serde_json::{self, json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use wiki_desk::shelf::{initialize, LockMode, ReconcileOptions, Request, Shelf};

const VALID: &[u8] = include_bytes!("../../checks/fixtures/contract/valid.json");
const WIKI: &str = "__llm-wiki";
const OLD: &str = "2026-10-01T14:15:16.000Z";
const BOUNDARY: &str = "2026-10-02T14:15:16.000Z";
const NOW: &str = "2026-11-01T14:15:16.000Z";
const PAYLOAD: &str = "fixture-main-payload";
const HUMAN: &str = "docs/devlog/devlog_26100101_human.md";
const VERIFIED: &str = "docs/devlog/devlog_26100101_verified.md";
const EDITED: &str = "docs/devlog/devlog_26100101_edited.md";
const ARCHIVE: &str = "docs/devlog/devlog_26100101_archive.md";
const NEW: &str = "docs/devlog/devlog_26110101_new.md";
const CACHE: &str = "__llm-wiki/.cache/index.json";
const RECEIPT: &str = "__llm-wiki/receipt.json";
const INDEX: &str = "__llm-wiki/index.md";
const LOG: &str = "__llm-wiki/log.md";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir();
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("wiki-shelf-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("{}: {error}", path.display()),
            }
        }
    }

    fn dir(&self, name: &str) -> PathBuf {
        let dir = self.0.join(name);
        fs::create_dir(&dir).unwrap();
        dir
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("remove disposable shelf");
    }
}

fn put(root: &Path, rel: &str, data: impl AsRef<[u8]>) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn read(root: &Path, rel: &str) -> Vec<u8> {
    fs::read(root.join(rel)).unwrap()
}

fn chmod(root: &Path, rel: &str, mode: u32) {
    fs::set_permissions(root.join(rel), fs::Permissions::from_mode(mode)).unwrap();
}

fn document(title: &str) -> String {
    format!("---\ntitle: {title}\ndescription: fixture description\nplan: fixture-plan\n---\n# {title}\n\nalpha 베타 fixture content\n")
}

fn card_path(source: &str) -> String {
    format!("{WIKI}/cards/{source}.card.md")
}

fn with_human_fields(root: &Path, source: &str, fields: &str) {
    let path = card_path(source);
    let content = String::from_utf8(read(root, &path)).unwrap();
    let at = content[4..].find("\n---\n").unwrap() + 4;
    put(root, &path, format!("{}\n{fields}{}", &content[..at], &content[at..]));
}

fn ts(root: &Path, now: &str, args: &[&str], kill_at: Option<&str>) -> Output {
    let cli = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/cli.ts");
    // The CLI and its flock child see the same fixture timestamp. No host clock is read.
    let date = "data:text/javascript,const D=Date;globalThis.Date=class extends D{constructor(...a){super(...(a.length?a:[process.env.WIKI_FIXTURE_NOW]))}}";
    let mut command = Command::new("node");
    command
        .arg("--import")
        .arg(date)
        .arg(cli)
        .args(args)
        .arg("--root")
        .arg(root)
        .arg("--local")
        .env("WIKI_FIXTURE_NOW", now)
        .env("TZ", "UTC")
        .env_remove("WIKI_DESK_LOCK_HELD")
        .env_remove("WIKI_DESK_FAULT_KILL_AT");
    if let Some(at) = kill_at {
        command.env("WIKI_DESK_FAULT_KILL_AT", at);
    }
    command.output().expect("run existing wiki-desk TypeScript CLI")
}

fn ts_ok(root: &Path, now: &str, args: &[&str]) -> Value {
    let output = ts(root, now, args, None);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn clone_tree(from: &Path, to: &Path) {
    let meta = fs::metadata(from).unwrap();
    if meta.is_dir() {
        fs::create_dir(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            clone_tree(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        fs::copy(from, to).unwrap();
    }
    fs::set_permissions(to, meta.permissions()).unwrap();
}

type Snapshot = BTreeMap<PathBuf, (u32, Option<Vec<u8>>)>;

fn snapshot(root: &Path) -> Snapshot {
    fn visit(root: &Path, path: &Path, result: &mut Snapshot) {
        let meta = fs::metadata(path).unwrap();
        let bytes = meta.is_file().then(|| fs::read(path).unwrap());
        result.insert(
            path.strip_prefix(root).unwrap().into(),
            (meta.permissions().mode() & 0o777, bytes),
        );
        if meta.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                visit(root, &entry.unwrap().path(), result);
            }
        }
    }
    let mut result = Snapshot::new();
    visit(root, &root.join(WIKI), &mut result);
    result
}

fn same_tree(expected: &Snapshot, actual: &Path) {
    let actual = snapshot(actual);
    assert_eq!(
        expected.keys().collect::<Vec<_>>(),
        actual.keys().collect::<Vec<_>>(),
        "shelf paths"
    );
    for (path, (mode, bytes)) in expected {
        let (actual_mode, actual_bytes) = &actual[path];
        assert_eq!(mode, actual_mode, "mode of {}", path.display());
        assert_eq!(bytes, actual_bytes, "bytes of {}", path.display());
    }
}

#[test]
fn ts_shelf_recovery_rewrite_and_removal_match_bytes_and_modes() {
    let scratch = Scratch::new();
    let original = scratch.dir("ts-original");
    let native_init = scratch.dir("native-init");
    put(&original, "fixture-contract.json", VALID);
    let contract_file = original.join("fixture-contract.json");
    let init = ts_ok(
        &original,
        OLD,
        &["init", "--contract", contract_file.to_str().unwrap(), "--apply"],
    );
    assert_eq!(
        init,
        serde_json::to_value(initialize(&native_init, VALID, true, OLD).unwrap()).unwrap()
    );
    same_tree(&snapshot(&original), &native_init);
    for (source, title) in [
        (ARCHIVE, "archive"),
        (EDITED, "edited"),
        (HUMAN, "human"),
        (VERIFIED, "verified"),
    ] {
        put(&original, source, document(title));
    }
    for (id, now) in [("request-old", OLD), ("request-edge", BOUNDARY)] {
        ts_ok(
            &original,
            now,
            &["sync", "--apply", "--request-id", id, "--payload-sha", PAYLOAD],
        );
    }
    put(&original, &format!("{WIKI}/.requests/main/broken.json"), "{");
    ts_ok(&original, OLD, &["query", "--terms", "alpha"]);
    with_human_fields(&original, HUMAN, "review_note: manual");
    with_human_fields(
        &original,
        VERIFIED,
        "verified:\n  by: human:reviewer\n  at: \"2026-10-01T14:15:16Z\"",
    );
    for source in [EDITED, ARCHIVE] {
        let rel = card_path(source);
        let mut body = read(&original, &rel);
        body.extend_from_slice(b"\nHuman text in the body.\n");
        put(&original, &rel, body);
    }
    for (path, mode) in [
        (RECEIPT, 0o600),
        (INDEX, 0o660),
        (LOG, 0o640),
        (&card_path(HUMAN), 0o604),
    ] {
        chmod(&original, path, mode);
    }
    for (source, title) in [
        (EDITED, "edited updated"),
        (HUMAN, "human updated"),
        (VERIFIED, "verified updated"),
        (NEW, "new fixture"),
    ] {
        put(&original, source, document(title));
    }
    fs::remove_file(original.join(ARCHIVE)).unwrap();
    let expected = scratch.0.join("ts-expected");
    let actual = scratch.0.join("rust-rewrite");
    clone_tree(&original, &expected);
    clone_tree(&original, &actual);

    let opts = &[
        "sync",
        "--apply",
        "--accept-removed",
        ARCHIVE,
        "--request-id",
        "request-new",
        "--payload-sha",
        PAYLOAD,
    ];
    let expected_result = ts_ok(&expected, NOW, opts);
    assert_eq!(expected_result["updated"], json!([HUMAN]));
    assert_eq!(expected_result["reverify"], json!([VERIFIED]));
    assert_eq!(expected_result["protected"], json!([card_path(EDITED)]));
    assert_eq!(expected_result["archived"], json!([ARCHIVE]));

    let interrupted = ts(&actual, NOW, opts, Some("7"));
    assert_eq!(
        interrupted.status.code(),
        Some(137),
        "fixture writer must reach SIGKILL: {}",
        String::from_utf8_lossy(&interrupted.stderr)
    );
    assert!(actual.join(WIKI).join(".journal/txn.json").is_file());
    assert_ne!(snapshot(&original), snapshot(&actual));
    let debris = "__llm-wiki/.wiki-desk-txn-fixture";
    put(&actual, debris, "abandoned temporary bytes");
    let read_lock = Shelf::open(&actual, LockMode::Shared).unwrap();
    let recovery = read_lock.recovery().expect("shared entry must promote and recover");
    assert!(recovery.rolled_back.contains(&card_path(HUMAN)));
    assert_eq!(recovery.debris_removed, [debris]);
    same_tree(&snapshot(&original), &actual);
    let cache = read_lock.read_cache().unwrap().unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&cache).unwrap()["v"], 1);
    assert_eq!(cache, read(&original, CACHE));
    read_lock.replace_cache(&cache).unwrap();
    same_tree(&snapshot(&original), &actual);
    drop(read_lock);

    let accept = [ARCHIVE.to_owned()];
    let request = Request {
        id: "request-new",
        payload_sha256: PAYLOAD,
    };
    let shelf = Shelf::open(&actual, LockMode::Exclusive).unwrap();
    let options = || ReconcileOptions {
        apply: true,
        now: NOW,
        owner: Some("main"),
        accept_removed: &accept,
        request: Some(request),
        ..Default::default()
    };
    assert_eq!(shelf.reconcile_sources(options()).unwrap(), expected_result);
    assert_eq!(shelf.card_files(true).unwrap().sources, [ARCHIVE]);
    assert!(shelf.read_card(HUMAN).unwrap().unwrap().contains("review_note: manual"));
    assert_eq!(
        read(&actual, &card_path(VERIFIED)),
        read(&original, &card_path(VERIFIED))
    );
    assert_eq!(read(&actual, &card_path(EDITED)), read(&original, &card_path(EDITED)));
    assert!(!actual.join(WIKI).join(".requests/main/request-old.json").exists());
    assert!(actual.join(WIKI).join(".requests/main/request-edge.json").is_file());
    assert!(actual.join(WIKI).join(".requests/main/broken.json").is_file());
    same_tree(&snapshot(&expected), &actual);
    assert_eq!(shelf.reconcile_sources(options()).unwrap()["replayed"], true);
    let collision = ReconcileOptions {
        request: Some(Request {
            payload_sha256: "other",
            ..request
        }),
        ..options()
    };
    assert!(shelf.reconcile_sources(collision).unwrap_err().contains("멱등 키 충돌"));
    same_tree(&snapshot(&expected), &actual);
    drop(shelf);

    for root in [&expected, &actual] {
        put(root, INDEX, "Human index.\n");
        put(root, LOG, "Human log.\n");
        put(root, HUMAN, document("human updated again"));
    }
    let sync = ts_ok(&expected, NOW, &["sync", "--apply"]);
    for path in [INDEX, LOG] {
        assert!(sync["protected"].as_array().unwrap().contains(&path.into()));
    }
    let removed = ts_ok(&expected, NOW, &["remove", "--apply"]);
    let shelf = Shelf::open(&actual, LockMode::Exclusive).unwrap();
    assert_eq!(
        shelf
            .reconcile_sources(ReconcileOptions {
                apply: true,
                now: NOW,
                owner: Some("main"),
                ..Default::default()
            })
            .unwrap(),
        sync
    );
    assert_eq!(
        serde_json::to_value(shelf.remove_owned(true).unwrap()).unwrap(),
        removed
    );
    same_tree(&snapshot(&expected), &actual);
    println!("TS and Rust shelves matched paths, bytes and modes after initialization, SIGKILL recovery, reconciliation, replay and removal");
}

#[test]
fn source_scopes_authority_and_lock_ownership() {
    let scratch = Scratch::new();
    let root = scratch.dir("scope");
    let mut contract: Value = serde_json::from_slice(VALID).unwrap();
    contract["wiki_dir"] = "__llm_wiki".into();
    contract["source_roots"] = json!(["docs", "docs/devlog", "mirror"]);
    contract["excluded_roots"] = json!(["docs/no"]);
    contract["node_mirror_root"] = "mirror".into();
    contract["node_intake_excluded"] = json!(["docs/demo.md"]);
    contract["authority_rules"] = json!([
        {"pattern":"docs/**/literal[?].MD","document_type":"match","authority_rank":2,"role":"first"},
        {"pattern":"docs/**","document_type":"nested","authority_rank":99,"role":"second"}
    ]);
    let bytes = serde_json::to_vec(&contract).unwrap();
    initialize(&root, &bytes, true, OLD).unwrap();
    for source in [
        "docs/literal[?].MD",
        "docs/devlog/literal[?].MD",
        "docs/.md",
        "docs/no/skip.md",
        "docs/nope.md",
        "docs/TMP/skip.md",
        "docs/.env.local.md",
        "mirror/sub-a/docs/demo.md",
        "mirror/sub-a/docs/add.md",
    ] {
        put(&root, source, "alpha");
    }
    let shared = Shelf::open(&root, LockMode::Shared).unwrap();
    let lock = root.join("__llm_wiki/.lock");
    let probe = |mode| {
        Command::new("flock")
            .args([mode, "-n"])
            .arg(&lock)
            .arg("/bin/true")
            .status()
            .unwrap()
    };
    assert!(probe("-s").success());
    assert!(!probe("-x").success());
    assert!(shared.remove_owned(true).is_err());
    assert_eq!(shared.contract(), &contract);
    assert_eq!(
        shared.sources().unwrap(),
        [
            "docs/devlog/literal[?].MD",
            "docs/literal[?].MD",
            "docs/nope.md",
            "mirror/sub-a/docs/add.md",
        ]
    );
    assert_eq!(shared.authority_for("docs/literal[?].MD").unwrap().role, "first");
    assert_eq!(shared.authority_for("docs/devlog/literal[?].MD").unwrap().role, "first");
    assert_eq!(shared.authority_for("docs/nope.md").unwrap().role, "second");
    assert_eq!(
        shared.authority_for("mirror/sub-a/docs/add.md").unwrap().role,
        "reference"
    );
    assert!(shared.read_source("docs/TMP/skip.md").is_err());
    symlink(root.join("docs/nope.md"), root.join("docs/link.md")).unwrap();
    assert!(shared.sources().unwrap_err().contains("심볼릭링크"));
    drop(shared);
    let exclusive = Shelf::open(&root, LockMode::Exclusive).unwrap();
    assert!(!probe("-s").success());
    assert!(!probe("-x").success());
    drop(exclusive);
    assert!(probe("-x").success());
    put(&root, "__llm-wiki/contract.json", VALID);
    assert!(Shelf::open(&root, LockMode::Shared).err().unwrap().contains("발견 2개"));
}

#[test]
fn main_and_mirror_owners_share_index_but_validate_receipt_and_intake() {
    let scratch = Scratch::new();
    let root = scratch.dir("owners");
    let mut contract: Value = serde_json::from_slice(VALID).unwrap();
    contract["source_roots"] = json!(["docs", "mirror"]);
    contract["node_mirror_root"] = "mirror".into();
    initialize(&root, &serde_json::to_vec(&contract).unwrap(), true, OLD).unwrap();
    let node = "sub-a";
    let mirror = "mirror/sub-a/docs/devlog/devlog_26100101_sub.md";
    put(&root, HUMAN, document("main fixture"));
    put(&root, mirror, document("mirror fixture"));
    let shelf = Shelf::open(&root, LockMode::Exclusive).unwrap();
    let source = shelf.read_source(mirror).unwrap();
    put(
        &root,
        "mirror/sub-a/.wiki-desk-intake.json",
        json!({"entries":[["docs/devlog/devlog_26100101_sub.md",source.sha256]]}).to_string(),
    );
    let payload = shelf.mirror_payload_sha(node).unwrap();
    let sync = |owner, request| ReconcileOptions {
        apply: true,
        now: OLD,
        owner: Some(owner),
        request,
        ..Default::default()
    };
    let request = Request {
        id: "request-mirror",
        payload_sha256: &payload,
    };
    assert_eq!(
        shelf.reconcile_sources(sync(node, Some(request))).unwrap()["created"],
        json!([mirror])
    );
    assert!(!root.join(card_path(HUMAN)).exists());
    assert_eq!(
        shelf.reconcile_sources(sync("main", None)).unwrap()["created"],
        json!([HUMAN])
    );
    assert!(String::from_utf8(read(&root, INDEX))
        .unwrap()
        .contains("mirror fixture"));
    put(&root, mirror, "changed after intake");
    assert_eq!(
        shelf.reconcile_sources(sync(node, Some(request))).unwrap()["replayed"],
        true
    );
    let new_id = Request {
        id: "request-stale",
        ..request
    };
    assert!(shelf
        .reconcile_sources(sync(node, Some(new_id)))
        .unwrap_err()
        .contains("미러 payload 불일치"));
    let bytes_before = read(&root, &card_path(HUMAN));
    put(
        &root,
        RECEIPT,
        json!({"files":{"docs/outside.md":"a".repeat(64)}}).to_string(),
    );
    assert!(shelf
        .reconcile_sources(sync("main", None))
        .unwrap_err()
        .contains("receipt 형식 오류"));
    assert!(shelf.remove_owned(true).unwrap_err().contains("receipt 형식 오류"));
    assert_eq!(bytes_before, read(&root, &card_path(HUMAN)));
}

#[test]
fn concurrent_native_writers_and_reader_share_one_shelf() {
    let scratch = Scratch::new();
    let root = scratch.dir("native-race");
    let mut contract: Value = serde_json::from_slice(VALID).unwrap();
    contract["source_roots"] = json!(["docs", "mirror"]);
    contract["node_mirror_root"] = "mirror".into();
    initialize(&root, &serde_json::to_vec(&contract).unwrap(), true, OLD).unwrap();
    put(&root, HUMAN, document("main fixture"));
    let mut owners = Vec::new();
    for owner in ["sub-a", "sub-b", "sub-c"] {
        let path = format!("mirror/{owner}/{VERIFIED}");
        let text = document(owner);
        put(&root, &path, &text);
        put(
            &root,
            &format!("mirror/{owner}/.wiki-desk-intake.json"),
            json!({"entries": [[VERIFIED, wiki_desk::shelf::digest(text.as_bytes())]]}).to_string(),
        );
        owners.push((owner, path));
    }
    let shelf = Shelf::open(&root, LockMode::Exclusive).unwrap();
    let cli = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_wiki-desk"));
        command.args(["--local", "--root"]).arg(&root);
        command
    };
    let mut main = cli().args(["sync", "--apply"]).spawn().unwrap();
    let mut reader = cli().arg("status").spawn().unwrap();
    let writers = owners.iter().map(|(owner, _)| {
        let payload = shelf.mirror_payload_sha(owner).unwrap();
        cli().args(["sync", "--apply", "--as", owner, "--request-id", "request-race", "--payload-sha", &payload])
            .spawn().unwrap()
    }).collect::<Vec<_>>();
    drop(shelf);
    assert!(main.wait().unwrap().success());
    assert!(reader.wait().unwrap().success());
    for mut writer in writers {
        assert!(writer.wait().unwrap().success());
    }
    let shelf = Shelf::open(&root, LockMode::Shared).unwrap();
    assert_eq!(shelf.check().unwrap()["ok"], true);
    let receipt: Value = serde_json::from_slice(&read(&root, RECEIPT)).unwrap();
    let receipt = receipt["files"].as_object().unwrap();
    assert_eq!(receipt.keys().filter(|path| path.ends_with(".card.md")).count(), 4);
    for source in std::iter::once(HUMAN).chain(owners.iter().map(|(_, path)| path.as_str())) {
        let card = card_path(source);
        assert_eq!(receipt[&card], wiki_desk::shelf::digest(&read(&root, &card)));
    }
    assert_eq!(String::from_utf8(read(&root, INDEX)).unwrap().matches(".card.md)").count(), 4);
}
