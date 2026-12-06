//! `bb_host identity` — the command line of `node_identity.sh --resolve [--repo PATH] [--node-id SLUG]`: the node id of a
//! repository, resolved by the single owner `role_contract::identity` (an explicit `--node-id` first, then the manifest's
//! `self_role`, then its only `role: main`; no hostname fallback). One slug line on stdout; the reason on stderr.
//!
//! `--self-test` is the launcher's reachability check (the executable runs, the slug scheme and the fail-loud answer are
//! the owner's); the manifest cases are the contract checks `checks/node_identity_contract.rs`.
use super::common::{self, Assets};
use role_contract::identity::{self, Profile};
use std::path::PathBuf;

pub struct Args {
    pub repo: Option<String>,
    pub node_id: Option<String>,
    pub self_test: bool,
}

/// Exit 0 = resolved · 1 = fail-loud (the reason is on stderr).
pub fn run(a: Args) -> i32 {
    if a.self_test {
        return self_test();
    }
    let repo = match a.repo.filter(|r| !r.is_empty()) {
        Some(r) => Some(PathBuf::from(r)),
        None => Assets::locate().ok().and_then(|assets| assets.repo()),
    };
    if repo.is_none() && a.node_id.as_deref().is_none_or(str::is_empty) {
        eprintln!("[node-identity] FAIL: 레포 루트 파생 실패 — --repo 로 명시하라.");
        return 1;
    }
    match common::node_id(repo.as_deref(), a.node_id.as_deref()) {
        Some(id) => {
            println!("{id}");
            0
        }
        None => 1,
    }
}

fn self_test() -> i32 {
    let missing = std::env::temp_dir().join(format!(
        "node-identity-selftest-absent-{}",
        std::process::id()
    ));
    let cases: [(&str, bool); 3] = [
        ("슬러그 스킴 적합", identity::valid_slug(b"sub2")),
        (
            "슬러그 스킴 위반 거부",
            !identity::valid_slug(b"Spark-A73E"),
        ),
        (
            "없는 repo → fail-loud",
            !missing.exists() && {
                use std::os::unix::ffi::OsStrExt;
                identity::resolve(missing.as_os_str().as_bytes(), Profile::C).status == 1
            },
        ),
    ];
    let mut failed = false;
    for (name, ok) in cases {
        println!("  {} {name}", if ok { "ok  " } else { "FAIL" });
        failed |= !ok;
    }
    println!(
        "[node-identity] --self-test {}",
        if failed { "FAIL" } else { "PASS" }
    );
    i32::from(failed)
}
