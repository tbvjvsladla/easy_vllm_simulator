//! The repository inputs of the delivered crates, derived from their sources (plan_26120905 X1·X2).
//!
//! The render delivers whole crates. What those crates read from the rest of the repository is declared at the reading
//! site as a `role_contract::repo_input::RepoInput`; this module scans the delivered crates and returns
//! - the inputs to deliver: every `RepoInput::runtime(…)` and every `include_*!` target outside the crate (a compile-time
//!   input), each checked to be tracked and outside any main-plane crate;
//! - the plain repository path literals that are neither declared nor under the output channel, for the gate that runs
//!   once the tree is rendered ([`undelivered_literals`]): such a literal names a file the sub would not have.
//!
//! No list here names an input; the crates say what they read.

use super::{main_only_crate_dirs, sys, Res};
use role_contract::repo_input::{include_target, is_path_shaped, scan, Site, OUTPUT_CHANNEL};
use std::collections::BTreeSet;

/// One finding of the scan, for the failure message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub source: String,
    pub line: usize,
    pub path: String,
}

/// The scan of the delivered crates.
#[derive(Clone, Debug, Default)]
pub struct Closure {
    /// Repository-relative files to deliver (directories expanded to their tracked files), sorted.
    pub inputs: Vec<String>,
    /// Plain tracked path literals outside the crates, not declared (checked against the rendered tree by the gate).
    pub plain: Vec<Finding>,
}

/// A tracked file set with its directory prefixes, for exact file and directory matches.
pub struct Tracked {
    files: BTreeSet<String>,
    dirs: BTreeSet<String>,
}

impl Tracked {
    pub fn new(list: &[String]) -> Self {
        let mut files = BTreeSet::new();
        let mut dirs = BTreeSet::new();
        for f in list {
            files.insert(f.clone());
            let mut acc = String::new();
            let parts: Vec<&str> = f.split('/').collect();
            for p in &parts[..parts.len().saturating_sub(1)] {
                if !acc.is_empty() {
                    acc.push('/');
                }
                acc.push_str(p);
                dirs.insert(acc.clone());
            }
        }
        Tracked { files, dirs }
    }
    pub fn is_file(&self, rel: &str) -> bool {
        self.files.contains(rel)
    }
    /// A tracked file, or a tracked directory (with or without a trailing `/`).
    pub fn names(&self, rel: &str) -> bool {
        let r = rel.trim_end_matches('/');
        self.files.contains(r) || self.dirs.contains(r)
    }
    /// The tracked files a file or directory path stands for.
    pub fn expand(&self, rel: &str) -> Vec<String> {
        let r = rel.trim_end_matches('/');
        if self.files.contains(r) {
            return vec![r.to_string()];
        }
        let pre = format!("{r}/");
        self.files.range(pre.clone()..).take_while(|f| f.starts_with(&pre)).cloned().collect()
    }
    /// The tracked `.rs` files under a crate directory (`<dir>/`).
    fn sources(&self, crate_dir: &str) -> Vec<String> {
        self.expand(crate_dir).into_iter().filter(|f| f.ends_with(".rs") && !f.contains("/target/")).collect()
    }
}

/// The directories (`<dir>/`) of the delivered crates: every tracked `Cargo.toml` under `roots` whose crate is not
/// main-plane.
pub fn delivered_crate_dirs(repo: &str, roots: &[String], tracked: &Tracked) -> Res<Vec<String>> {
    let mut manifests: Vec<String> = Vec::new();
    for root in roots {
        for f in tracked.expand(root) {
            if f.ends_with("/Cargo.toml") && !f.contains("/target/") {
                manifests.push(f);
            }
        }
    }
    manifests.sort();
    manifests.dedup();
    let main_only = main_only_crate_dirs(repo, &manifests)?;
    Ok(manifests
        .into_iter()
        .map(|m| m[..m.len() - "Cargo.toml".len()].to_string())
        .filter(|d| !main_only.contains(d))
        .collect())
}

