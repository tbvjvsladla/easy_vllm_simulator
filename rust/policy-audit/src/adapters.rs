use std::fs;
use std::path::Path;

pub fn verify(repo: &Path) -> Result<(), String> {
    let read = |path: &str| fs::read_to_string(repo.join(path)).map_err(|e| format!("{path}: {e}"));
    if read("CLAUDE.md")? != "@AGENTS.md\n" {
        return Err("wiring: expected @AGENTS.md".into());
    }
    let entry = read("AGENTS.md")?;
    for term in [
        "claude_code",
        "codex_cli",
        "agy",
        "sonnet",
        "gpt-6.1-terra",
        "gemini-4-neon-medium",
        "reasoning_effort = medium",
        "rules/workflow.md",
        "rules/docs.md",
        "rules/strategy.topology.md",
        "rules/codes.md",
    ] {
        if !entry.contains(term) {
            return Err(format!("wording: AGENTS.md missing {term}"));
        }
    }
    for plane in [
        "rules", "policies", "schemas", "rust", "runtime", "hooks", "skills/",
    ] {
        if entry.contains(&format!(".claude/{plane}")) {
            return Err(format!("old-path: {plane}"));
        }
    }
    for skill in [
        "adversarial-benchmark",
        "hint-publisher",
        "terraforming_node",
        "upstream-version-watch",
        "vllm-recipe-explorer",
        "wiki-desk",
    ] {
        let canonical = repo.join("skills").join(skill);
        if canonical.is_symlink() || !canonical.join("SKILL.md").is_file() {
            return Err(format!("wiring: invalid canonical skill {skill}"));
        }
        for dir in [".agents/skills", ".claude/skills"] {
            let link = repo.join(dir).join(skill);
            if fs::read_link(&link).ok() != Some(Path::new("../../skills").join(skill))
                || !link.join("SKILL.md").is_file()
            {
                return Err(format!("wiring: invalid {dir}/{skill}"));
            }
        }
    }
    Ok(())
}
