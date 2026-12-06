#!/bin/bash
# Runs the node-built verify_distribution executable ([--json-out PATH]; crate .claude/rust/policy-distribution).
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${VERIFY_DISTRIBUTION_BIN:-$SDIR/../../rust/policy-distribution/target/release/verify_distribution}"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[verify_distribution] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[verify_distribution] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
if ! IFS= read -r -N 4 magic < "$BIN" || [ "$magic" != $'\177ELF' ]; then
  printf '[verify_distribution] ERROR normal Rust ELF invalid: %s\n' "$BIN" >&2
  exit 126
fi
exec -a "$SDIR/verify_distribution.sh" "$BIN" "$@"
