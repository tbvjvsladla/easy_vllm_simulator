#!/bin/bash
# Explicit node-local build is required before execution.
set -euo pipefail
SDIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$SDIR/../../../.." && pwd)"
BINARY="${BENCH_PRESET_API_BIN:-$SDIR/../rust/target/release/bench_preset_api}"
if [ ! -f "$BINARY" ] || [ ! -x "$BINARY" ]; then
  printf '[bench_preset] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BINARY" >&2
  printf '[bench_preset] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/build_rust.sh" >&2
  if [ ! -e "$BINARY" ]; then
    exit 127
  fi
  exit 126
fi
export BENCH_PRESET_REPO_ROOT="${BENCH_PRESET_REPO_ROOT:-$REPO}"
export BENCH_PRESET_SKILL_DIR="${BENCH_PRESET_SKILL_DIR:-$SDIR/..}"
# The campaign resolver is answered natively (no Python adapter or interpreter is configured or started).
exec "$BINARY" "$@"
