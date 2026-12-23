use agent_runtime_support::serde_json::{self, json, Value};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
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
    put(
        root,
        &path,
        format!("{}\n{fields}{}", &content[..at], &content[at..]),
    );
}

#[test]
fn a_shared_reader_recovers_a_version_one_journal() {
    let scratch = Scratch::new();
    let root = scratch.dir("recovery");
    fs::create_dir(root.join("docs")).unwrap();
    initialize(&root, VALID, true, OLD).unwrap();
    let original = read(&root, INDEX);
    put(&root, INDEX, "interrupted index write");
    chmod(&root, INDEX, 0o644);
    let added_dir = format!("{WIKI}/cards/partial");
    let added = format!("{added_dir}/added.card.md");
    put(&root, &added, "interrupted card write");
    let debris = "__llm-wiki/.wiki-desk-txn-fixture";
    put(&root, debris, "abandoned temporary bytes");
    let journal = format!("{WIKI}/.journal/txn.json");
    put(
        &root,
        &journal,
        json!({
            "version": 1,
            "fingerprint": "interrupted transaction",
            "entries": [
                {"rel": INDEX, "pre": {"kind": "file", "mode": 0o640, "b64": STANDARD.encode(&original)}},
                {"rel": added, "pre": {"kind": "missing"}}
            ],
            "created_dirs": [added_dir]
        }).to_string(),
    );

    let shelf = Shelf::open(&root, LockMode::Shared).unwrap();
    let recovery = shelf.recovery().expect("shared entry recovers the journal");
    assert_eq!(recovery.rolled_back, [INDEX, added.as_str()]);
    assert_eq!(recovery.debris_removed, [debris]);
    assert_eq!(read(&root, INDEX), original);
    assert_eq!(
        fs::metadata(root.join(INDEX)).unwrap().permissions().mode() & 0o777,
        0o640
    );
    for rel in [&journal, &added_dir, &debris.to_owned()] {
        assert!(!root.join(rel).exists(), "{rel}");
    }
    let cache = br#"{"v":1}"#;
    shelf.replace_cache(cache).unwrap();
    assert_eq!(shelf.read_cache().unwrap().unwrap(), cache);
}

