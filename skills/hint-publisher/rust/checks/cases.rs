//! The commands against a small invented repository and a local bare remote.
//! `docker` is used when present; the invented image is never looked up (venv plane).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn put(root: &Path, path: &str, text: &str) {
    hintlib::write(&root.join(path), text).expect("fixture is writable");
}

struct Site {
    root: PathBuf,
    repo: PathBuf,
    remote: PathBuf,
}

impl Site {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "hint-case-{name}-{}-{}",
            std::process::id(),
            hintlib::now()
        ));
        let (repo, remote) = (root.join("work"), root.join("remote.git"));
        std::fs::create_dir_all(&repo).expect("temp folder");
        git(&root, &["init", "-q", "--bare", "remote.git"]);
        git(&repo, &["init", "-q", "-b", "hint"]);
        git(&repo, &["config", "user.name", "Real Person"]);
        git(&repo, &["config", "user.email", "person@example.org"]);
        put(&repo, "README.md", "guide\n");
        git(&repo, &["add", "README.md"]);
        git(&repo, &["commit", "-qm", "guide"]);
        git(
            &repo,
            &["remote", "add", "origin", &remote.to_string_lossy()],
        );
        git(&repo, &["push", "-q", "origin", "hint"]);

        put(&repo, ".claude/pii_terms.txt", "secretnickname\n");
        put(&repo, "hints/.central_authority", "");
        put(
            &repo,
            "hints/vocab.json",
            r#"{"hw":{"gpux":["Test GPU X"]},"quant":{"bf16":["none"]},"kv":{"auto":["auto"]}}"#,
        );
        put(
            &repo,
            "output/single/manifest.yaml",
            "gpu_model: \"Test GPU X\"\nself_role: main\nnas_model_path: /srv/weights\n",
        );
        put(
            &repo,
            "output/single/resolved.json",
            r#"{"vllm_version":"9.9.9"}"#,
        );
        put(&repo, "output/single/requirements.txt", "aiohttp\n");
        put(&repo, "output/single/.env", "NAS_MODEL_PATH=/srv/weights\n");
        put(
            &repo,
            "output/single/envs/.env.tiny",
            "SERVING_PORT=8999\nSERVING_MODEL_NAME=tiny\n",
        );
        put(
            &repo,
            "output/single/configs/tiny.yaml",
            "model: /app/models/Org/Tiny-1B\nmax-model-len: 4096\n",
        );
        put(
            &repo,
            "output/single/configs/tiny.sh",
            "vllm serve --config \"/app/configs/tiny.yaml\"\n",
        );
        Self { root, repo, remote }
    }

    fn record_success(&self) {
        put(
            &self.repo,
            "output/single/benchlog/lite_publish/tiny_20200101T000000Z/lite_warm_tiny.json",
            r#"{"completed":3}"#,
        );
    }

    fn record_failure(&self) {
        put(
            &self.repo,
            "output/single/benchlog/serve_fail_tiny/engine_exited_20210101T000000Z.log",
            "RuntimeError: out of memory\n",
        );
    }

    fn hint(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_hint"))
            .args(args)
            .args(["--repo", &self.repo.to_string_lossy()])
            .env_remove("HINT_CLONE_DIR")
            .output()
            .expect("hint runs")
    }

    fn make(&self, extra: &[&str]) -> (Output, PathBuf) {
        let output = self.hint(&[&["make", "--config", "tiny", "--plane", "venv"], extra].concat());
        let text = String::from_utf8_lossy(&output.stdout);
        let draft = text
            .lines()
            .rev()
            .find_map(|l| l.strip_prefix("DRAFT "))
            .unwrap_or("")
            .into();
        (output, draft)
    }

    fn tags(&self) -> String {
        git(&self.remote, &["tag", "-l"])
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.root) {
            eprintln!("temp folder left behind: {e}");
        }
    }
}

fn fill(draft: &Path) {
    for file in ["payload/README.md", "payload/JOURNEY.md"] {
        let text = hintlib::read(&draft.join(file)).expect("draft file");
        let filled: String = text
            .lines()
            .map(|l| {
                l.split_once("<<작성:")
                    .map_or_else(|| format!("{l}\n"), |(head, _)| format!("{head}채움\n"))
            })
            .collect();
        put(draft, file, &filled);
    }
}

