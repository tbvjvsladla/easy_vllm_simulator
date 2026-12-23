//! What a checkout says about itself: its topology manifests under the output channel (`output/<topology>/manifest.yaml`)
//! and whether it is a sub. A sub assembles its own manifest with `self_role: sub` (strategy.topology.md · plan_26120905 X4);
//! the main's manifest never says so. This is the one reader of that line for every crate that must act differently on a
//! sub (the campaign writer, the docker cleanup's keep-set, the residue scan).

use std::path::Path;

/// The value of a top-level `key: value` manifest line (quotes stripped, a trailing comment allowed), `None` when the line
/// is another key or carries more than one value.
pub fn manifest_line_value(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.strip_prefix(':')?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix(['\'', '"']).unwrap_or(rest);
    let end = rest
        .find(|c: char| c == '\'' || c == '"' || c.is_whitespace() || c == '#')
        .unwrap_or(rest.len());
    let (value, tail) = rest.split_at(end);
    let tail = tail.strip_prefix(['\'', '"']).unwrap_or(tail);
    let tail = tail.trim_start();
    if tail.is_empty() || tail.starts_with('#') {
        Some(value.to_string())
    } else {
        None
    }
}

/// The text of `output/<topology>/manifest.yaml` of a checkout (`None` when absent or not UTF-8).
pub fn manifest_text(root: &Path, topology: &str) -> Option<String> {
    let bytes = std::fs::read(root.join("output").join(topology).join("manifest.yaml")).ok()?;
    String::from_utf8(bytes).ok()
}

/// A checkout is a sub when one of its topology manifests has the line `self_role: sub`.
pub fn checkout_is_sub(root: &Path) -> bool {
    crate::TOPOLOGIES
        .iter()
        .filter_map(|t| manifest_text(root, t))
        .any(|text| text.lines().any(|line| manifest_line_value(line, "self_role").as_deref() == Some("sub")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_values_and_the_sub_signal() {
        assert_eq!(manifest_line_value("self_role: sub", "self_role").as_deref(), Some("sub"));
        assert_eq!(manifest_line_value("self_role: 'sub'  # x", "self_role").as_deref(), Some("sub"));
        assert_eq!(manifest_line_value("self_role: sub extra", "self_role"), None);
        assert_eq!(manifest_line_value("  self_role: sub", "self_role"), None);
        let d = std::env::temp_dir().join(format!("rc-checkout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("output/single")).unwrap();
        std::fs::write(d.join("output/single/manifest.yaml"), "topology: single\n").unwrap();
        assert!(!checkout_is_sub(&d));
        std::fs::write(d.join("output/single/manifest.yaml"), "topology: single\nself_role: sub\n").unwrap();
        assert!(checkout_is_sub(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
