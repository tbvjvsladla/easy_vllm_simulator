#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
case ${1:-} in
    codex) shift; exec codex -m gpt-6.1-terra -c 'model_reasoning_effort="medium"' "$@" ;;
    claude) shift; exec claude --model sonnet --effort medium --permission-mode auto "$@" ;;
    agy)
        shift
        [[ -f .agents/agy-settings.local.json ]] || { echo 'Run bash scripts/init_harness.sh first' >&2; exit 1; }
        exec agy --settings .agents/agy-settings.local.json --model gemini-4-neon-medium "$@" ;;
    *) echo 'Usage: bash scripts/e2e.sh {codex|claude|agy} [args...]' >&2; exit 2 ;;
esac