#[test]
fn draft_is_pushed_once_with_approval_and_listed() {
    let site = Site::new("push");
    site.record_success();
    let (made, draft) = site.make(&[]);
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let env = hintlib::read(&draft.join("payload/serve/.env")).expect("env is carried");
    assert_eq!(env, "NAS_MODEL_PATH=/__HINT_NAS_MODEL_DIR__\n");

    let path = draft.to_string_lossy().into_owned();
    let approved = ["push", &path, "--approved", "yes"];
    assert!(!site.hint(&approved).status.success(), "open writing slots");
    fill(&draft);
    assert!(!site.hint(&["push", &path]).status.success(), "no approval");
    assert_eq!(site.tags(), "");

    let pushed = site.hint(&approved);
    assert!(
        pushed.status.success(),
        "{}",
        String::from_utf8_lossy(&pushed.stderr)
    );
    let tag = "hint/9.9.9/tiny-1b/gpux-1g1n-main-native-bare/qunknown-len4096-kvauto";
    assert_eq!(site.tags(), tag);
    assert_eq!(
        git(&site.remote, &["log", "-1", "--format=%an", tag]),
        "easy-vllm-simulator"
    );
    assert!(
        site.hint(&approved).status.success(),
        "the same content only refreshes the list"
    );
    let index = hintlib::read_json(&site.repo.join("hints/index.json")).expect("index");
    assert_eq!(index["hints"][0]["verdict"], "lite(기동 가능)");

    let (_, again) = site.make(&[]);
    let doc = hintlib::read_json(&again.join("draft.json")).expect("draft.json");
    assert!(doc["tag"]
        .as_str()
        .is_some_and(|t| t.starts_with(&format!("{tag}-t"))));
}

#[test]
fn planted_leak_and_missing_file_block() {
    let site = Site::new("block");
    site.record_success();
    let (_, draft) = site.make(&[]);
    let journey = hintlib::read(&draft.join("payload/JOURNEY.md")).expect("journey");
    put(
        &draft,
        "payload/JOURNEY.md",
        &format!("{journey}\nSecretNickname at 10.1.2.3\n"),
    );
    std::fs::remove_file(draft.join("payload/serve/requirements.txt")).expect("fixture file");
    let checked = site.hint(&["check", &draft.to_string_lossy(), "--json"]);
    assert_eq!(checked.status.code(), Some(1));
    let report: hintlib::Value =
        hintlib::serde_json::from_slice(&checked.stdout).expect("json report");
    let kinds: Vec<&str> = report["blocked"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b["kind"].as_str())
        .collect();
    assert!(
        kinds.contains(&"leak") && kinds.contains(&"missing-file"),
        "{report}"
    );
    assert!(
        !report.to_string().contains("10.1.2.3"),
        "values are masked"
    );
}

#[test]
fn newest_failure_needs_the_failed_flag() {
    let site = Site::new("failed");
    site.record_success();
    site.record_failure();
    assert_eq!(site.make(&[]).0.status.code(), Some(2));
    let (made, draft) = site.make(&["--failed"]);
    assert!(made.status.success());
    let readme = hintlib::read(&draft.join("payload/README.md")).expect("readme");
    assert!(
        readme.lines().take(4).any(|l| l.starts_with("서빙 실패")),
        "{readme}"
    );
}

#[test]
fn compose_and_dockerfile_references() {
    let vars = [("NAME".to_owned(), "cell".to_owned())];
    assert_eq!(
        hintlib::compose::expand("envs/.env.${NAME:-default}", &vars),
        "envs/.env.cell"
    );
    assert_eq!(
        hintlib::compose::copy_sources("COPY --chown=a r.txt p/ /tmp/\nCOPY --from=b /x /y\n"),
        ["r.txt", "p/"]
    );
    assert_eq!(
        hintlib::compose::base_images("ARG V=1\nFROM a:${V} AS b\nFROM b\n"),
        ["a:1"]
    );
}

#[test]
fn tag_name_grammar_generations() {
    for (tag, expected) in [
        ("hint/0.18.0/m/gb10-1g1n-sub-native/qmxfp4-len1-kvfp8", "v7"),
        (
            "hint/0.18.0/m/gb10-1g1n-sub-native/qfp8-len1-kvfp8-plemmap-specoff-eager",
            "v6",
        ),
        ("hint/0.18.0/m/gb10-main-native/qfp8", "legacy-5seg-node"),
        ("hint/0.18.0/m/gb10-native/qfp8", "legacy-5seg"),
        ("hint/0.18.0/m/gb10", "legacy-4seg"),
    ] {
        assert_eq!(hintlib::name::grammar(tag), expected, "{tag}");
    }
}