/// Scan the delivered crates (`crates` from [`delivered_crate_dirs`]) of the repository at `repo`. A crate under one of the
/// `compile_only` prefixes goes to the sub only to be compiled (a library dependency whose owner skill this sub does not run):
/// its compile-time includes are delivered, its declarations are still checked, but its runtime inputs and plain literals are
/// not collected — its code never runs there.
pub fn repo_input_closure(repo: &str, crates: &[String], compile_only: &[String], tracked: &Tracked) -> Res<Closure> {
    let all_manifests: Vec<String> = tracked.files.iter().filter(|f| f.ends_with("/Cargo.toml")).cloned().collect();
    let main_crates = main_only_crate_dirs(repo, &all_manifests)?;
    let in_main = |p: &str| main_crates.iter().any(|d| p.starts_with(d.as_str()));
    let in_crates = |p: &str| crates.iter().any(|d| p.starts_with(d.as_str()));
    let mut inputs: BTreeSet<String> = BTreeSet::new();
    let mut plain: Vec<Finding> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for c in crates {
        let runs = !compile_only.iter().any(|p| c.starts_with(p.as_str()));
        for src in tracked.sources(c) {
            let body = std::fs::read_to_string(format!("{repo}/{src}"))
                .map_err(|e| sys(format!("[render] FAIL: 배달 크레이트 소스를 읽지 못했다 — {src}: {e}")))?;
            for lit in scan(&body) {
                let at = |p: &str| format!("{src}:{} {p}", lit.line);
                match lit.site {
                    Site::Include => match include_target(&src, &lit.text) {
                        Some(t) if !tracked.is_file(&t) => errors.push(format!("include 대상이 추적물이 아니다: {}", at(&t))),
                        Some(t) if in_main(&t) => errors.push(format!("include 대상이 main 평면 크레이트 안이다: {}", at(&t))),
                        Some(t) => {
                            if !in_crates(&t) {
                                inputs.insert(t);
                            }
                        }
                        None => errors.push(format!("include 대상이 저장소 밖이다: {}", at(&lit.text))),
                    },
                    Site::Runtime | Site::MainOnly if !is_path_shaped(&lit.text) || !tracked.names(&lit.text) => {
                        errors.push(format!("RepoInput 선언이 추적물을 가리키지 않는다: {}", at(&lit.text)))
                    }
                    Site::Runtime if in_main(&lit.text) => {
                        errors.push(format!("RepoInput::runtime 이 main 평면 크레이트를 가리킨다: {}", at(&lit.text)))
                    }
                    Site::Runtime if !runs => {}
                    Site::Runtime => {
                        for f in tracked.expand(&lit.text) {
                            if !in_crates(&f) {
                                inputs.insert(f);
                            }
                        }
                    }
                    Site::MainOnly => {}
                    // A human installs it on the node from the permission staging: neither delivered nor a repo input.
                    Site::NodeInstalled => {}
                    Site::Plain => {
                        if runs
                            && is_path_shaped(&lit.text)
                            && tracked.names(&lit.text)
                            && !lit.text.starts_with(OUTPUT_CHANNEL)
                            && !in_crates(lit.text.trim_end_matches('/'))
                        {
                            plain.push(Finding { source: src.clone(), line: lit.line, path: lit.text.clone() });
                        }
                    }
                }
            }
        }
    }
    if !errors.is_empty() {
        return Err(sys(format!(
            "[render] FAIL: 배달 크레이트의 저장소 입력 선언이 성립하지 않는다({}건):\n   {}",
            errors.len(),
            errors.join("\n   ")
        )));
    }
    Ok(Closure { inputs: inputs.into_iter().collect(), plain })
}

/// The gate: the plain literals of the closure whose path the rendered tree lacks. Each one names a repository file the
/// sub would not have — declare it at the reading site (`RepoInput::runtime` delivers it, `RepoInput::main_only` says it
/// is the main's alone) or move the code that reads it to a main-plane crate.
pub fn undelivered_literals(closure: &Closure, rendered: &dyn Fn(&str) -> bool) -> Vec<Finding> {
    closure.plain.iter().filter(|f| !rendered(f.path.trim_end_matches('/'))).cloned().collect()
}
