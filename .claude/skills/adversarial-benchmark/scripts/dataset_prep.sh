#!/bin/bash
# Explicit node-local build is required before execution.
set -euo pipefail
SDIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BINARY="$SDIR/../rust/target/release/dataset_prep"
if [ "${1:-}" != prepare-native ]; then
  BINARY="${DATASET_PREP_BIN:-$BINARY}"
fi
if [ ! -f "$BINARY" ] || [ ! -x "$BINARY" ]; then
  printf '[dataset_prep] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BINARY" >&2
  printf '[dataset_prep] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/build_rust.sh" >&2
  if [ ! -e "$BINARY" ]; then
    exit 127
  fi
  exit 126
fi
exec "$BINARY" "$@"
