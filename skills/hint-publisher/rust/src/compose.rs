//! The parts of a compose file and a Dockerfile that name files and images.

use std::path::Path;

use agent_runtime_support::yaml;

use crate::{fail, read, Result, Value};

/// Parses a YAML file.
///
/// # Errors
/// When the file cannot be read or parsed.
pub fn read_yaml(path: &Path) -> Result<Value> {
    match yaml::from_str(&read(path)?) {
        Ok(value) => Ok(value),
        Err(e) => fail(format!("YAML 해석 실패: {e:?}")),
    }
}

/// Expands `${NAME}`, `${NAME:-default}` and `${NAME:?message}` with `vars`.
pub fn expand(text: &str, vars: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((head, tail)) = rest.split_once("${") {
        let Some((body, after)) = tail.split_once('}') else {
            break;
        };
        out.push_str(head);
        let (name, default) = match body.split_once(":-") {
            Some((name, default)) => (name, default),
            None => (body.split([':', '?', '-']).next().unwrap_or(body), ""),
        };
        let value = vars.iter().rev().find(|(k, v)| k == name && !v.is_empty());
        out.push_str(value.map_or(default, |(_, v)| v));
        rest = after;
    }
    out + rest
}

/// Services with their `<<:` merges applied.
pub fn services(compose: &Value) -> Vec<(String, Value)> {
    compose["services"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, service)| {
            let mut merged = service["<<"].as_object().cloned().unwrap_or_default();
            for (key, value) in service.as_object().into_iter().flatten() {
                if key != "<<" {
                    merged.insert(key.clone(), value.clone());
                }
            }
            (name.clone(), Value::Object(merged))
        })
        .collect()
}

/// The Dockerfile the cell builds with.
pub fn dockerfile(compose: &Value, vars: &[(String, String)]) -> String {
    let declared = services(compose)
        .iter()
        .find_map(|(_, s)| s["build"]["dockerfile"].as_str().map(|d| expand(d, vars)));
    let chosen = vars
        .iter()
        .rev()
        .find(|(k, _)| k == "BUILD_DOCKERFILE")
        .map(|(_, v)| v.clone());
    chosen
        .or(declared)
        .unwrap_or_else(|| "Dockerfile".to_owned())
}

/// Local sources of the `COPY` and `ADD` lines.
pub fn copy_sources(dockerfile: &str) -> Vec<String> {
    let joined = dockerfile.replace("\\\n", " ");
    joined
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            matches!(words.next(), Some("COPY" | "ADD")).then(|| words.collect::<Vec<_>>())
        })
        .filter(|words| {
            !words
                .iter()
                .any(|w| w.starts_with("--from=") || w.starts_with("<<") || w.starts_with('['))
        })
        .flat_map(|words| {
            let mut paths: Vec<&str> = words.into_iter().filter(|w| !w.starts_with("--")).collect();
            paths.pop();
            paths
        })
        .filter(|source| !source.contains("://") && !source.contains('$'))
        .map(str::to_owned)
        .collect()
}

/// Images of the `FROM` lines, without build stage names.
pub fn base_images(dockerfile: &str) -> Vec<String> {
    let mut args: Vec<(String, String)> = Vec::new();
    let mut stages: Vec<String> = Vec::new();
    let mut images = Vec::new();
    for line in dockerfile.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["ARG", pair, ..] => {
                if let Some((k, v)) = pair.split_once('=') {
                    args.push((k.to_owned(), v.trim_matches('"').to_owned()));
                }
            }
            ["FROM", rest @ ..] => {
                let mut rest = rest.iter().filter(|w| !w.starts_with("--"));
                let Some(image) = rest.next() else { continue };
                let image = expand(image, &args);
                if image != "scratch" && !stages.contains(&image) && !image.contains('$') {
                    images.push(image);
                }
                if let (Some(_), Some(stage)) = (rest.next(), rest.next()) {
                    stages.push((*stage).to_owned());
                }
            }
            _ => {}
        }
    }
    images
}
