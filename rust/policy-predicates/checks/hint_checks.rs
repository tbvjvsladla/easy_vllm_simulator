//! Scenario checks of the hint-publisher clauses (HINT_TAG_ACTIVATION_GATE.C1-C6, LAST_GOOD_ROLLBACK_ANCHOR.C3) and of the two
//! ENV_SECRET_KEY_LEDGER clauses this module's predicates own (C1, C3). Nothing here runs Python.
//!   * the real tree: every one of the nine clauses passes;
//!   * negative controls: each mutation below, applied to a copy of the tracked tree, fails the targeted clause with
//!     exactly the expected failure (every occurrence of the anchor replaced; an exact message, or a stated prefix where the message lists findings).
//!
//! One sequential test: the predicates read the repository root from `POLICY_PREDICATES_REPO` and the hint sandbox
//! scopes the process environment.
use policy_predicates::claims::{self, Impl};
use std::path::{Path, PathBuf};
use std::process::Command;

const CLAUSES: [&str; 9] = [
    "HINT_TAG_ACTIVATION_GATE.C1",
    "HINT_TAG_ACTIVATION_GATE.C2",
    "HINT_TAG_ACTIVATION_GATE.C3",
    "HINT_TAG_ACTIVATION_GATE.C4",
    "HINT_TAG_ACTIVATION_GATE.C5",
    "HINT_TAG_ACTIVATION_GATE.C6",
    "LAST_GOOD_ROLLBACK_ANCHOR.C3",
    "ENV_SECRET_KEY_LEDGER.C1",
    "ENV_SECRET_KEY_LEDGER.C3",
];

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn run_clause(clause: &str) -> Option<String> {
    let e = claims::predicates()
        .into_iter()
        .find(|e| e.clause_id == clause)
        .unwrap();
    match e.imp {
        Impl::Ported(f) => f().err().map(|x| format!("{}: {}", x.kind, x.message)),
        Impl::NotPorted(_) => panic!("{clause} is not ported"),
    }
}

fn tracked_copy(dst: &Path) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo())
        .args(["ls-files", "-z"])
        .output()
        .unwrap();
    for rel in String::from_utf8(out.stdout)
        .unwrap()
        .split('\0')
        .filter(|r| !r.is_empty())
    {
        let src = repo().join(rel);
        let meta = match std::fs::symlink_metadata(&src) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if !meta.is_file() {
            continue;
        }
        let d = dst.join(rel);
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
        std::fs::copy(&src, &d).unwrap();
    }
    // the renderer of C4 asks `git ls-files` for the tracked list: the copy is an index-only git tree
    for args in [&["init", "-q"][..], &["add", "-A"][..]] {
        let st = Command::new("git")
            .arg("-C")
            .arg(dst)
            .args(args)
            .output()
            .unwrap();
        assert!(st.status.success(), "fixture git {args:?}");
    }
}