#[test]
fn reconcile_preserves_human_edits_and_replays_the_request() {
    let scratch = Scratch::new();
    let root = scratch.dir("reconcile");
    for (source, title) in [
        (ARCHIVE, "archive"),
        (EDITED, "edited"),
        (HUMAN, "human"),
        (VERIFIED, "verified"),
    ] {
        put(&root, source, document(title));
    }
    initialize(&root, VALID, true, OLD).unwrap();
    let shelf = Shelf::open(&root, LockMode::Exclusive).unwrap();
    let options = |now, request| ReconcileOptions {
        apply: true,
        now,
        owner: Some("main"),
        request,
        ..Default::default()
    };
    for (id, now) in [("request-old", OLD), ("request-edge", BOUNDARY)] {
        shelf
            .reconcile_sources(options(
                now,
                Some(Request {
                    id,
                    payload_sha256: PAYLOAD,
                }),
            ))
            .unwrap();
    }
    let request_dir = root.join(WIKI).join(".requests/main");
    put(&root, &format!("{WIKI}/.requests/main/broken.json"), "{");
    with_human_fields(&root, HUMAN, "review_note: manual");
    with_human_fields(
        &root,
        VERIFIED,
        "verified:\n  by: human:reviewer\n  at: \"2026-10-01T14:15:16Z\"",
    );
    for source in [EDITED, ARCHIVE] {
        let rel = card_path(source);
        let mut body = read(&root, &rel);
        body.extend_from_slice(b"\nHuman text in the body.\n");
        put(&root, &rel, body);
    }
    let edited = read(&root, &card_path(EDITED));
    let verified = read(&root, &card_path(VERIFIED));
    for (path, mode) in [
        (RECEIPT, 0o600),
        (INDEX, 0o660),
        (LOG, 0o640),
        (&card_path(HUMAN), 0o604),
    ] {
        chmod(&root, path, mode);
    }
    for (source, title) in [
        (EDITED, "edited updated"),
        (HUMAN, "human updated"),
        (VERIFIED, "verified updated"),
        (NEW, "new fixture"),
    ] {
        put(&root, source, document(title));
    }
    fs::remove_file(root.join(ARCHIVE)).unwrap();

    let accept = [ARCHIVE.to_owned()];
    let request = Request {
        id: "request-new",
        payload_sha256: PAYLOAD,
    };
    let reconcile = || ReconcileOptions {
        accept_removed: &accept,
        ..options(NOW, Some(request))
    };
    let result = shelf.reconcile_sources(reconcile()).unwrap();
    assert_eq!(result["updated"], json!([HUMAN]));
    assert_eq!(result["reverify"], json!([VERIFIED]));
    assert_eq!(result["protected"], json!([card_path(EDITED)]));
    assert_eq!(result["archived"], json!([ARCHIVE]));
    assert_eq!(shelf.card_files(true).unwrap().sources, [ARCHIVE]);
    assert!(shelf
        .read_card(HUMAN)
        .unwrap()
        .unwrap()
        .contains("review_note: manual"));
    assert_eq!(read(&root, &card_path(VERIFIED)), verified);
    assert_eq!(read(&root, &card_path(EDITED)), edited);
    for (path, mode) in [
        (RECEIPT, 0o600),
        (INDEX, 0o660),
        (LOG, 0o640),
        (&card_path(HUMAN), 0o604),
    ] {
        assert_eq!(
            fs::metadata(root.join(path)).unwrap().permissions().mode() & 0o777,
            mode
        );
    }
    assert!(!request_dir.join("request-old.json").exists());
    assert!(request_dir.join("request-edge.json").is_file());
    assert!(request_dir.join("broken.json").is_file());
    let receipt = read(&root, RECEIPT);
    assert_eq!(
        shelf.reconcile_sources(reconcile()).unwrap()["replayed"],
        true
    );
    let collision = ReconcileOptions {
        request: Some(Request {
            payload_sha256: "other",
            ..request
        }),
        ..reconcile()
    };
    assert!(shelf
        .reconcile_sources(collision)
        .unwrap_err()
        .contains("멱등 키 충돌"));
    assert_eq!(read(&root, RECEIPT), receipt);

    put(&root, INDEX, "Human index.\n");
    put(&root, LOG, "Human log.\n");
    put(&root, HUMAN, document("human updated again"));
    let result = shelf.reconcile_sources(options(NOW, None)).unwrap();
    for path in [INDEX, LOG] {
        assert!(result["protected"]
            .as_array()
            .unwrap()
            .contains(&path.into()));
    }
    shelf.remove_owned(true).unwrap();
    assert_eq!(read(&root, INDEX), b"Human index.\n");
    assert_eq!(read(&root, LOG), b"Human log.\n");
    assert!(!root.join(card_path(NEW)).exists());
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
    assert_eq!(
        shared.authority_for("docs/literal[?].MD").unwrap().role,
        "first"
    );
    assert_eq!(
        shared
            .authority_for("docs/devlog/literal[?].MD")
            .unwrap()
            .role,
        "first"
    );
    assert_eq!(shared.authority_for("docs/nope.md").unwrap().role, "second");
    assert_eq!(
        shared
            .authority_for("mirror/sub-a/docs/add.md")
            .unwrap()
            .role,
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
    assert!(Shelf::open(&root, LockMode::Shared)
        .err()
        .unwrap()
        .contains("발견 2개"));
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
    assert!(shelf
        .remove_owned(true)
        .unwrap_err()
        .contains("receipt 형식 오류"));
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
    let writers = owners
        .iter()
        .map(|(owner, _)| {
            let payload = shelf.mirror_payload_sha(owner).unwrap();
            cli()
                .args([
                    "sync",
                    "--apply",
                    "--as",
                    owner,
                    "--request-id",
                    "request-race",
                    "--payload-sha",
                    &payload,
                ])
                .spawn()
                .unwrap()
        })
        .collect::<Vec<_>>();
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
    assert_eq!(
        receipt
            .keys()
            .filter(|path| path.ends_with(".card.md"))
            .count(),
        4
    );
    for source in std::iter::once(HUMAN).chain(owners.iter().map(|(_, path)| path.as_str())) {
        let card = card_path(source);
        assert_eq!(
            receipt[&card],
            wiki_desk::shelf::digest(&read(&root, &card))
        );
    }
    assert_eq!(
        String::from_utf8(read(&root, INDEX))
            .unwrap()
            .matches(".card.md)")
            .count(),
        4
    );
}
