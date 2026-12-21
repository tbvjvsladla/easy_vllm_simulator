//! `resolve_target_version.sh`: the target vLLM version of a bump (plan_26120817 D1).
//!
//! ```text
//! resolve_target_version.sh [--version V] [--repo OWNER/NAME]
//! ```
//!
//! A version the human gave (`--version`, a leading `v` allowed) wins and is reported as `source: hitl` without any network read. Otherwise the
//! repository's GitHub releases are listed (one bounded request) and the greatest **final** PEP 440 version among the tags is chosen: a pre-release,
//! release candidate or development tag is skipped whatever GitHub's `prerelease` flag says (`v0.33.0rc3` was published with `prerelease=false`),
//! drafts are skipped, tags that are not versions are skipped. The release list is data only.
//!
//! Exit status: 0 (the JSON on standard output); 2 (usage, or a `--version` that is not PEP 440); 3 (the target cannot be resolved — the list is
//! unreadable or holds no final release: fail closed, a human states the version with `--version`).

use crate::pep440_spec::{is_final_release, max_final};
use crate::source_requirements::valid_repo;
use crate::upstream_http::Fetch;
use agent_runtime_support::serde_json::{self, json, Value};

/// The upstream repository (the truth source of the version line).
pub const UPSTREAM_REPO: &str = "vllm-project/vllm";
const USAGE: &str = "usage: resolve_target_version.sh [-h] [--version V] [--repo OWNER/NAME]\n";
const HELP: &str = "resolve_target_version.sh — 대상 vLLM 버전 해소(HITL 값 우선, 없으면 GitHub releases 의 PEP 440 최종 릴리즈 최댓값)\n\n  --version V         사람이 지정한 버전(있으면 조회하지 않는다)\n  --repo OWNER/NAME   조회 저장소(기본 vllm-project/vllm)\n\nexit: 0 해소 · 2 사용법 · 3 해소 불가(fail-closed — --version 으로 사람이 지정)\n";

/// How a run ends.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Status 0 and the JSON line.
    Resolved(Value),
    /// Status 2 and the message.
    Usage(String),
    /// Status 3 and the message.
    Unresolved(String),
    /// Status 0 and the help text.
    Help,
}

impl Outcome {
    pub fn status(&self) -> u8 {
        match self {
            Outcome::Resolved(_) | Outcome::Help => 0,
            Outcome::Usage(_) => 2,
            Outcome::Unresolved(_) => 3,
        }
    }
}

struct Arguments {
    version: Option<String>,
    repo: String,
}

fn parse(args: &[String]) -> Result<Option<Arguments>, String> {
    let mut version = None;
    let mut repo = None;
    let mut at = 0;
    while at < args.len() {
        let arg = args[at].as_str();
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (arg, None),
        };
        match flag {
            "-h" | "--help" => return Ok(None),
            "--version" | "--repo" => {
                let value = match inline {
                    Some(value) => value,
                    None => {
                        at += 1;
                        args.get(at)
                            .cloned()
                            .ok_or_else(|| format!("argument {flag}: expected one argument"))?
                    }
                };
                let slot = if flag == "--version" {
                    &mut version
                } else {
                    &mut repo
                };
                if slot.replace(value).is_some() {
                    return Err(format!("argument {flag}: given twice"));
                }
            }
            other => return Err(format!("unrecognized arguments: {other}")),
        }
        at += 1;
    }
    Ok(Some(Arguments {
        version,
        repo: repo.unwrap_or_else(|| UPSTREAM_REPO.to_owned()),
    }))
}

