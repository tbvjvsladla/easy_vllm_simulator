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
    TMPL=skills/terraforming_node/sub_node/agy-settings.template.json
    [[ -r $TMPL ]] || { echo "Missing tracked $TMPL" >&2; exit 1; }
    command -v jq >/dev/null 2>&1 || { echo 'Missing jq for rendering agy settings' >&2; exit 1; }
    HOME_NORM=${HOME%/}
    WS=$(pwd -P)
    WS_NORM=${WS%/}
    for p in "$HOME_NORM" "$WS_NORM"; do
        [[ -n $p && $p =~ ^/[-a-zA-Z0-9_./[:blank:]]+$ && "/$p/" != *"/../"* && "/$p/" != *"/./"* ]] \
            || { echo "Unsupported path for agy settings: $p" >&2; exit 1; }
    done
    jq --arg ws "$WS_NORM" --arg home "$HOME_NORM" '
      .permissions.deny |= (
        map(
          gsub("\\{\\{ WORKSPACE_PATH \\}\\}"; $ws)
        )
        | map(select(
            . != "command(git push *)"
            and . != "command(git fetch *)"
            and . != "command(git pull *)"
            and . != "command(git remote *)"
          ))
        | . + [
            "write_file(\($home)/.claude)",
            "write_file(\($home)/.codex)",
            "write_file(\($home)/.gemini)"
          ]
        | unique
      )
    ' "$TMPL" > .agents/agy-settings.local.json
fi
git config core.hooksPath .githooks
