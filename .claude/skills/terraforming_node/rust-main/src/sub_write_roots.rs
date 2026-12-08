//! Sub workspace write roots, read from the single tracked declaration `sub_node/write_roots.tsv`.
//! The Claude `Edit(...)` allow rules and the Codex sub permission profile both render from it.

use crate::render_sub_env::KNOWN_SUB_MODES;

const DECLARATION: &str = include_str!("../../sub_node/write_roots.tsv");
/// The settings template lists this item where the rendered Edit rules belong.
pub const CLAUDE_SENTINEL: &str = "\"@SUB_WRITE_ROOTS@\"";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub path: String,
    pub dir: bool,
}

fn parse(text: &str, topology: &str, sub_mode: &str) -> Result<Vec<Root>, String> {
    if !matches!(topology, "single" | "multi") {
        return Err(format!("sub write roots: unknown topology '{topology}'"));
    }
    if !KNOWN_SUB_MODES.contains(&sub_mode) {
        return Err(format!("sub write roots: unknown sub_mode '{sub_mode}'"));
    }
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        let bad = |why: &str| format!("write_roots.tsv line {}: {why}", n + 1);
        let [path, kind, modes] = cols[..] else {
            return Err(bad("expected 3 tab-separated columns"));
        };
        let dir = match kind {
            "dir" => true,
            "file" => false,
            _ => return Err(bad("kind must be dir or file")),
        };
        if modes != "*" && !KNOWN_SUB_MODES.contains(&modes) {
            return Err(bad("modes must be * or a known sub_mode"));
        }
        if path.is_empty()
            || path.starts_with('/')
            || path.ends_with('/')
            || path.split('/').any(|p| {
                matches!(p, "" | "." | "..") || p.contains(['*', '?', '[', '{']) && p != "{T}"
            })
        {
            return Err(bad("path must be a literal relative path"));
        }
        if modes == "*" || modes == sub_mode {
            out.push(Root {
                path: path.replace("{T}", topology),
                dir,
            });
        }
    }
    Ok(out)
}

pub fn roots(topology: &str, sub_mode: &str) -> Result<Vec<Root>, String> {
    parse(DECLARATION, topology, sub_mode)
}

/// Directory roots for the Codex profile, in declaration order.
pub fn codex_dirs(topology: &str, sub_mode: &str) -> Result<Vec<String>, String> {
    Ok(roots(topology, sub_mode)?
        .into_iter()
        .filter(|r| r.dir)
        .map(|r| r.path)
        .collect())
}

/// JSON array items (comma-separated, quoted) that replace `CLAUDE_SENTINEL` before placeholder rendering.
pub fn claude_edit_items(topology: &str, sub_mode: &str) -> Result<String, String> {
    Ok(roots(topology, sub_mode)?
        .iter()
        .map(|r| {
            let tail = if r.dir { "/**" } else { "" };
            format!("\"Edit(/{{{{ WORKSPACE_PATH }}}}/{}{tail})\"", r.path)
        })
        .collect::<Vec<_>>()
        .join(",\n      "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declaration_parses_for_every_mode() {
        for topo in ["single", "multi"] {
            for mode in KNOWN_SUB_MODES {
                assert!(!roots(topo, mode).unwrap().is_empty());
            }
        }
    }

    #[test]
    fn mode_rows_follow_the_mode() {
        let a2a = codex_dirs("single", "a2a-agent").unwrap();
        let ray = codex_dirs("multi", "ray-worker").unwrap();
        assert!(a2a.contains(&"output/single/build_patches".to_string()));
        assert!(a2a.contains(&"hints/.drafts".to_string()));
        assert!(!ray
            .iter()
            .any(|p| p.contains("build_patches") || p.starts_with("hints")));
        assert!(ray.contains(&"output/multi/configs".to_string()));
        // File rows never reach Codex.
        assert!(!a2a.iter().any(|p| p.ends_with("Dockerfile")));
        let claude = claude_edit_items("single", "a2a-agent").unwrap();
        assert!(claude.contains("\"Edit(/{{ WORKSPACE_PATH }}/output/single/Dockerfile)\""));
        assert!(claude.contains("\"Edit(/{{ WORKSPACE_PATH }}/configs/**)\""));
    }

    #[test]
    fn malformed_rows_fail_loud() {
        for bad in [
            "a\tdir",
            "a\tsock\t*",
            "a\tdir\tnope",
            "/abs\tdir\t*",
            "x/../y\tdir\t*",
            "out/**\tdir\t*",
            "trail/\tdir\t*",
        ] {
            assert!(parse(bad, "single", "a2a-agent").is_err(), "{bad}");
        }
        assert!(roots("both", "a2a-agent").is_err());
        assert!(roots("single", "worker").is_err());
    }
}
