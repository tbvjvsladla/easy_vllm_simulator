//! Repository inputs a delivered crate reads, declared where they are read (plan_26120905 X1·X2).
//!
//! A crate that reaches a sub is delivered whole, but the repository files it reads are not part of it. Each reading
//! site names such a file as a [`RepoInput`]: the declaration is the read path, so the two cannot drift apart. The sub
//! render scans the delivered crates' sources with [`scan`]: a [`Plane::Runtime`] input joins the delivered set, a
//! [`Plane::MainOnly`] input is the main's alone (the code that reads it must not need it on a sub), and a repository
//! path literal that is neither declared nor delivered stops the render (silent omission, workflow.md §막힘 3분류).
//!
//! What counts as a repository path literal is [`is_path_shaped`]: a string literal with a directory component and no
//! whitespace or template punctuation. A bare file name (`"README.md"`) is not one: it is relative to whatever directory
//! the code joins it to, and the scan cannot tell which.

use std::path::{Path, PathBuf};

/// Where a repository input is present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plane {
    /// Read on every node that runs the crate: the sub render delivers it.
    Runtime,
    /// The main's alone: never delivered; the code reading it runs on the main or tolerates nothing on a sub.
    MainOnly,
    /// Not a repository input on any node: a permission file a human installs on the node from the rendered
    /// permission staging (plan_26121207 G3·G6). The sub render never places it, and the main's tracked file of the
    /// same name (if any) is the main's own configuration, not what the sub reads.
    NodeInstalled,
}

/// A repository-relative input file (or directory, ending in `/`) of the crate that declares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RepoInput {
    pub rel: &'static str,
    pub plane: Plane,
}

impl RepoInput {
    pub const fn runtime(rel: &'static str) -> Self {
        RepoInput { rel, plane: Plane::Runtime }
    }
    pub const fn main_only(rel: &'static str) -> Self {
        RepoInput { rel, plane: Plane::MainOnly }
    }
    pub const fn node_installed(rel: &'static str) -> Self {
        RepoInput { rel, plane: Plane::NodeInstalled }
    }
    /// The input under a repository root.
    pub fn at(&self, root: &Path) -> PathBuf {
        root.join(self.rel)
    }
    /// The last component of the path (a reader that joins a file name to a directory it derives).
    pub const fn file_name(&self) -> &'static str {
        let b = self.rel.as_bytes();
        let mut end = b.len();
        while end > 0 && b[end - 1] == b'/' {
            end -= 1;
        }
        let mut start = end;
        while start > 0 && b[start - 1] != b'/' {
            start -= 1;
        }
        let (_, tail) = b.split_at(start);
        let (name, _) = tail.split_at(end - start);
        match core::str::from_utf8(name) {
            Ok(s) => s,
            Err(_) => self.rel,
        }
    }
}

/// The node blackbox (plan_26120905 X5): tracked under its owner on the main, installed by the sub render under
/// [`NODE_BLACKBOX_SUB`] (an untracked runtime plane). One placement table for the render that installs it and for every
/// reader that looks for it; nothing else names either place.
pub const NODE_BLACKBOX_SOURCE: RepoInput = RepoInput::main_only(".claude/skills/terraforming_node/scripts/node_blackbox/");
/// Where the sub render installs the blackbox (untracked).
pub const NODE_BLACKBOX_SUB: &str = ".claude/runtime/node_blackbox";
/// The host-safety launchers: tracked under their owner on the main, installed by the sub render under
/// [`HOST_SAFETY_SUB`] (the same runtime plane as the blackbox).
pub const HOST_SAFETY_SOURCE: RepoInput = RepoInput::main_only(".claude/skills/terraforming_node/scripts/host_safety/");
/// Where the sub render installs the host-safety launchers (untracked).
pub const HOST_SAFETY_SUB: &str = ".claude/runtime/host_safety";
/// The host-safety files the render installs and their modes.
pub const HOST_SAFETY_FILES: [(&str, u32); 2] = [("mem_watchdog.sh", 0o755), ("install_host_safety.sh", 0o755)];
/// Every relocation a sub render makes: (source directory on the main, install directory on a sub).
pub const RELOCATIONS: [(&str, &str); 2] =
    [(NODE_BLACKBOX_SOURCE.rel, NODE_BLACKBOX_SUB), (HOST_SAFETY_SOURCE.rel, HOST_SAFETY_SUB)];
