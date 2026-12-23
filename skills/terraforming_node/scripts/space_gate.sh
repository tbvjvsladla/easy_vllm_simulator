#!/bin/bash
# `space_gate` (plan_26121214): the managed PreToolUse hook that judges writes outside the workspace against the
# registered external spaces ledger at run time, through the node-local Rust executable (`terraforming_node/rust`,
# binary `space_gate`, delivered to the sub). A missing or non-executable binary is an explicit error (127/126, a
# non-blocking hook error — never 2, which would block the Bash that rebuilds it); the permission drift check reports
# a missing gate fail-closed.
set -euo pipefail
# Self-contained: builtins only (no `dirname` is looked up in the caller's business PATH, which is never modified).
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${TERRAFORMING_BIN_DIR:-$SDIR/../rust/target/release}/space_gate"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[space_gate] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[space_gate] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/build_rust_packages.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[space_gate] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
# The launcher location the program reports as its owner path.
export TERRAFORMING_OWNER_PATH="$SDIR/space_gate.sh"
exec "$BIN" "$@"
