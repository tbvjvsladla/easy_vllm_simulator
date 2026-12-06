#!/bin/bash
# Runs the node-built evidence_publisher executable (init, append-raw, set-narrative, finalize, ...; crate .claude/rust/policy-publisher).
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${EVIDENCE_PUBLISHER_BIN:-$SDIR/../../rust/policy-publisher/target/release/evidence_publisher}"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[evidence_publisher] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[evidence_publisher] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
if ! IFS= read -r -N 4 magic < "$BIN" || [ "$magic" != $'\177ELF' ]; then
  printf '[evidence_publisher] ERROR normal Rust ELF invalid: %s\n' "$BIN" >&2
  exit 126
fi
exec -a "$SDIR/evidence_publisher.sh" "$BIN" "$@"
