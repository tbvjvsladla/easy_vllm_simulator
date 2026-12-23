//! Exercise the native manifest gate's command line and supported YAML inputs.

#[path = "common.rs"]
mod common;
use role_contract::manifest_gate::BranchProbe;
use role_contract::manifest_gate_cli::{execute, parse_exact};
use role_contract::pyprofile::{with_profile, TextProfile};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use sweep_stop::manifest_contract::{choose_route, Environment, Route};

fn bytes(items: &[&str]) -> Vec<Vec<u8>> {
    items.iter().map(|item| item.as_bytes().to_vec()).collect()
}

fn environment(owner: Option<&Path>, variables: &[(&str, &str)]) -> Environment {
    Environment {
        owner: owner.map(Path::to_path_buf),
        observer: None,
        text_variables: variables
            .iter()
            .map(|(name, value)| (name.to_string(), value.as_bytes().to_vec()))
            .collect(),
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("manifest-contract-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

// ── grammar and routes ──────────────────────────────────────────────────────────────────

#[test]
fn exact_grammar_accepts_only_the_handled_shapes() {
    let handled: [&[&str]; 6] = [
        &["--topology", "single", "--repo", "/r", "--require-flag"],
        &[
            "--require-flag",
            "--repo",
            "/r",
            "--topology",
            "multi",
            "--json",
        ],
        &["--topology", "single"],
        &["--repo", ""],
        &["--repo", "relative dir/x"],
        &[],
    ];
    for shape in handled {
        assert!(
            parse_exact(&bytes(shape)).is_some(),
            "native shape {shape:?}"
        );
    }
    let legacy: [&[&str]; 16] = [
        &["-h"],
        &["--help"],
        &["--self-test"],
        &["--topology=single"],
        &["--topo", "single"],
        &["--topology", "bogus"],
        &["--topology"],
        &["--repo"],
        &["--topology", "single", "--topology", "single"],
        &["--json", "--json"],
        &["--require-flag", "--require-flag"],
        &["--repo", "-x"],
        &["--repo", "-5"],
        &["--repo", "a", "--repo", "b"],
        &["extra"],
        &["--bogus"],
    ];
    for shape in legacy {
        assert!(
            parse_exact(&bytes(shape)).is_none(),
            "legacy shape {shape:?}"
        );
    }
    let request =
        parse_exact(&bytes(&["--json", "--repo", "r", "--topology", "multi"])).expect("shape");
    assert_eq!(request.topology, Some("multi"));
    assert_eq!(request.repo, b"r".to_vec());
    assert!(request.json && !request.require_flag);
    assert_eq!(parse_exact(&[]).expect("empty").repo, b".".to_vec());
}

#[test]
fn every_shape_and_every_source_takes_the_native_route() {
    let dir = scratch("routes");
    let launcher = dir.join("manifest_contract.sh");
    std::fs::write(&launcher, b"#!/bin/sh\nexit 99\n").unwrap();
    let owner = |path: &Path| path.as_os_str().as_bytes().to_vec();
    for (shape, env) in [
        (
            bytes(&["--topology", "single", "--repo", "/r", "--require-flag"]),
            environment(Some(&launcher), &[("LC_ALL", "C.UTF-8")]),
        ),
        (bytes(&["-h"]), environment(Some(&launcher), &[])),
        (bytes(&["--self-test"]), environment(Some(&launcher), &[])),
        (
            bytes(&["--topology", "single"]),
            environment(Some(&launcher), &[("PYTHONIOENCODING", "latin-1")]),
        ),
    ] {
        assert_eq!(
            choose_route(&shape, &env, &owner(&launcher)),
            Route::NativeCurrentSource
        );
        assert_eq!(
            choose_route(&shape, &env, &owner(&dir.join("missing.py"))),
            Route::NativeCurrentSource
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_attached_repo_option_preserves_native_path_bytes() {
    struct RepoProbe(Vec<u8>);

    impl BranchProbe for RepoProbe {
        fn branch(&mut self, repo: &[u8]) -> Option<String> {
            self.0 = repo.to_vec();
            Some("single-node".into())
        }
    }

    let root = scratch("native-repo");
    let repo = root.join(std::ffi::OsStr::from_bytes(b"repo-\xff"));
    let manifest = repo.join("output/single/manifest.yaml");
    std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    std::fs::write(&manifest, "topology: single\n").unwrap();
    let mut option = b"--repo=".to_vec();
    option.extend_from_slice(repo.as_os_str().as_bytes());
    let mut probe = RepoProbe(Vec::new());
    let (mut input, mut out, mut err) = (std::io::empty(), Vec::new(), Vec::new());
    let mut io = sweep_stop::cli::Streams::new(
        &mut input,
        &mut out,
        &mut err,
        sweep_stop::stdout::StdoutProfile::default(),
    );
    sweep_stop::manifest_contract::run(
        &[std::ffi::OsString::from_vec(option), "--json".into()],
        &environment(Some(&root.join("manifest_contract.sh")), &[]),
        &mut io,
        &mut probe,
    );
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(probe.0, repo.as_os_str().as_bytes());
    assert!(err.is_empty(), "{err:?}");
    let doc = agent_runtime_support::json::wire::from_stdin(&out).unwrap();
    let answer = agent_runtime_support::json::wire::Record::decode(doc.root());
    let reported = answer.get("manifest_path").unwrap().text().unwrap();
    assert_eq!(
        reported.to_os_bytes().unwrap(),
        manifest.as_os_str().as_bytes()
    );
}

// ── the frozen ORIGINAL190 capture ──────────────────────────────────────────────────────

struct NoGit;

impl BranchProbe for NoGit {
    fn branch(&mut self, _repo: &[u8]) -> Option<String> {
        None
    }
}

/// The deep-nesting rows recurse about a thousand containers deep; the executable runs on a large stack (`on_large_stack`), so do the checks that
/// call the library directly: the debug build of a 2 MiB test thread has no room for a thousand levels of the YAML loader plus the JSON model.
fn on_big_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(work)
        .expect("thread")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn run_manifest(yaml: &str, json: bool) -> role_contract::manifest_gate_cli::Answer {
    let yaml = yaml.to_string();
    on_big_stack(move || run_manifest_inner(&yaml, json))
}

fn run_manifest_inner(yaml: &str, json: bool) -> role_contract::manifest_gate_cli::Answer {
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = scratch(&format!("structure-{run}"));
    std::fs::create_dir_all(dir.join("output/single")).unwrap();
    std::fs::write(dir.join("output/single/manifest.yaml"), yaml).unwrap();
    let mut args = vec!["--topology", "single", "--repo", dir.to_str().unwrap()];
    if json {
        args.push("--json");
    }
    let request = parse_exact(&bytes(&args)).expect("exact shape");
    let profile =
        TextProfile::from_environment(&|name| (name == "LC_ALL").then(|| b"C.UTF-8".to_vec()))
            .expect("UTF-8 profile");
    let answer = with_profile(&profile, || {
        execute(&request, b"/owner/manifest_contract.py", &mut NoGit)
    })
    .unwrap_or_else(|unsupported| panic!("answered, got {unsupported:?}"));
    let _ = std::fs::remove_dir_all(&dir);
    answer
}

const VALID: &str = "terraforming: {complete: true, branch_verified: true}\ntopology: single\ngpus_per_node: 1\nmodel_source: managed\n";
fn nested_manifest(open: &str, close: &str, depth: usize) -> String {
    let mut text = format!("{VALID}x0: &a0 {open}1{close}\n");
    for level in 1..=depth {
        text.push_str(&format!(
            "x{level}: &a{level} {open}*a{}{close}\n",
            level - 1
        ));
    }
    text.push_str(&format!("custom_model_paths: *a{depth}\n"));
    text
}

/// Contract of the common YAML reader (`agent_runtime_support::yaml`, YAML 1.2 core) as the manifest gate sees it: what PyYAML
/// turned into timestamps, bytes, sets, cycles, NaNs and duplicate-key overwrites is either plain text or a parse failure
/// (exit 2, `manifest 파싱 실패`). These replace the PyYAML-object recordings that the reader no longer produces.
#[test]
fn a_manifest_the_reader_cannot_hold_is_a_parse_failure_with_exit_2() {
    let refused = [
        format!("{VALID}nodes: [{{role: !!binary aGk=}}]\n"),
        format!("{VALID}x: !!set {{a, b}}\n"),
        format!("{VALID}x: !!omap [a: 1]\n"),
        format!("{VALID}x: !!python/object/apply:os.system [echo]\n"),
        format!("{VALID}gpus_per_node: .nan\n"),
        format!("{VALID}x: .inf\n"),
        format!("{VALID}topology: multi\n"),
        format!("{VALID}custom_model_paths: &d {{a: *d}}\n"),
        format!("{VALID}? [1, 2]\n: x\n"),
        format!("{VALID}---\nb: 2\n"),
        format!("{VALID}nodes: [\n"),
    ];
    for yaml in &refused {
        let answer = run_manifest(yaml, false);
        let stderr = answer
            .stderr
            .as_ref()
            .and_then(|text| text.as_str())
            .unwrap_or_default();
        assert_eq!(answer.status, 2, "{yaml:?}: {stderr}");
        assert!(
            stderr.starts_with("manifest 파싱 실패: "),
            "{yaml:?}: {stderr}"
        );
    }
}

/// A flat anchor chain whose last alias would stand deeper than the reader's nesting cap is refused by the reader, with and
/// without `--json`, the same way as any manifest it cannot hold (it never reaches the encoder); a chain that fits passes.
#[test]
fn an_alias_chain_deeper_than_the_reader_cap_is_a_parse_failure_with_exit_2() {
    for json in [false, true] {
        let answer = run_manifest(&nested_manifest("[", "]", 1100), json);
        let stderr = answer
            .stderr
            .as_ref()
            .and_then(|text| text.as_str())
            .unwrap_or_default();
        assert!(
            !answer.crashed && answer.status == 2,
            "json={json}: {stderr}"
        );
        assert!(
            stderr.starts_with("manifest 파싱 실패: ") && stderr.contains("nesting"),
            "json={json}: {stderr}"
        );
    }
    assert_eq!(
        run_manifest(&nested_manifest("[", "]", 100), false).status,
        0
    );
}

#[test]
fn a_date_is_text_for_the_gate_and_for_json() {
    let yaml =
        format!("{VALID}nodes: [{{role: 2026-11-08}}]\ncustom_model_paths: {{2026-11-08: x}}\n");
    assert_eq!(run_manifest(&yaml, false).status, 0);
    assert_eq!(run_manifest(&yaml, true).status, 0);
}
