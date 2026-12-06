#!/bin/bash
# Runs the node-built py_boundary_guard executable (check [...]: tracked *.py within .claude/policies/py_boundary_allowlist.tsv; crate .claude/rust/py-boundary-guard).
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${PY_BOUNDARY_GUARD_BIN:-$SDIR/../../rust/py-boundary-guard/target/release/py_boundary_guard}"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[py_boundary_guard] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[py_boundary_guard] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
if ! IFS= read -r -N 4 magic < "$BIN" || [ "$magic" != $'\177ELF' ]; then
  printf '[py_boundary_guard] ERROR normal Rust ELF invalid: %s\n' "$BIN" >&2
  exit 126
fi
exec "$BIN" "$@"
