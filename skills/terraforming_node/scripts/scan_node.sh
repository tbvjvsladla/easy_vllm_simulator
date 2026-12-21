#!/bin/bash
# Scanner command line and self-checks through the node-local Rust executable (B build, `scan_node`). Installation and build
# are explicit operations. A missing or non-executable file produces exit 127 or 126 and build guidance.
# `--narrow-env-mode` alone (plan_26112012 #2) narrows the main
# workspace's envs/.env to mode & 0o600; the workspace is the root of SCAN_NODE_OWNER_PATH below, never an argument.
set -euo pipefail
# Logical directory (no symbolic link is resolved): the default owner is this script's lexical path.
# Self-contained: builtins only (no `dirname` is looked up in the caller's business PATH, which is never modified).
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${SCAN_NODE_BIN:-$SDIR/../../adversarial-benchmark/rust/target/release/scan_node}"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[scan_node] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[scan_node] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/../../adversarial-benchmark/scripts/build_rust.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[scan_node] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
# `SCAN_NODE_VALIDATE_ONLY=1` returns 0 after the ELF and executable-bit checks.
if [ "${SCAN_NODE_VALIDATE_ONLY:-}" = 1 ]; then
  exit 0
fi
# Record the caller's plumbing values for probe children. A missing carrier means the caller had the variable unset.
if [ -z "${SCAN_NODE_CALLER_ENV+x}" ]; then
  export SCAN_NODE_CALLER_ENV=1
  for suffix in OWNER_PATH VALIDATE_ONLY; do
    plumbing="SCAN_NODE_$suffix"
    carrier="SCAN_NODE_CALLER_$suffix"
    if [ -n "${!plumbing+x}" ]; then
      export "$carrier=${!plumbing}"
    else
      unset "$carrier"
    fi
  done
fi
unset SCAN_NODE_VALIDATE_ONLY
export SCAN_NODE_OWNER_PATH="${SCAN_NODE_OWNER_PATH:-$SDIR/scan_node.sh}"
exec "$BIN" "$@"
