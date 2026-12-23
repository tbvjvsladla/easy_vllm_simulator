#!/bin/bash
# Explicit node-local build is required before execution.
set -euo pipefail
SDIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BINARY="${RENDER_SWEEP_MAP_BIN:-$SDIR/../rust/target/release/render_sweep_map}"
if [ ! -f "$BINARY" ] || [ ! -x "$BINARY" ]; then
  printf '[render_sweep_map] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BINARY" >&2
  printf '[render_sweep_map] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/build_rust.sh" >&2
  if [ ! -e "$BINARY" ]; then
    exit 127
  fi
  exit 126
fi
exec "$BINARY" "$@"
