//! The five checks that block a tag.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::compose::{self, read_yaml};
use crate::git::{Git, TOKEN_ENV_FILE_REL};
use crate::payload::{draft_vars, FAILED};
use crate::pii::{matches, GENERIC_PII, SECRETS};
use crate::scrub::{files_below, manifest_values, word_hits};
use crate::{env_file, fail, read_json, serde_json::json, Result, Value};

/// Terms the user never wants published, relative to the workspace.
pub const PII_TERMS_REL: &str = ".claude/pii_terms.txt";

/// A draft read from disk.
pub struct Draft {
    pub dir: PathBuf,
    pub doc: Value,
    pub tag: String,
    pub config: String,
    pub topology: String,
    pub failed: bool,
}

impl Draft {
    /// # Errors
    /// When the folder is not a draft.
    pub fn open(dir: &Path) -> Result<Self> {
        let dir =
            std::path::absolute(dir).or_else(|e| fail(format!("경로를 쓸 수 없습니다: {e}")))?;
        let doc = read_json(&dir.join("draft.json"))?;
        let text = |key: &str| doc[key].as_str().map(str::to_owned);
        let (Some(tag), Some(config), Some(topology)) =
            (text("tag"), text("config"), text("topology"))
        else {
            return fail("draft.json 에 tag, config, topology 가 있어야 합니다.");
        };
        for file in [
            "payload/README.md",
            "payload/JOURNEY.md",
            "payload/PAYLOAD.json",
        ] {
            if !dir.join(file).is_file() {
                return fail(format!("초안에 {file} 이 없습니다."));
            }
        }
        let failed = doc["result"] == FAILED;
        Ok(Self {
            dir,
            doc,
            tag,
            config,
            topology,
            failed,
        })
    }

    pub fn payload(&self) -> PathBuf {
        self.dir.join("payload")
    }

    /// The annotated tag message; its first paragraph is the catalog brief.
    ///
    /// # Errors
    /// When `PAYLOAD.json` cannot be read.
    pub fn message(&self) -> Result<String> {
        let doc = read_json(&self.payload().join("PAYLOAD.json"))?;
        Ok(format!(
            "{}\n",
            doc["summary"].as_str().unwrap_or(&self.tag)
        ))
    }

    pub fn commit_message(&self) -> String {
        format!("hint: {}", self.tag)
    }

    pub fn has_open_slots(&self) -> bool {
        ["README.md", "JOURNEY.md"].iter().any(|f| {
            std::fs::read_to_string(self.payload().join(f)).is_ok_and(|t| t.contains("<<작성:"))
        })
    }
}

/// Where names are looked up and tags are made.
pub struct Site {
    pub workspace: PathBuf,
    /// The workspace, or the separate hint clone of a worker.
    pub git_dir: PathBuf,
    pub remote: String,
}

/// Findings of one check run.
#[derive(Default)]
pub struct Report {
    pub blocked: Vec<Value>,
    pub noted: Vec<Value>,
    pub unknown: Vec<Value>,
    /// The remote already holds this tag with this content.
    pub published: bool,
}

fn finding(kind: &str, location: &str, message: impl Into<String>) -> Value {
    json!({ "kind": kind, "where": location, "message": message.into() })
}

impl Report {
    pub fn to_json(&self) -> Value {
        let result = if self.blocked.is_empty() {
            "pass"
        } else {
            "blocked"
        };
        json!({ "result": result, "blocked": self.blocked, "noted": self.noted, "unknown": self.unknown })
    }
}

/// What the leak search looks for beyond the fixed patterns.
struct Terms {
    /// Whole words from the manifests.
    words: Vec<String>,
    /// Substrings: secrets, git identity and the user's own list, compared without case.
    parts: Vec<(&'static str, String)>,
}

impl Terms {
    fn collect(workspace: &Path, report: &mut Report) -> Self {
        let mut words = Vec::new();
        for topology in ["single", "multi"] {
            let relative = format!("output/{topology}/manifest.yaml");
            if !workspace.join(&relative).is_file() {
                continue;
            }
            match read_yaml(&workspace.join(&relative)) {
                Ok(manifest) => {
                    words.extend(manifest_values(&manifest).into_iter().map(|(_, v)| v))
                }
                Err(e) => report.blocked.push(finding(
                    "leak",
                    &relative,
                    format!("manifest를 읽지 못해 개인 값을 찾을 수 없습니다: {e}"),
                )),
            }
        }
        let mut parts = Vec::new();
        for (key, value) in env_file(&workspace.join(TOKEN_ENV_FILE_REL)) {
            let secret = ["TOKEN", "KEY", "SECRET", "PASSWORD"]
                .iter()
                .any(|w| key.to_uppercase().contains(w));
            if secret && value.len() >= 6 {
                parts.push(("envs/.env의 비밀 값", value));
            }
        }
        let git = Git::new(workspace);
        for (label, key) in [("git 이름", "user.name"), ("git 이메일", "user.email")] {
            if let Some(value) = git
                .try_out(&["config", key])
                .filter(|v| v.len() > 2 && v != crate::tag::SYNTHETIC_NAME)
            {
                parts.push((label, value));
            }
        }
        match std::fs::read_to_string(workspace.join(PII_TERMS_REL)) {
            Ok(text) => {
                let listed = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
                parts.extend(listed.map(|l| ("단어 목록", l.to_owned())));
            }
            Err(e) => report.blocked.push(finding(
                "leak",
                PII_TERMS_REL,
                format!("단어 목록을 읽지 못했습니다({e}). 공개하면 안 되는 말을 한 줄에 하나씩 적어 만드세요. 없으면 빈 파일로 둡니다."),
            )),
        }
        Self { words, parts }
    }