fn scratch(tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("pp-hint-{tag}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => return p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    }
}

/// (id, file, old, new, clause, expected failure prefix)
const MUTATIONS: &[(&str, &str, &str, &str, &str, &str, bool)] = &[
    ("H01-tag-cleanup-strip", "skills/hint-publisher/rust/src/tag.rs", "\"--cleanup=verbatim\",", "", "HINT_TAG_ACTIVATION_GATE.C1",
     "PredicateFailure: a hint tag must be annotated and keep its message verbatim", true),
    ("H02-blocked-draft-published", "skills/hint-publisher/rust/src/tag.rs", "!report.blocked.is_empty()", "false", "HINT_TAG_ACTIVATION_GATE.C2",
     "PredicateFailure: a blocked draft must stop before the tag is created", true),
    ("H03-guidance-removed", "skills/hint-publisher/rust/src/payload.rs", "정답이 아니므로", "그대로 실행하고", "HINT_TAG_ACTIVATION_GATE.C3",
     "PredicateFailure: every payload README must say it is not the answer", false),
    ("H04-sync-carries-catalog", SYNC, "sub_dirty() {", "# carries HINTS.md\nsub_dirty() {", "HINT_TAG_ACTIVATION_GATE.C4",
     "PredicateFailure: sync_to_sub.sh must never carry the catalog or a role marker of its own -- delivery is the render staging", true),
    ("H05-engine-names-relay", "skills/hint-publisher/rust/src/tag.rs", "fn create_tag(",
     "pub const _RELAY: &str = \"relay.py\";\nfn create_tag(", "HINT_TAG_ACTIVATION_GATE.C4",
     "PredicateFailure: skills/hint-publisher/rust/src/tag.rs must never run a remote shell or call sub delivery tooling (relay.py)", true),
    ("H06-push-widening", "skills/hint-publisher/rust/src/tag.rs", "\"--no-follow-tags\",", "\"--no-follow-tags\", \"--follow-tags\",",
     "HINT_TAG_ACTIVATION_GATE.C5", "PredicateFailure: skills/hint-publisher/rust/src/tag.rs must never widen or force a push", false),
    ("H07-empty-approval", "skills/hint-publisher/rust/src/tag.rs", "Approval::Said(words) if words.trim().is_empty()",
     "Approval::Said(words) if words.is_empty()", "HINT_TAG_ACTIVATION_GATE.C6",
     "PredicateFailure: the approval (the user's words or a campaign list) must be judged before a tag is created", true),
    ("H08-engine-hardcodes-url", "skills/hint-publisher/rust/src/catalog.rs", "pub fn derive(", "// see https://github.com/x/y\npub fn derive(",
     "LAST_GOOD_ROLLBACK_ANCHOR.C3", "PredicateFailure: skills/hint-publisher/rust/src/catalog.rs must not hardcode a project remote URL", true),
    ("H09-origin-url-filled", "manifest.template.yaml", "origin_url: \"\"", "origin_url: \"git@example.invalid:x/y.git\"",
     "LAST_GOOD_ROLLBACK_ANCHOR.C3", "PredicateFailure: origin_url must default empty (user-supplied)", true),
    // plan_26112012 M1-② (h90-h92): judged after the delivery, strictly, never on a ray-worker, exit only after the close.
    ("H15-push-transport-exit-in-transaction", SYNC, "        PUSH_TRANSPORT_BLOCKED+=(\"$t\")\n",
     "        PUSH_TRANSPORT_BLOCKED+=(\"$t\"); exit \"$PUSH_TRANSPORT_EXIT\"\n", "HINT_TAG_ACTIVATION_GATE.C4",
     "PredicateFailure: check_sub_push_transport must not end the sync itself -- the block is recorded and the exit comes after the transaction closes", true),
    ("H16-push-transport-not-called", SYNC, "    check_sub_push_transport \"$t\"\n", "", "HINT_TAG_ACTIVATION_GATE.C4",
     "PredicateFailure: the M1-② push-transport judgement must run in each B1 target after verify_checksums (after the delivery)", true),
    ("H17-push-transport-ray-worker-called", SYNC,
     "    if [ \"$mode\" = \"ray-worker\" ]; then\n        echo \"[sync] push-transport($t): not_applicable\"\n        return 0\n    fi\n", "",
     "HINT_TAG_ACTIVATION_GATE.C4",
     "PredicateFailure: a ray-worker sub has no equip tool: check_sub_push_transport must record not_applicable before (instead of) calling it", true),
    ("H18-push-transport-exit-before-close", SYNC, "\nfinalize_remote_transactions\necho \"[sync] 완료. (현재 서브 브랜치:",
     "\nif [ ${#PUSH_TRANSPORT_BLOCKED[@]} -gt 0 ]; then exit \"$PUSH_TRANSPORT_EXIT\"; fi\nfinalize_remote_transactions\necho \"[sync] 완료. (현재 서브 브랜치:",
     "HINT_TAG_ACTIVATION_GATE.C4",
     "PredicateFailure: the M1-② block must end the sync only after finalize_remote_transactions, so the delivered content stays", true),
    // plan_26112012 #4 (K1): envs/.env is never delivered, its correction never opens the file, the main sync only observes; the PAT
    // is read for an https transport only.
    ("K01-sync-corrects-sub-env", SYNC, "    echo \"[sync] env-mode($t): $v\"\n}",
     "    echo \"[sync] env-mode($t): $v\"\n    sub_run \"chmod 600 envs/.env\" </dev/null\n}", "ENV_SECRET_KEY_LEDGER.C1",
     "PredicateFailure: the main sync must only observe and record the sub's envs/.env mode (no chmod, never blocking)", true),
    ("K02-env-dir-delivered", SYNC, "ls-files -z -- .claude CLAUDE.md ", "ls-files -z -- .claude CLAUDE.md envs ", "ENV_SECRET_KEY_LEDGER.C1",
     "PredicateFailure: envs/.env must never be delivered: the transactional source is the index of the named roots and envs/ is none of them", true),
    ("K03-correction-reads-env", "rust/role-contract/src/env_file_mode.rs", "pub fn observe(workspace: &Path) -> EnvFileState {\n",
     "pub fn observe(workspace: &Path) -> EnvFileState {\n    let _ = std::fs::read(workspace.join(ENV_FILE_REL));\n", "ENV_SECRET_KEY_LEDGER.C1",
     "PredicateFailure: the envs/.env correction must never open, write or print the file (fs::read)", true),
    ("K04-token-for-every-transport", "skills/hint-publisher/rust/src/git.rs", "if https {", "if true {", "ENV_SECRET_KEY_LEDGER.C3",
     "PredicateFailure: the PAT (GITHUB_TOKEN) must be read only for an https transport (git.rs)", true),
];

const SYNC: &str = "skills/upstream-version-watch/scripts/sync_to_sub.sh";

#[test]
fn hint_clauses() {
    std::env::set_var("POLICY_PREDICATES_REPO", repo());
    for c in CLAUSES {
        assert_eq!(run_clause(c), None, "{c} passes on the real tree");
    }
    for (id, file, old, new, clause, want, exact) in MUTATIONS {
        let root = scratch(id);
        tracked_copy(&root);
        let path = root.join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(old), "{id}: mutation anchor missing");
        std::fs::write(&path, text.replace(old, new)).unwrap();
        std::env::set_var("POLICY_PREDICATES_REPO", &root);
        let got = run_clause(clause);
        std::env::set_var("POLICY_PREDICATES_REPO", repo());
        let _ = std::fs::remove_dir_all(&root);
        let got = got.unwrap_or_else(|| panic!("{id}: {clause} must fail"));
        if *exact {
            assert_eq!(&got, want, "{id}");
        } else {
            assert!(got.starts_with(want), "{id}: {got}");
        }
    }
}