fn strip_v(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// The greatest final release of a GitHub `releases` list body.
pub fn choose(body: &[u8]) -> Result<Value, String> {
    let list: Value = serde_json::from_slice(body)
        .map_err(|error| format!("release list is not JSON: {error}"))?;
    let Some(items) = list.as_array() else {
        return Err("release list is not a JSON array".to_owned());
    };
    let mut candidates: Vec<String> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    for item in items {
        let Some(tag) = item.get("tag_name").and_then(Value::as_str) else {
            continue;
        };
        if item.get("draft").and_then(Value::as_bool) == Some(true) {
            skipped.push(json!({"tag": tag, "reason": "draft"}));
            continue;
        }
        match is_final_release(strip_v(tag)) {
            Some(true) => candidates.push(tag.to_owned()),
            Some(false) => skipped.push(json!({
                "tag": tag,
                "reason": "PEP 440 pre/rc/dev release",
                "github_prerelease": item.get("prerelease").cloned().unwrap_or(Value::Null),
            })),
            None => skipped.push(json!({"tag": tag, "reason": "not a PEP 440 version"})),
        }
    }
    let Some(tag) = max_final(candidates.iter().map(String::as_str).map(strip_v))
        .and_then(|best| candidates.iter().find(|tag| strip_v(tag) == best))
    else {
        return Err(format!(
            "no final release among {} listed tags",
            items.len()
        ));
    };
    Ok(json!({
        "target_vllm_version": strip_v(tag),
        "tag": tag,
        "source": "github-releases",
        "listed": items.len(),
        "skipped": skipped,
    }))
}

/// The whole run over `args` (without the program name) and a fetcher.
pub fn run(args: &[String], fetch: Fetch<'_>) -> Outcome {
    let arguments = match parse(args) {
        Ok(Some(arguments)) => arguments,
        Ok(None) => return Outcome::Help,
        Err(message) => {
            return Outcome::Usage(format!(
                "{USAGE}resolve_target_version.sh: error: {message}\n"
            ))
        }
    };
    if !valid_repo(&arguments.repo) {
        return Outcome::Usage(format!(
            "{USAGE}resolve_target_version.sh: error: --repo {:?} is not OWNER/NAME\n",
            arguments.repo
        ));
    }
    if let Some(given) = arguments.version {
        let version = strip_v(given.trim());
        return match is_final_release(version) {
            None => Outcome::Usage(format!(
                "{USAGE}resolve_target_version.sh: error: --version {given:?} is not a PEP 440 version\n"
            )),
            Some(final_release) => Outcome::Resolved(json!({
                "target_vllm_version": version,
                "tag": format!("v{version}"),
                "source": "hitl",
                "final_release": final_release,
            })),
        };
    }
    let url = format!(
        "https://api.github.com/repos/{}/releases?per_page=100",
        arguments.repo
    );
    let body = match fetch(&url, &[("Accept", "application/vnd.github+json")]) {
        Ok(body) => body,
        Err(error) => {
            return Outcome::Unresolved(format!(
                "[resolve_target_version] FAIL: release list unreadable ({error}) — 대상 버전을 추정하지 않는다. 사람이 --version 으로 지정하라(HITL).\n"
            ))
        }
    };
    match choose(&body) {
        Ok(value) => Outcome::Resolved(value),
        Err(error) => Outcome::Unresolved(format!(
            "[resolve_target_version] FAIL: {error} — 사람이 --version 으로 지정하라(HITL).\n"
        )),
    }
}

/// Writes the outcome to the streams and returns the status.
pub fn finish(outcome: &Outcome) -> u8 {
    use std::io::Write;
    let (out, err) = match outcome {
        Outcome::Resolved(value) => (
            serde_json::to_string_pretty(value)
                .map(|t| t + "\n")
                .unwrap_or_default(),
            String::new(),
        ),
        Outcome::Help => (format!("{USAGE}\n{HELP}"), String::new()),
        Outcome::Usage(text) | Outcome::Unresolved(text) => (String::new(), text.clone()),
    };
    let _ = std::io::stdout().write_all(out.as_bytes());
    let _ = std::io::stderr().write_all(err.as_bytes());
    outcome.status()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(body: &'static str) -> impl Fn(&str, &[(&str, &str)]) -> Result<Vec<u8>, String> {
        move |url: &str, _: &[(&str, &str)]| {
            assert!(url.starts_with("https://api.github.com/repos/vllm-project/vllm/releases"));
            Ok(body.as_bytes().to_vec())
        }
    }

    const LIST: &str = r#"[
        {"tag_name": "v0.33.0rc3", "prerelease": false, "draft": false},
        {"tag_name": "v0.34.0", "prerelease": false, "draft": false},
        {"tag_name": "v0.35.0", "prerelease": false, "draft": true},
        {"tag_name": "v0.34.1rc1", "prerelease": true, "draft": false},
        {"tag_name": "v0.33.1", "prerelease": false, "draft": false},
        {"tag_name": "nightly", "prerelease": false, "draft": false}
    ]"#;

    #[test]
    fn the_greatest_final_release_wins_and_rc_tags_are_skipped_whatever_the_flag() {
        let Outcome::Resolved(value) = run(&[], &with(LIST)) else {
            panic!("resolved")
        };
        assert_eq!(value["target_vllm_version"], "0.34.0");
        assert_eq!(value["tag"], "v0.34.0");
        assert_eq!(value["source"], "github-releases");
        let skipped: Vec<&str> = value["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["tag"].as_str().unwrap())
            .collect();
        assert!(skipped.contains(&"v0.33.0rc3") && skipped.contains(&"v0.35.0"));
    }

    #[test]
    fn a_human_version_wins_without_a_network_read() {
        let never = |_: &str, _: &[(&str, &str)]| -> Result<Vec<u8>, String> { panic!("no fetch") };
        let Outcome::Resolved(value) = run(&["--version".into(), "v0.32.0".into()], &never) else {
            panic!("resolved")
        };
        assert_eq!(
            (
                value["target_vllm_version"].as_str(),
                value["source"].as_str()
            ),
            (Some("0.32.0"), Some("hitl"))
        );
        assert_eq!(run(&["--version=not-a-version".into()], &never).status(), 2);
        assert_eq!(run(&["--bogus".into()], &never).status(), 2);
    }

    #[test]
    fn an_unreadable_or_empty_list_fails_closed_with_status_3() {
        let down = |url: &str, _: &[(&str, &str)]| -> Result<Vec<u8>, String> {
            Err(format!("{url}: timed out"))
        };
        let outcome = run(&[], &down);
        assert_eq!(outcome.status(), 3);
        assert!(matches!(&outcome, Outcome::Unresolved(text) if text.contains("HITL")));
        assert_eq!(run(&[], &with(r#"[{"tag_name": "v1.0rc1"}]"#)).status(), 3);
        assert_eq!(run(&[], &with("{}")).status(), 3);
        assert_eq!(run(&[], &with("not json")).status(), 3);
    }
}