    /// `(line, kind, text)` of every hit in one text.
    fn search(&self, text: &str) -> Vec<(usize, &'static str, String)> {
        let line_of = |at: usize| text[..at].matches('\n').count() + 1;
        let mut hits = Vec::new();
        for (kind, pattern) in GENERIC_PII
            .iter()
            .copied()
            .chain(SECRETS.iter().map(|(n, p)| (*n, p)))
        {
            for (at, found) in matches(pattern, text) {
                if !is_exempt(text, at, kind, found) {
                    hits.push((line_of(at), kind, found.to_owned()));
                }
            }
        }
        for word in &self.words {
            for at in word_hits(text, word) {
                if !is_exempt(text, at, "manifest", word) {
                    hits.push((line_of(at), "manifest의 이름·주소·경로", word.clone()));
                }
            }
        }
        let lower = text.to_lowercase();
        for (kind, part) in &self.parts {
            for (at, _) in lower.match_indices(&part.to_lowercase()) {
                hits.push((lower[..at].matches('\n').count() + 1, *kind, part.clone()));
            }
        }
        hits
    }
}

/// Shell defaults such as `${VAR:-/mnt/models}`, comments repeating them, and section numbers are not personal.
fn is_exempt(text: &str, at: usize, kind: &str, found: &str) -> bool {
    let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let before = &text[line_start..at];
    if kind == "private-ipv4" {
        let lead = before.trim_end();
        return lead.ends_with('§')
            || (!lead.is_empty() && lead.chars().all(|c| c == '#') && before.ends_with(' '));
    }
    if kind != "abs-op-path" && kind != "manifest" {
        return false;
    }
    let before = before.strip_suffix('/').unwrap_or(before);
    before.ends_with(":-")
        || (before.trim_start().starts_with('#') && text.contains(&format!(":-{found}")))
}

fn masked(text: &str) -> String {
    format!("{}…", text.chars().take(4).collect::<String>())
}

fn leaks(draft: &Draft, site: &Site, report: &mut Report) -> Result<()> {
    let terms = Terms::collect(&site.workspace, report);
    let payload = draft.payload();
    let mut texts = vec![
        ("태그 이름".to_owned(), draft.tag.clone()),
        ("태그 본문".to_owned(), draft.message()?),
        ("커밋 메시지".to_owned(), draft.commit_message()),
    ];
    for file in files_below(&payload) {
        let relative = file
            .strip_prefix(&payload)
            .unwrap_or(&file)
            .to_string_lossy()
            .into_owned();
        let bytes = std::fs::read(&file)
            .or_else(|e| fail(format!("읽을 수 없습니다: {relative} ({e})")))?;
        let mut shown = relative.clone();
        for (_, kind, found) in terms.search(&relative) {
            shown = shown.replace(&found, &masked(&found));
            report.blocked.push(finding(
                "leak",
                &shown,
                format!("파일 이름에 {kind}: {}", masked(&found)),
            ));
        }
        texts.push((shown, String::from_utf8_lossy(&bytes).into_owned()));
    }
    for (location, text) in texts {
        let mut hits = terms.search(&text);
        hits.sort();
        hits.dedup();
        for (line, kind, found) in hits {
            report.blocked.push(finding(
                "leak",
                &format!("{location}:{line}"),
                format!("{kind}: {}", masked(&found)),
            ));
        }
    }
    Ok(())
}

fn duplicate(draft: &Draft, site: &Site, report: &mut Report) -> Result<()> {
    let git = Git::authenticated(&site.git_dir, &site.workspace, &site.remote);
    let reference = format!("refs/tags/{}", draft.tag);
    let tree = git.tree_of(&draft.payload())?;
    let tree_of = |object: &str| git.try_out(&["rev-parse", &format!("{object}^{{tree}}")]);
    if let Some(local) = git.try_out(&["rev-parse", "--verify", "--quiet", &reference]) {
        if draft.doc["tag_object"] != local.as_str() && tree_of(&local).as_deref() != Some(&tree) {
            report.blocked.push(finding(
                "duplicate-name",
                &draft.tag,
                "로컬에 같은 이름의 다른 태그가 있습니다.",
            ));
        }
    }
    match git.ls_remote(&site.remote, &reference) {
        Ok(rows) => {
            if let Some((object, _)) = rows.iter().find(|(_, r)| *r == reference) {
                if tree_of(object).is_none() {
                    git.out(&[
                        "fetch",
                        "-q",
                        "--no-tags",
                        "--refmap=",
                        &site.remote,
                        &reference,
                    ])?;
                }
                if tree_of(object).as_deref() == Some(&tree) {
                    report.published = true;
                } else {
                    report.blocked.push(finding(
                        "duplicate-name",
                        &draft.tag,
                        "원격에 같은 이름의 다른 태그가 있습니다. make 를 다시 실행하세요.",
                    ));
                }
            }
        }
        Err(e) => report.unknown.push(finding(
            "duplicate-name",
            &site.remote,
            format!("원격을 조회하지 못했습니다: {e}"),
        )),
    }
    Ok(())
}

fn missing_files(draft: &Draft, out: &mut Vec<Value>) {
    let serve = draft.payload().join("serve");
    let config = &draft.config;
    let vars = draft_vars(&serve, config);
    let venv = draft.doc["plane"] == "venv";
    let mut wanted = vec![
        format!("envs/.env.{config}"),
        format!("configs/{config}.yaml"),
        format!("configs/{config}.sh"),
    ];
    if venv {
        wanted.push("requirements.txt".to_owned());
    } else {
        wanted.push("docker-compose.yaml".to_owned());
    }
    if draft.topology == "multi" {
        wanted.push("configs/serve_runner.sh".to_owned());
    }
    if let Ok(compose) = read_yaml(&serve.join("docker-compose.yaml")) {
        for (_, service) in compose::services(&compose) {
            for entry in service["env_file"].as_array().into_iter().flatten() {
                if entry["required"] != false {
                    wanted.extend(
                        entry
                            .as_str()
                            .or_else(|| entry["path"].as_str())
                            .map(|p| compose::expand(p, &vars)),
                    );
                }
            }
            for volume in service["volumes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let source = compose::expand(volume, &vars);
                let source = source.split(':').next().unwrap_or("");
                if source.starts_with("./") && !source.starts_with("./cache") {
                    wanted.push(source.to_owned());
                }
            }
        }
        for (_, entry) in compose["configs"].as_object().into_iter().flatten() {
            wanted.extend(entry["file"].as_str().map(|p| compose::expand(p, &vars)));
        }
        let dockerfile = compose::dockerfile(&compose, &vars);
        if let Ok(text) = std::fs::read_to_string(serve.join(&dockerfile)) {
            wanted.extend(
                compose::copy_sources(&text)
                    .into_iter()
                    .map(|s| s.trim_end_matches('*').to_owned()),
            );
        }
        wanted.push(dockerfile);
    }
    if let Ok(script) = std::fs::read_to_string(serve.join(format!("configs/{config}.sh"))) {
        for argument in script
            .split("--config")
            .skip(1)
            .filter_map(|rest| rest.split_whitespace().next())
        {
            let path = compose::expand(
                argument.trim_matches(['"', '\'', '=']),
                &[("CONFIG_FILE".to_owned(), config.clone())],
            );
            if !path.contains('$') {
                wanted.push(path.replace("/app/configs/", "configs/"));
            }
        }
    }
    wanted.sort();
    wanted.dedup();
    for path in wanted {
        if !serve.join(&path).exists() {
            out.push(finding(
                "missing-file",
                &format!("serve/{path}"),
                "읽어 들이는 파일이 태그에 없습니다.",
            ));
        }
    }
}

/// Runs a command with a time limit; `None` when it cannot be run.
fn output(program: &str, args: &[&str], dir: &Path) -> Option<std::process::Output> {
    Command::new("timeout")
        .arg("60")
        .arg(program)
        .args(args)
        .current_dir(dir)
        .output()
        .ok()
}

fn compose_args(serve: &Path, config: &str, multi: bool) -> Vec<String> {
    let mut args = vec!["compose".to_owned()];
    let cluster = multi.then(|| "envs/.env.cluster".to_owned());
    for file in [
        Some(".env".to_owned()),
        cluster,
        Some(format!("envs/.env.{config}")),
    ]
    .into_iter()
    .flatten()
    {
        if serve.join(&file).is_file() {
            args.extend(["--env-file".to_owned(), file]);
        }
    }
    args.extend(
        [
            "--profile",
            if multi { "master" } else { "serve" },
            "config",
            "-q",
        ]
        .map(str::to_owned),
    );
    args
}

fn broken_settings(draft: &Draft, out: &mut Vec<Value>, unknown: &mut Vec<Value>) {
    let payload = draft.payload();
    let serve = payload.join("serve");
    let mut broken = |location: String, message: String| {
        out.push(finding("broken-settings", &location, message))
    };
    for file in files_below(&payload) {
        let shown = file
            .strip_prefix(&payload)
            .unwrap_or(&file)
            .to_string_lossy()
            .into_owned();
        let extension = file.extension().and_then(|e| e.to_str()).unwrap_or("");
        let problem = match extension {
            "yaml" | "yml" => read_yaml(&file).err().map(|e| e.0),
            "json" => read_json(&file).err().map(|e| e.0),
            "sh" => output("bash", &["-n", &file.to_string_lossy()], &serve)
                .filter(|o| !o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stderr).trim().to_owned()),
            _ => None,
        };
        if let Some(problem) = problem {
            broken(
                shown,
                problem.replace(&*payload.to_string_lossy(), "payload"),
            );
        }
    }
    if draft.doc["plane"] == "venv" || !serve.join("docker-compose.yaml").is_file() {
        return;
    }
    let args = compose_args(&serve, &draft.config, draft.topology == "multi");
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match output("docker", &args, &serve) {
        Some(o) if o.status.success() => {}
        // 125 to 127 come from `timeout` and the shell: docker did not run.
        Some(o)
            if o.status.code().is_some_and(|c| c < 124)
                && output("docker", &["compose", "version"], &serve)
                    .is_some_and(|v| v.status.success()) =>
        {
            let message = String::from_utf8_lossy(&o.stderr);
            broken(
                "serve/docker-compose.yaml".to_owned(),
                message.lines().last().unwrap_or("").to_owned(),
            );
        }
        _ => unknown.push(finding(
            "broken-settings",
            "serve/docker-compose.yaml",
            "docker compose 를 실행하지 못해 확인하지 못했습니다.",
        )),
    }
}