/// Where a source path lands on a sub: a path under a relocated source maps to its sub install placement, every other
/// path keeps its place. The one mapping the render installs by and the checks of relocated paths resolve through (X5).
pub fn sub_placement(rel: &str) -> std::borrow::Cow<'_, str> {
    for (source, sub) in RELOCATIONS {
        let source = source.trim_end_matches('/');
        match rel.strip_prefix(source) {
            Some("") => return std::borrow::Cow::Borrowed(sub),
            Some(rest) if rest.starts_with('/') => return std::borrow::Cow::Owned(format!("{sub}{rest}")),
            _ => {}
        }
    }
    std::borrow::Cow::Borrowed(rel)
}
/// A source path (repository-relative) where this checkout holds it: the source placement on the main, the sub install
/// placement on a sub (`None` when neither is a file — the path is not part of this checkout).
pub fn placed(root: &Path, rel: &str) -> Option<PathBuf> {
    [root.join(rel), root.join(sub_placement(rel).as_ref())].into_iter().find(|p| p.is_file())
}
/// The blackbox files the render installs and their modes.
pub const BLACKBOX_FILES: [(&str, u32); 17] = [
    ("mem_watchdog_eta.sh", 0o755),
    ("blackbox_collect.sh", 0o755),
    ("blackbox_events.sh", 0o755),
    ("blackbox_eta.sh", 0o755),
    ("blackbox_session.sh", 0o755),
    ("logs_lifecycle.sh", 0o755),
    ("seed_from_journal.sh", 0o755),
    ("install_node_blackbox.sh", 0o755),
    ("verify_node_blackbox.sh", 0o755),
    ("purge_host_safety.sh", 0o755),
    ("agent_guard.sh", 0o755),
    ("adversarial_stress.sh", 0o755),
    ("regen_envelope.sh", 0o755),
    ("node_identity.sh", 0o755),
    ("budget_renew_loop.sh", 0o755),
    ("blackbox_thermal.sh", 0o755),
    ("thermal_watchdog.sh", 0o755),
];

/// The blackbox directories of a checkout, main placement first: the main has the source, a sub the installed copy.
pub fn node_blackbox_dirs(root: &Path) -> [PathBuf; 2] {
    [NODE_BLACKBOX_SOURCE.at(root), root.join(NODE_BLACKBOX_SUB)]
}

/// The blackbox directory present in a checkout (`None` when neither placement is a directory).
pub fn node_blackbox_dir(root: &Path) -> Option<PathBuf> {
    node_blackbox_dirs(root).into_iter().find(|d| d.is_dir())
}

/// A blackbox file of a checkout, wherever this node has it (`None` when absent from both placements).
pub fn node_blackbox_file(root: &Path, name: &str) -> Option<PathBuf> {
    node_blackbox_dirs(root).into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// The topology output channel (`output/<topology>/`): the build-kit plane each node authors or receives through
/// `node_role_contract`'s delivery plane, never through the overlay. A path under it is not an overlay input.
pub const OUTPUT_CHANNEL: &str = "output/";

/// How a string literal of a scanned source is introduced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
    /// `RepoInput::runtime("…")`.
    Runtime,
    /// `RepoInput::main_only("…")`.
    MainOnly,
    /// `RepoInput::node_installed("…")`.
    NodeInstalled,
    /// `include_str!("…")` / `include_bytes!("…")` (relative to the source file).
    Include,
    /// Any other literal.
    Plain,
}

/// One string literal of a scanned source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Literal {
    pub line: usize,
    pub text: String,
    pub site: Site,
}

/// A literal that names a repository path: it has a directory component and none of whitespace, `{`, `}`, `$`, `<`, `>`,
/// `*`, `\`, `%`; it is not absolute and not relative to the working directory (`./`, `../`).
pub fn is_path_shaped(s: &str) -> bool {
    !s.is_empty()
        && s.contains('/')
        && !s.starts_with('/')
        && !s.starts_with("./")
        && !s.starts_with("../")
        && !s.contains("//")
        && !s.chars().any(|c| c.is_whitespace() || "{}$<>*\\%\"'`|;:,()=".contains(c))
}

