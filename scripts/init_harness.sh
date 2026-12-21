#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
if (( $# )); then echo 'Usage: bash scripts/init_harness.sh' >&2; exit 2; fi
umask 077
set -C
mkdir -p .claude .agents
[[ -r .codex/config.toml ]] || { echo 'Missing tracked .codex/config.toml' >&2; exit 1; }
if [[ ! -e .claude/settings.local.json ]]; then
    printf '%s\n' '{"permissions":{"allow":["Bash(cd *)"]}}' > .claude/settings.local.json
fi
if [[ ! -e .agents/agy-settings.local.json ]]; then
    [[ $HOME =~ ^/[-a-zA-Z0-9_./[:blank:]]+$ ]] || { echo 'Unsupported HOME' >&2; exit 1; }
    cat >.agents/agy-settings.local.json <<JSON
{
  "agentMode": "accept-edits",
  "toolPermission": "always-proceed",
  "permissions": {
    "deny": ["command(git push --force)", "command(git push -f)", "command(git push --force-with-lease)",
             "command(git reset --hard)", "command(git clean -f)", "command(git clean -fd)", "command(git clean -fdx)",
             "command(git filter-branch)", "command(git filter-repo)", "command(git branch -D)",
             "write_file($HOME/.claude)", "write_file($HOME/.codex)", "write_file($HOME/.gemini)"],
    "ask": ["command(git push)", "command(git rebase)"]
  }
}
JSON
fi
git config core.hooksPath .githooks