fn base_images(draft: &Draft, out: &mut Vec<Value>, unknown: &mut Vec<Value>) {
    let serve = draft.payload().join("serve");
    let Ok(compose) = read_yaml(&serve.join("docker-compose.yaml")) else {
        return;
    };
    let vars = draft_vars(&serve, &draft.config);
    let dockerfile = std::fs::read_to_string(serve.join(compose::dockerfile(&compose, &vars)));
    let mut images = dockerfile
        .map(|t| compose::base_images(&t))
        .unwrap_or_default();
    for (_, service) in compose::services(&compose) {
        if service["build"].is_null() {
            images.extend(service["image"].as_str().map(|i| compose::expand(i, &vars)));
        }
    }
    images.sort();
    images.dedup();
    for image in images
        .into_iter()
        .filter(|i| !i.is_empty() && !i.contains("__HINT_"))
    {
        let inspected = output("docker", &["manifest", "inspect", &image], &serve);
        if inspected.as_ref().is_some_and(|o| o.status.success()) {
            continue;
        }
        let error = inspected
            .map(|o| String::from_utf8_lossy(&o.stderr).to_lowercase())
            .unwrap_or_default();
        if [
            "manifest unknown",
            "no such manifest",
            "not found: manifest",
            "name unknown",
        ]
        .iter()
        .any(|m| error.contains(m))
        {
            out.push(finding(
                "base-image",
                &image,
                "레지스트리에 없는 이미지입니다.",
            ));
        } else {
            unknown.push(finding(
                "base-image",
                &image,
                "레지스트리에서 확인하지 못했습니다.",
            ));
        }
    }
}

/// Runs every check. A failed-serving draft only notes the three file checks.
///
/// # Errors
/// When the draft cannot be read or git cannot build its tree.
pub fn run(draft: &Draft, site: &Site) -> Result<Report> {
    let mut report = Report::default();
    leaks(draft, site, &mut report)?;
    duplicate(draft, site, &mut report)?;
    let mut files = Vec::new();
    missing_files(draft, &mut files);
    broken_settings(draft, &mut files, &mut report.unknown);
    base_images(draft, &mut files, &mut report.unknown);
    if draft.failed {
        report.noted.append(&mut files);
    } else {
        report.blocked.append(&mut files);
    }
    Ok(report)
}
