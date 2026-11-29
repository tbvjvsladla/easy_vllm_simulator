#!/bin/bash
# Runs the node-built claim_predicates executable: every registry clause predicate, JSON verdict on stdout, exit 0 PASS / 1 FAIL ([--clause ID]... | --list; crate .claude/rust/policy-predicates).
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${CLAIM_PREDICATES_BIN:-$SDIR/../../rust/policy-predicates/target/release/claim_predicates}"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[claim_predicates] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[claim_predicates] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
if ! IFS= read -r -N 4 magic < "$BIN" || [ "$magic" != $'\177ELF' ]; then
  printf '[claim_predicates] ERROR normal Rust ELF invalid: %s\n' "$BIN" >&2
  exit 126
fi
exec -a "$SDIR/claim_predicates.sh" "$BIN" "$@"
