#!/bin/bash
# Runs the node-built policy_registry executable (verify|check-removal|--self-test; crate .claude/rust/policy-audit).
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${POLICY_REGISTRY_BIN:-$SDIR/../../rust/policy-audit/target/release/policy_registry}"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[policy_registry] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[policy_registry] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
if ! IFS= read -r -N 4 magic < "$BIN" || [ "$magic" != $'\177ELF' ]; then
  printf '[policy_registry] ERROR normal Rust ELF invalid: %s\n' "$BIN" >&2
  exit 126
fi
exec -a "$SDIR/policy_registry.sh" "$BIN" "$@"