/// The string literals of a Rust source (normal, byte, raw and raw byte strings), comments and character literals
/// skipped, each with the construct that introduces it. The escapes of a normal string are kept as written.
pub fn scan(src: &str) -> Vec<Literal> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let n = b.len();
    while i < n {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
        } else if c == b'/' && i + 1 < n && b[i + 1] == b'/' {
            while i < n && b[i] != b'\n' {
                i += 1;
            }
        } else if c == b'/' && i + 1 < n && b[i + 1] == b'*' {
            let mut depth = 1;
            i += 2;
            while i < n && depth > 0 {
                if b[i] == b'\n' {
                    line += 1;
                    i += 1;
                } else if b[i] == b'/' && i + 1 < n && b[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if b[i] == b'*' && i + 1 < n && b[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else if c == b'\'' {
            // a character literal ('x', '\n', '\u{..}', '\'') or a lifetime / label ('a)
            if i + 2 < n && b[i + 1] == b'\\' {
                let mut j = i + 2;
                while j < n && b[j] != b'\'' && b[j] != b'\n' {
                    j += 1;
                }
                i = j + 1;
            } else {
                let ch_len = utf8_len(b.get(i + 1).copied().unwrap_or(0));
                if i + 1 + ch_len < n && b[i + 1 + ch_len] == b'\'' {
                    i += 2 + ch_len;
                } else {
                    i += 1;
                }
            }
        } else if let Some((start, hashes, body_at)) = string_open(b, i) {
            let site = site_before(b, start);
            let (text, end, nl) = if let Some(h) = hashes {
                raw_body(b, body_at, h)
            } else {
                normal_body(b, body_at)
            };
            out.push(Literal { line, text, site });
            line += nl;
            i = end;
        } else if is_ident_byte(c) {
            while i < n && is_ident_byte(b[i]) {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

fn utf8_len(first: u8) -> usize {
    match first {
        0xF0..=0xFF => 4,
        0xE0..=0xEF => 3,
        0xC0..=0xDF => 2,
        _ => 1,
    }
}

fn is_ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

/// At `i`, the opening of a string literal: (start of the token, raw hash count when raw, index of the first body byte).
fn string_open(b: &[u8], i: usize) -> Option<(usize, Option<usize>, usize)> {
    let prev_ident = i > 0 && is_ident_byte(b[i - 1]);
    if b[i] == b'"' {
        return Some((i, None, i + 1));
    }
    if prev_ident {
        return None;
    }
    let mut j = i;
    if b[j] == b'b' {
        j += 1;
        if j < b.len() && b[j] == b'"' {
            return Some((i, None, j + 1));
        }
    }
    if j < b.len() && b[j] == b'r' {
        let mut k = j + 1;
        let mut h = 0;
        while k < b.len() && b[k] == b'#' {
            h += 1;
            k += 1;
        }
        if k < b.len() && b[k] == b'"' {
            return Some((i, Some(h), k + 1));
        }
    }
    None
}

fn normal_body(b: &[u8], mut i: usize) -> (String, usize, usize) {
    let start = i;
    let mut nl = 0;
    while i < b.len() && b[i] != b'"' {
        if b[i] == b'\\' {
            if i + 1 < b.len() && b[i + 1] == b'\n' {
                nl += 1;
            }
            i += 2;
            continue;
        }
        if b[i] == b'\n' {
            nl += 1;
        }
        i += 1;
    }
    let end = i.min(b.len());
    (String::from_utf8_lossy(&b[start..end]).into_owned(), end + 1, nl)
}

fn raw_body(b: &[u8], start: usize, hashes: usize) -> (String, usize, usize) {
    let mut i = start;
    let mut nl = 0;
    while i < b.len() {
        if b[i] == b'"' && b[i + 1..].iter().take(hashes).filter(|&&x| x == b'#').count() == hashes && i + hashes < b.len() {
            let text = String::from_utf8_lossy(&b[start..i]).into_owned();
            return (text, i + 1 + hashes, nl);
        }
        if b[i] == b'\n' {
            nl += 1;
        }
        i += 1;
    }
    (String::from_utf8_lossy(&b[start..]).into_owned(), b.len(), nl)
}

/// The construct right before a literal (whitespace skipped): `RepoInput::runtime(`, `RepoInput::main_only(`,
/// `include_str!(` / `include_bytes!(`, or none of them.
fn site_before(b: &[u8], start: usize) -> Site {
    let mut j = start;
    while j > 0 && (b[j - 1] as char).is_whitespace() {
        j -= 1;
    }
    let head = String::from_utf8_lossy(&b[j.saturating_sub(64)..j]);
    let head: String = head.chars().filter(|c| !c.is_whitespace()).collect();
    if head.ends_with("RepoInput::runtime(") {
        Site::Runtime
    } else if head.ends_with("RepoInput::main_only(") {
        Site::MainOnly
    } else if head.ends_with("RepoInput::node_installed(") {
        Site::NodeInstalled
    } else if head.ends_with("include_str!(") || head.ends_with("include_bytes!(") {
        Site::Include
    } else {
        Site::Plain
    }
}

/// The repository-relative target of `include_*!("<lit>")` written in `<source_rel>` (both repository-relative), with
/// `.`/`..` resolved lexically; `None` when it leaves the repository.
pub fn include_target(source_rel: &str, lit: &str) -> Option<String> {
    let mut parts: Vec<&str> = source_rel.split('/').collect();
    parts.pop();
    for seg in lit.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_and_their_sites() {
        let src = "// \"a/b.json\" in a comment\nconst A: RepoInput = RepoInput::runtime(\".claude/x/y.json\");\nconst B: RepoInput = RepoInput::main_only (\n  \".claude/z.json\");\nlet t = include_str!(\"../data/t.txt\");\nlet c = 'x'; fn f<'a>(s: &'a str) {}\nlet r = r#\"raw/\"path\"#; let p = \"plain/p.sh\"; /* \"no/no\" */\nconst N: RepoInput = RepoInput::node_installed(\"node/installed.toml\");\n";
        let v = scan(src);
        let got: Vec<(usize, &str, Site)> = v.iter().map(|l| (l.line, l.text.as_str(), l.site)).collect();
        assert_eq!(
            got,
            vec![
                (2, ".claude/x/y.json", Site::Runtime),
                (4, ".claude/z.json", Site::MainOnly),
                (5, "../data/t.txt", Site::Include),
                (7, "raw/\"path", Site::Plain),
                (7, "plain/p.sh", Site::Plain),
                (8, "node/installed.toml", Site::NodeInstalled),
            ]
        );
    }

    #[test]
    fn path_shape_and_include_resolution() {
        assert!(is_path_shaped(".claude/policies/a.json"));
        assert!(is_path_shaped("output/single/"));
        for s in ["README.md", "/abs/p", "./x/y", "../x", "a b/c", "x/{y}", "%s/x", "a//b", ""] {
            assert!(!is_path_shaped(s), "{s}");
        }
        assert_eq!(include_target("a/b/src/x.rs", "../t/u.toml").as_deref(), Some("a/b/t/u.toml"));
        assert_eq!(include_target("a/x.rs", "../../u"), None);
        assert_eq!(RepoInput { rel: ".claude/s/w.schema.json", plane: Plane::Runtime }.file_name(), "w.schema.json");
        assert_eq!(RepoInput { rel: "a/b/", plane: Plane::MainOnly }.file_name(), "b");
    }
}

#[cfg(test)]
mod placement_tests {
    use super::*;

    #[test]
    fn sub_placement_maps_only_the_relocated_sources() {
        let src = NODE_BLACKBOX_SOURCE.rel.trim_end_matches('/');
        assert_eq!(sub_placement(src), NODE_BLACKBOX_SUB);
        assert_eq!(sub_placement(&format!("{src}/node_identity.sh")), format!("{NODE_BLACKBOX_SUB}/node_identity.sh"));
        assert_eq!(sub_placement(&format!("{src}x/a.sh")), format!("{src}x/a.sh"));
        assert_eq!(sub_placement("x/elsewhere.md"), "x/elsewhere.md");
        let hs = HOST_SAFETY_SOURCE.rel.trim_end_matches('/');
        assert_eq!(sub_placement(&format!("{hs}/mem_watchdog.sh")), format!("{HOST_SAFETY_SUB}/mem_watchdog.sh"));
        assert_eq!(sub_placement(".claude/skills/terraforming_node/scripts/scan_node.sh"), ".claude/skills/terraforming_node/scripts/scan_node.sh");
    }

    #[test]
    fn placed_finds_the_source_or_the_sub_install() {
        let root = std::env::temp_dir().join(format!("placed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let rel = format!("{}mem_watchdog.sh", HOST_SAFETY_SOURCE.rel);
        assert_eq!(placed(&root, &rel), None);
        let sub = root.join(HOST_SAFETY_SUB).join("mem_watchdog.sh");
        std::fs::create_dir_all(sub.parent().unwrap()).unwrap();
        std::fs::write(&sub, "").unwrap();
        assert_eq!(placed(&root, &rel), Some(sub));
        let src = root.join(&rel);
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, "").unwrap();
        assert_eq!(placed(&root, &rel), Some(src));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
