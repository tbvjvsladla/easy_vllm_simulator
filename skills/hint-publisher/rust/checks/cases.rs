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
        put(&repo, "output/single/Dockerfile", "FROM scratch\n");
        for step in ["build", "serve"] {
            put(
                &repo,
                &format!("output/single/venv/tiny/{step}.sh"),
                "true\n",
            );
        }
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
    let index = hintlib::read_json(&site.repo.join("hints").join("index.json")).expect("index");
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
    std::fs::remove_file(draft.join("payload/serve/configs/tiny.sh")).expect("fixture file");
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
fn a_benchmark_record_is_a_success_record() {
    let site = Site::new("sweep");
    assert!(!site.make(&[]).0.status.success(), "no record yet");
    let warm = "output/single/benchlog/sweep_live/lite_warm_tiny.json";
    put(&site.repo, warm, r#"{"completed":0}"#);
    assert!(!site.make(&[]).0.status.success(), "no request completed");
    put(&site.repo, warm, r#"{"completed":3}"#);
    let (made, draft) = site.make(&[]);
    assert!(made.status.success(), "{made:?}");
    let doc = hintlib::read(&draft.join("payload/PAYLOAD.json")).expect("payload");
    assert!(doc.contains(warm), "{doc}");

    // The start line can be only in the head part, and the folder can hold another configuration.
    let line = |dtype| {
        format!("Initializing a V1 LLM engine (v9.9.9) with config: dtype={dtype}, quantization=None,\n")
    };
    let run = "output/single/benchlog/sweep_live";
    put(
        &site.repo,
        &format!("{run}/lite_engine_other.log"),
        &line("torch.float16"),
    );
    put(
        &site.repo,
        &format!("{run}/lite_engine_tiny.log"),
        "ready\n",
    );
    put(
        &site.repo,
        &format!("{run}/lite_engine_head_tiny.log"),
        &line("torch.bfloat16"),
    );
    let (_, draft) = site.make(&[]);
    let name = hintlib::read(&draft.join("draft.json")).expect("draft");
    assert!(name.contains("/qbf16-"), "{name}");

    // A failure newer than the benchmark stops the draft.
    put(
        &site.repo,
        "output/single/benchlog/serve_fail_tiny/engine_exited_20990101T000000Z.log",
        "RuntimeError: out of memory\n",
    );
    assert_eq!(site.make(&[]).0.status.code(), Some(2));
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

/// A draft of the invented repository with its writing slots filled.
fn filled(name: &str) -> (Site, PathBuf) {
    let site = Site::new(name);
    site.record_success();
    let (_, draft) = site.make(&[]);
    fill(&draft);
    (site, draft)
}

/// `(exit code, report)` of `check --json`.
fn checked(site: &Site, draft: &Path) -> (Option<i32>, hintlib::Value) {
    let output = site.hint(&["check", &draft.to_string_lossy(), "--json"]);
    let report = hintlib::serde_json::from_slice(&output.stdout).unwrap_or_default();
    (output.status.code(), report)
}

fn blocks(report: &hintlib::Value, kind: &str, text: &str) -> bool {
    report["blocked"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|b| b["kind"] == kind && b.to_string().contains(text))
}

fn append(draft: &Path, file: &str, line: &str) {
    let text = hintlib::read(&draft.join(file)).expect("draft file");
    put(draft, file, &format!("{text}\n{line}\n"));
}

#[test]
fn published_tree_is_the_checked_tree() {
    let (site, draft) = filled("tree");
    put(
        &draft,
        "payload/serve/Dockerfile",
        "FROM example.invalid/base:1\n",
    );
    // A `docker` that changes the draft while the base image is being looked up.
    let journey = draft.join("payload/JOURNEY.md");
    put(
        &site.root,
        "docker.sh",
        &format!(
            "#!/bin/sh\necho 'written during the check' >>'{}'\n",
            journey.display()
        ),
    );
    std::fs::create_dir(site.root.join("bin")).expect("fixture folder");
    // Installed by another process, so this one never holds the program open for writing.
    let installed = Command::new("install")
        .args(["-m", "755"])
        .arg(site.root.join("docker.sh"))
        .arg(site.root.join("bin/docker"))
        .status()
        .expect("install runs");
    assert!(installed.success());
    let path = std::env::join_paths(std::iter::once(site.root.join("bin")).chain(
        std::env::split_paths(&std::env::var_os("PATH").expect("PATH is set")),
    ))
    .expect("PATH");

    let pushed = Command::new(env!("CARGO_BIN_EXE_hint"))
        .arg("push")
        .arg(&draft)
        .args(["--approved", "yes", "--repo"])
        .arg(&site.repo)
        .env_remove("HINT_CLONE_DIR")
        .env("PATH", path)
        .output()
        .expect("hint runs");
    assert!(
        pushed.status.success(),
        "{}",
        String::from_utf8_lossy(&pushed.stderr)
    );
    let written = hintlib::read(&journey).expect("journey");
    assert!(
        written.contains("during the check"),
        "docker was not called"
    );
    let published = git(
        &site.remote,
        &["show", &format!("{}:JOURNEY.md", site.tags())],
    );
    assert!(!published.contains("during the check"), "{published}");
}

#[test]
fn shell_default_exempts_only_the_path_pattern() {
    let (site, draft) = filled("default");
    append(
        &draft,
        "payload/JOURNEY.md",
        "a=${DIR:-/mnt/public} §10.1.2",
    );
    assert_eq!(checked(&site, &draft).0, Some(0));
    for planted in [
        "a=${DIR:-/srv/weights}",
        "a=${IP:-10.1.2.3}",
        "## 10.1.2.3",
        "주소10.1.2.3",
        "a:-/mnt/private",
        "/SRV/WEIGHTS",
    ] {
        let before = hintlib::read(&draft.join("payload/JOURNEY.md")).expect("journey");
        append(&draft, "payload/JOURNEY.md", planted);
        let (code, report) = checked(&site, &draft);
        assert_eq!(code, Some(1), "{planted}: {report}");
        put(&draft, "payload/JOURNEY.md", &before);
    }
}

#[test]
fn unreadable_inputs_do_not_pass() {
    let (site, draft) = filled("unread");
    std::fs::create_dir_all(site.repo.join("envs").join(".env")).expect("a folder cannot be read");
    let (_, report) = checked(&site, &draft);
    assert!(blocks(&report, "leak", "envs"), "{report}");
    std::fs::remove_dir(site.repo.join("envs").join(".env")).expect("fixture folder");
    std::fs::write(
        site.repo.join("envs").join(".env"),
        b"# \xff\nAPI_TOKEN=plantedtokenvalue\n",
    )
    .expect("env with a broken byte");
    append(&draft, "payload/JOURNEY.md", "plantedtokenvalue");
    let (_, report) = checked(&site, &draft);
    assert!(blocks(&report, "leak", "envs/.env"), "{report}");
}

#[test]
fn broken_readme_alone_refuses_the_push() {
    let (site, draft) = filled("readme");
    assert_eq!(checked(&site, &draft).0, Some(0));
    std::fs::write(draft.join("payload/README.md"), b"\xff").expect("broken readme");
    let path = draft.to_string_lossy().into_owned();
    let pushed = site.hint(&["push", &path, "--approved", "yes"]);
    assert_eq!(pushed.status.code(), Some(2));
    assert_eq!(site.tags(), "");
}

#[test]
fn broken_byte_in_a_failure_log_keeps_it_a_failure() {
    let site = Site::new("log");
    site.record_success();
    std::fs::create_dir_all(site.repo.join("output/single/benchlog/serve_fail_tiny"))
        .expect("fixture folder");
    std::fs::write(
        site.repo
            .join("output/single/benchlog/serve_fail_tiny/engine_exited_20210101T000000Z.log"),
        b"\xff\nRuntimeError: out of memory\n",
    )
    .expect("log with a broken byte");
    assert_eq!(site.make(&[]).0.status.code(), Some(2));
    let (made, draft) = site.make(&["--failed"]);
    assert!(made.status.success());
    let readme = hintlib::read(&draft.join("payload/README.md")).expect("readme");
    assert!(readme.contains("RuntimeError: out of memory"), "{readme}");
}

#[test]
fn manifest_path_in_a_shell_default_is_replaced() {
    let site = Site::new("manifest");
    site.record_success();
    put(
        &site.repo,
        "output/single/configs/tiny.sh",
        "DIR=${X:-/srv/weights}\n",
    );
    let (_, draft) = site.make(&[]);
    let script = hintlib::read(&draft.join("payload/serve/configs/tiny.sh")).expect("script");
    assert_eq!(script, "DIR=${X:-/__HINT_NAS_MODEL_DIR__}\n");
}

#[test]
fn secrets_in_defaults_and_commented_lines_are_found() {
    let site = Site::new("spelled");
    site.record_success();
    put(
        &site.repo,
        "output/single/envs/.env.tiny",
        "SERVING_PORT=8999\nVLLM_API_KEY=${VLLM_API_KEY:-zq9defaultkey}\n\
         ADMIN_KEY=zq9commentkey # internal\nOTHER_KEY=${OTHER_KEY}\n",
    );
    put(
        &site.repo,
        "output/single/configs/tiny.sh",
        "echo zq9defaultkey zq9commentkey\n",
    );
    let (_, draft) = site.make(&[]);
    let env = hintlib::read(&draft.join("payload/serve/envs/.env.tiny")).expect("env");
    assert!(
        env.contains("VLLM_API_KEY=${VLLM_API_KEY:-__HINT_SECRET__}")
            && env.contains("ADMIN_KEY=__HINT_SECRET_2__ # internal")
            && env.contains("OTHER_KEY=${OTHER_KEY}"),
        "{env}"
    );
    let script = hintlib::read(&draft.join("payload/serve/configs/tiny.sh")).expect("script");
    assert_eq!(script, "echo __HINT_SECRET__ __HINT_SECRET_2__\n");
    append(&draft, "payload/JOURNEY.md", "zq9commentkey");
    let (_, report) = checked(&site, &draft);
    assert!(blocks(&report, "leak", "JOURNEY.md"), "{report}");

    put(&site.root, "quoted.env", "A=\"a # b\" # c\nB= # d\nC=e#f\n");
    let pairs = hintlib::read_env(&site.root.join("quoted.env")).expect("env");
    let values: Vec<&str> = pairs.iter().map(|(_, v)| v.as_str()).collect();
    assert_eq!(values, ["a # b", "", "e#f"]);
}

#[test]
fn stand_in_keys_and_parts_of_words_stay() {
    let site = Site::new("standin");
    site.record_success();
    put(
        &site.repo,
        "output/single/envs/.env.tiny",
        "SERVING_PORT=8999\nA_KEY=none\nB_KEY=EMPTY\nC_TOKEN=test\nD_KEY=xxxxxx\nE_KEY=plantedkey\n",
    );
    let script = "# return None, latest, empty_cache, xxxxxx, plantedkeys, my_plantedkey\n";
    put(&site.repo, "output/single/configs/tiny.sh", script);
    let (_, draft) = site.make(&[]);
    fill(&draft);
    let carried = hintlib::read(&draft.join("payload/serve/configs/tiny.sh")).expect("script");
    assert_eq!(carried, script);
    let (code, report) = checked(&site, &draft);
    assert_eq!(code, Some(0), "{report}");
}

#[test]
fn attached_and_numeric_secrets_are_replaced_and_block() {
    let site = Site::new("attached");
    site.record_success();
    put(
        &site.repo,
        "output/single/envs/.env.tiny",
        "SERVING_PORT=8999\nA_KEY=zq9attached\nB_KEY=zq9attached-longer\nLONG_KEY=qzjkvwpmbdfg\n\
         SUDO_PASSWORD=48151623\nMAX_TOKEN=32768\nP_KEY=model_dir\n",
    );
    put(
        &site.repo,
        "output/single/configs/tiny.sh",
        "sshpass -pzq9attached key_zq9attached zq9attached_bak zq9attachedtail\n\
         zq9attached-longer xqzjkvwpmbdfg 48151623 32768 /srv/weights model_dir\n",
    );
    let (_, draft) = site.make(&[]);
    fill(&draft);
    let script = hintlib::read(&draft.join("payload/serve/configs/tiny.sh")).expect("script");
    assert_eq!(
        script,
        "sshpass -p__HINT_SECRET__ key___HINT_SECRET__ __HINT_SECRET___bak __HINT_SECRET__tail\n\
         __HINT_SECRET_2__ x__HINT_SECRET_3__ __HINT_SECRET_4__ 32768 \
         /__HINT_NAS_MODEL_DIR__ __HINT_SECRET_5__\n"
    );
    let (code, report) = checked(&site, &draft);
    assert_eq!(code, Some(0), "{report}");
    let journey = hintlib::read(&draft.join("payload/JOURNEY.md")).expect("journey");
    for form in [
        "sshpass -pzq9attached",
        "key_zq9attached",
        "zq9attached_bak",
        "zq9attachedtail",
    ] {
        put(
            &draft,
            "payload/JOURNEY.md",
            &format!("{journey}\n{form}\n"),
        );
        let (_, report) = checked(&site, &draft);
        assert!(blocks(&report, "leak", "JOURNEY.md"), "{form}: {report}");
    }
}

#[test]
fn failed_venv_without_scripts_asks_for_no_script() {
    let site = Site::new("unrecorded");
    site.record_failure();
    for step in ["build", "serve"] {
        std::fs::remove_file(site.repo.join(format!("output/single/venv/tiny/{step}.sh")))
            .expect("fixture script");
    }
    let (_, draft) = site.make(&["--failed"]);
    let readme = hintlib::read(&draft.join("payload/README.md")).expect("readme");
    assert!(!readme.contains("bash venv/"), "{readme}");
    assert_eq!(
        readme
            .matches("쓴 명령이 기록에 남아 있지 않습니다")
            .count(),
        2,
        "{readme}"
    );
    for step in ["build", "serve"] {
        assert!(
            readme.contains(&format!("- `serve/venv/tiny/{step}.sh`: 없음")),
            "{readme}"
        );
    }
}

#[test]
fn carried_env_secrets_become_placeholders_and_block() {
    let site = Site::new("secret");
    site.record_success();
    put(
        &site.repo,
        "output/single/envs/.env.tiny",
        "SERVING_PORT=8999\nHF_TOKEN=plantedsecretvalue\nMAX_TOKEN=4096\n",
    );
    let (_, draft) = site.make(&[]);
    let env = hintlib::read(&draft.join("payload/serve/envs/.env.tiny")).expect("env");
    assert!(
        env.contains("HF_TOKEN=__HINT_SECRET__") && env.contains("MAX_TOKEN=4096"),
        "{env}"
    );
    append(&draft, "payload/JOURNEY.md", "PlantedSecretValue");
    let (_, report) = checked(&site, &draft);
    assert!(blocks(&report, "leak", "JOURNEY.md"), "{report}");
}

#[test]
fn links_are_blocked_and_utf16_is_read() {
    let (site, draft) = filled("link");
    let utf16: Vec<u8> = std::iter::once(0xfeff)
        .chain("secretnickname".encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(draft.join("payload/serve/wide.txt"), utf16).expect("utf16 file");
    let marked = b"\xff\xfesecretnickname";
    std::fs::write(draft.join("payload/serve/marked.txt"), marked).expect("marked file");
    std::fs::write(draft.join("payload/serve/blob.bin"), b"\0\x01").expect("binary file");
    std::os::unix::fs::symlink("/etc/hostname", draft.join("payload/serve/link")).expect("link");
    let (_, report) = checked(&site, &draft);
    assert!(blocks(&report, "leak", "serve/wide.txt"), "{report}");
    assert!(blocks(&report, "leak", "serve/marked.txt"), "{report}");
    assert!(blocks(&report, "leak", "\"serve/link\""), "{report}");
    assert!(
        report["unknown"].to_string().contains("blob.bin"),
        "{report}"
    );
}

#[test]
fn old_tag_names_are_refused() {
    let (site, draft) = filled("grammar");
    let mut doc = hintlib::read_json(&draft.join("draft.json")).expect("draft.json");
    doc["tag"] = "hint/0.18.0/m/gb10".into();
    put(&draft, "draft.json", &hintlib::json_text(&doc));
    assert_eq!(checked(&site, &draft).0, Some(2));
}

#[test]
fn a_foreign_local_tag_stays() {
    let (site, draft) = filled("local");
    let doc = hintlib::read_json(&draft.join("draft.json")).expect("draft.json");
    let tag = doc["tag"].as_str().expect("tag").to_owned();
    // Someone else's tag on the very tree this draft would publish.
    let tree = hintlib::snapshot::Snapshot::take(
        &hintlib::check::Draft::open(&draft).expect("draft"),
        &site.repo,
    )
    .expect("snapshot")
    .tree
    .clone();
    let commit = git(&site.repo, &["commit-tree", &tree, "-m", "someone else's"]);
    git(&site.repo, &["tag", &tag, &commit]);
    let path = draft.to_string_lossy().into_owned();
    assert!(!site
        .hint(&["push", &path, "--approved", "yes"])
        .status
        .success());
    assert!(blocks(&checked(&site, &draft).1, "duplicate-name", &tag));
    assert_eq!(git(&site.repo, &["rev-parse", &tag]), commit);
}

#[test]
fn venv_scripts_are_carried_and_required() {
    let site = Site::new("venv");
    site.record_success();
    let (_, draft) = site.make(&[]);
    let readme = hintlib::read(&draft.join("payload/README.md")).expect("readme");
    for line in [
        "docker build -f Dockerfile",
        "bash venv/tiny/build.sh",
        "bash venv/tiny/serve.sh",
        "모델 받는 곳: <<작성:",
        "`-t` 뒤 이름",
    ] {
        assert!(readme.contains(line), "{readme}");
    }
    // The download command may need the image, so it comes after the build.
    let at = |text: &str| {
        readme
            .find(text)
            .unwrap_or_else(|| panic!("{text}: {readme}"))
    };
    assert!(at("## 빌드") < at("모델 받는 곳:") && at("모델 받는 곳:") < at("## 서빙"));
    std::fs::remove_file(draft.join("payload/serve/venv/tiny/build.sh")).expect("script");
    let (_, report) = checked(&site, &draft);
    assert!(
        blocks(&report, "missing-file", "venv/tiny/build.sh"),
        "{report}"
    );
}

#[test]
fn failure_reason_reaches_the_tag_message() {
    let site = Site::new("reason");
    site.record_failure();
    let (_, draft) = site.make(&["--failed"]);
    fill(&draft);
    let path = draft.to_string_lossy().into_owned();
    assert!(site
        .hint(&["push", &path, "--approved", "yes"])
        .status
        .success());
    let message = git(&site.remote, &["tag", "-l", "--format=%(contents)"]);
    assert!(message.contains("이유: 채움"), "{message}");
}

#[test]
fn two_node_compose_readme_tells_the_receiver_what_to_prepare() {
    let site = Site::new("twonode");
    put(
        &site.repo,
        "output/multi/manifest.yaml",
        "gpu_model: \"Test GPU X\"\nself_role: main\ninterconnect:\n  socket_iface: enpfake0\n  hca_devices: [rocefake0]\n",
    );
    put(
        &site.repo,
        "output/multi/docker-compose.yaml",
        "services:\n  head:\n    image: ${IMAGE_TAG}\n    runtime: nvidia\n",
    );
    put(
        &site.repo,
        "output/multi/envs/.env.tiny",
        "IMAGE_TAG=tiny:1\nSERVING_PORT=8999\nNCCL_SOCKET_IFNAME=enpfake0\nNCCL_IB_HCA=rocefake0\n",
    );
    put(
        &site.repo,
        "output/multi/configs/tiny.yaml",
        "model: /app/models/Org/Tiny-1B\nmax-model-len: 4096\n",
    );
    put(
        &site.repo,
        "output/multi/resolved.json",
        r#"{"vllm_version":"9.9.9"}"#,
    );
    put(
        &site.repo,
        "output/multi/benchlog/serve_fail_tiny/engine_exited_20210101T000000Z.log",
        "RuntimeError: out of memory\n",
    );
    let readme = || {
        let output = site.hint(&[
            "make",
            "--config",
            "tiny",
            "--topology",
            "multi",
            "--failed",
        ]);
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let draft = text.lines().rev().find_map(|l| l.strip_prefix("DRAFT "));
        let draft = PathBuf::from(draft.unwrap_or_else(|| panic!("{output:?}")));
        hintlib::read(&draft.join("payload/README.md")).expect("readme")
    };
    let without = readme();
    for line in [
        "`serve/envs/.env.tiny`의 `IMAGE_TAG`",
        "두 번째 노드에도 같은 이름의 이미지",
        "docker info | grep -i runtimes",
        "capabilities: [gpu]",
        "/v1/completions",
        "--profile master down",
        "--profile slave down",
        "워커 쪽 로그: 메인에서 찾지 못함",
        "### 값만 옮긴 것",
        "__HINT_HCA__",
        "__HINT_NIC__",
    ] {
        assert!(without.contains(line), "{line}: {without}");
    }
    put(
        &site.repo,
        "output/multi/benchlog/serve_fail_tiny/slave_measured.log",
        "Application startup complete\n",
    );
    put(
        &site.repo,
        "output/multi/docker-compose.yaml",
        "services:\n  head:\n    image: ${IMAGE_TAG}\n",
    );
    let with = readme();
    assert!(
        with.contains("담지 않음(`benchlog/serve_fail_tiny/slave_measured.log`)")
            && !with.contains("runtimes"),
        "{with}"
    );
}

#[test]
fn an_online_quantization_names_the_served_weights_not_the_stored_precision() {
    let site = Site::new("online-quant");
    put(
        &site.repo,
        "hints/vocab.json",
        r#"{"hw":{"gpux":["Test GPU X"]},"quant":{"bf16":["none"],"fp8":["fp8"]},"kv":{"auto":["auto"]}}"#,
    );
    // An unquantized checkpoint on this host: config.json without quantization_config.
    put(&site.root, "weights/Org/Tiny-1B/config.json", r#"{"torch_dtype":"bfloat16"}"#);
    put(
        &site.repo,
        "output/single/.env",
        &format!("NAS_MODEL_PATH={}\n", site.root.join("weights").to_string_lossy()),
    );
    site.record_success();
    let (_, draft) = site.make(&[]);
    let name = hintlib::read(&draft.join("draft.json")).expect("draft");
    assert!(name.contains("/qbf16-"), "served as stored: {name}");

    put(
        &site.repo,
        "output/single/configs/tiny.yaml",
        "model: /app/models/Org/Tiny-1B\nmax-model-len: 4096\nquantization: fp8\n",
    );
    let (_, draft) = site.make(&[]);
    let name = hintlib::read(&draft.join("draft.json")).expect("draft");
    assert!(name.contains("/qfp8-"), "quantized while loading: {name}");
}
