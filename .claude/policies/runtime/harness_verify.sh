#!/bin/bash
# Runs the node-built harness_verify executable, the three-stage completion gate ([--registry ...]; crate .claude/rust/policy-audit).
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${HARNESS_VERIFY_BIN:-$SDIR/../../rust/policy-audit/target/release/harness_verify}"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[harness_verify] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[harness_verify] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
if ! IFS= read -r -N 4 magic < "$BIN" || [ "$magic" != $'\177ELF' ]; then
  printf '[harness_verify] ERROR normal Rust ELF invalid: %s\n' "$BIN" >&2
  exit 126
fi
exec -a "$SDIR/harness_verify.sh" "$BIN" "$@"
