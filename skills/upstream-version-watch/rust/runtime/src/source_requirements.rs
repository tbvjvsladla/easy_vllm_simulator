//! The dependency declaration of the source-build track: the tag's `requirements/cuda.txt` with every `-r` include followed (`common.txt` …), read
//! from the upstream repository at that tag. The wheel track reads the wheel's METADATA instead (`regen_flow`).
//!
//! Lines are data: comments and blank lines are dropped, index options (`--extra-index-url`, `--index-url`, `--find-links`) are skipped because they
//! declare no package, `-r`/`--requirement` is followed relative to the including file, and any other option (`-c`, `-e`, …) fails closed because it
//! would change what the declaration means. An include outside `requirements/`, a cycle, or a fetch failure fails closed.

use crate::upstream_http::Fetch;

/// The file the CUDA declaration starts from.
pub const ENTRY: &str = "requirements/cuda.txt";
const MAX_FILES: usize = 16;
const SKIPPED_OPTIONS: [&str; 6] = [
    "--extra-index-url",
    "--index-url",
    "-i",
    "--find-links",
    "-f",
    "--pre",
];

/// `https://raw.githubusercontent.com/<repo>/<tag>/<path>`.
pub fn raw_url(repo: &str, tag: &str, path: &str) -> String {
    format!("https://raw.githubusercontent.com/{repo}/{tag}/{path}")
}

/// `owner/name` with the characters a GitHub repository name may hold.
pub fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |part: Option<&str>| {
        part.is_some_and(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// A git ref name as a URL path segment (no spaces, no `..`, no leading `-`).
pub fn valid_ref(reference: &str) -> bool {
    !reference.is_empty()
        && !reference.starts_with('-')
        && !reference.contains("..")
        && reference
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '+'))
}

/// Removes a comment: `#` at the start or after whitespace.
fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    for (at, &byte) in bytes.iter().enumerate() {
        if byte == b'#' && (at == 0 || bytes[at - 1].is_ascii_whitespace()) {
            return &line[..at];
        }
    }
    line
}

/// `dir/../x` → normalized path inside the repository, or `None` when it climbs out.
fn join(dir: &str, relative: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

/// The requirement lines of `ENTRY` at `tag`, includes expanded in place, in file order.
pub fn read(repo: &str, tag: &str, fetch: Fetch<'_>) -> Result<Vec<String>, String> {
    if !valid_repo(repo) || !valid_ref(tag) {
        return Err(format!(
            "source repository {repo:?} / tag {tag:?} is not a plain GitHub coordinate"
        ));
    }
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    walk(repo, tag, ENTRY, fetch, &mut seen, &mut out)?;
    Ok(out)
}

fn walk(
    repo: &str,
    tag: &str,
    path: &str,
    fetch: Fetch<'_>,
    seen: &mut Vec<String>,
    out: &mut Vec<String>,
) -> Result<(), String> {
    if seen.iter().any(|held| held == path) {
        return Err(format!("requirements include cycle at {path}"));
    }
    if seen.len() >= MAX_FILES {
        return Err(format!(
            "more than {MAX_FILES} requirement files under {ENTRY}"
        ));
    }
    if !path.starts_with("requirements/") {
        return Err(format!(
            "requirements include {path:?} leaves requirements/"
        ));
    }
    seen.push(path.to_owned());
    let body = fetch(&raw_url(repo, tag, path), &[])
        .map_err(|error| format!("upstream {path} at {tag} unreadable: {error}"))?;
    let text =
        String::from_utf8(body).map_err(|_| format!("upstream {path} at {tag} is not UTF-8"))?;
    let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(include) = line
            .strip_prefix("-r ")
            .or_else(|| line.strip_prefix("--requirement "))
            .or_else(|| line.strip_prefix("--requirement="))
        {
            let target = join(dir, include.trim()).ok_or_else(|| {
                format!("requirements include {include:?} in {path} leaves the repository")
            })?;
            walk(repo, tag, &target, fetch, seen, out)?;
            continue;
        }
        if line.starts_with('-') {
            let option = line.split([' ', '=']).next().unwrap_or(line);
            if SKIPPED_OPTIONS.contains(&option) {
                continue;
            }
            return Err(format!(
                "upstream {path} at {tag} holds the option line {line:?}, which changes what the declaration means — HITL"
            ));
        }
        out.push(line.to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn fixture(files: &[(&str, &str)]) -> BTreeMap<String, String> {
        files
            .iter()
            .map(|(path, body)| {
                (
                    raw_url("vllm-project/vllm", "v0.34.0", path),
                    (*body).to_owned(),
                )
            })
            .collect()
    }

    fn run(files: &[(&str, &str)]) -> Result<Vec<String>, String> {
        let map = fixture(files);
        let fetch = move |url: &str, _: &[(&str, &str)]| {
            map.get(url)
                .map(|b| b.as_bytes().to_vec())
                .ok_or_else(|| format!("{url}: HTTPError: 404"))
        };
        read("vllm-project/vllm", "v0.34.0", &fetch)
    }

    #[test]
    fn includes_are_followed_in_place_and_comments_dropped() {
        let lines = run(&[
            (
                "requirements/cuda.txt",
                "# Common dependencies\n-r common.txt\n\nnumba == 0.65.0 # N-gram\ntorch==2.14.0\n--extra-index-url https://x\n",
            ),
            (
                "requirements/common.txt",
                "transformers >= 5.16.1, < 5.23.0\nfastapi[standard] >= 0.133.0, < 0.137.0 # route-tree change\nurl-pkg @ https://h/p.whl#sha256=1\n",
            ),
        ])
        .unwrap();
        assert_eq!(
            lines,
            [
                "transformers >= 5.16.1, < 5.23.0",
                "fastapi[standard] >= 0.133.0, < 0.137.0",
                "url-pkg @ https://h/p.whl#sha256=1",
                "numba == 0.65.0",
                "torch==2.14.0"
            ]
        );
    }

    #[test]
    fn unreadable_files_cycles_escapes_and_unknown_options_fail_closed() {
        assert!(run(&[]).unwrap_err().contains("unreadable"));
        assert!(run(&[("requirements/cuda.txt", "-r cuda.txt\n")])
            .unwrap_err()
            .contains("cycle"));
        assert!(run(&[("requirements/cuda.txt", "-r ../setup.txt\n")]).is_err());
        assert!(run(&[("requirements/cuda.txt", "-c constraints.txt\n")])
            .unwrap_err()
            .contains("HITL"));
        let fetch = |_: &str, _: &[(&str, &str)]| Ok(Vec::new());
        assert!(read("not a repo", "v1", &fetch).is_err());
        assert!(read("a/b", "--upload-pack=x", &fetch).is_err());
    }
}
