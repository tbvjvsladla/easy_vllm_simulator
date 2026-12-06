#!/bin/bash
# Runs the node-built runtime_patch_predicate executable, the runtime patch provenance suite (exit 0 all pass / 1 any failure; crate .claude/rust/policy-predicates).
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${RUNTIME_PATCH_PREDICATE_BIN:-$SDIR/../../rust/policy-predicates/target/release/runtime_patch_predicate}"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[runtime_patch_predicate] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[runtime_patch_predicate] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
if ! IFS= read -r -N 4 magic < "$BIN" || [ "$magic" != $'\177ELF' ]; then
  printf '[runtime_patch_predicate] ERROR normal Rust ELF invalid: %s\n' "$BIN" >&2
  exit 126
fi
exec -a "$SDIR/runtime_patch_predicate.sh" "$BIN" "$@"
