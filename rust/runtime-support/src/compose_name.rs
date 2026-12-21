//! The docker compose project-name rule, shared by every owner that turns a name into a compose project.
//!
//! A serving config name becomes `COMPOSE_PROJECT_NAME` (`vllm_<name>_project`), and a campaign cell id IS its serving config
//! name, so the recipe explorer (which writes the triplet) and the campaign declaration (which names the cell) must accept
//! exactly the same names. This is the one predicate both ask; neither keeps its own pattern.

/// The rule as text, for messages: `[a-z0-9][a-z0-9_-]*` (no dot, no capital, no space).
pub const COMPOSE_NAME_RULE: &str = "[a-z0-9][a-z0-9_-]*";

/// Whether `name` is a valid compose project name under [`COMPOSE_NAME_RULE`]. One trailing newline is tolerated, as the
/// explorer's original Python `re.match(r"^…$")` did for names read from YAML scalars.
pub fn compose_name_ok(name: &str) -> bool {
    let name = name.strip_suffix('\n').unwrap_or(name);
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::compose_name_ok;

    #[test]
    fn dots_capitals_and_leading_marks_are_refused() {
        // camp-26120915: declared cell ids the explorer later refused.
        for bad in ["granite-4.2-8b-v035", "qwen3.5-4b-v035", "Qwen3-4b", "-x", "_cell", "", "a b"] {
            assert!(!compose_name_ok(bad), "{bad:?}");
        }
        for good in ["granite-42-8b-v035", "qwen35-4b-v035", "gpt-oss-20b-v035", "a_b-1", "x\n"] {
            assert!(compose_name_ok(good), "{good:?}");
        }
    }
}
