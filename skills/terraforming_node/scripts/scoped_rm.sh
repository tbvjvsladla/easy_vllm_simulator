#!/bin/bash
# `scoped_rm` (plan_26121209 D4 · R2): the only door for deletion, through the node-local Rust executable
# (`terraforming_node/rust`, binary `scoped_rm`, delivered to the sub). Bare `rm` stays denied by both harnesses.
# Installation and build are explicit operations (`build_rust_packages.sh`); a missing or non-executable binary is an
# explicit error (127 if missing, 126 if unusable, with build guidance) before anything else happens.
set -euo pipefail
# Self-contained: builtins only (no `dirname` is looked up in the caller's business PATH, which is never modified).
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${TERRAFORMING_BIN_DIR:-$SDIR/../rust/target/release}/scoped_rm"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[scoped_rm] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[scoped_rm] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/build_rust_packages.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[scoped_rm] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
# The launcher location the program reports as its owner path.
export TERRAFORMING_OWNER_PATH="$SDIR/scoped_rm.sh"
exec "$BIN" "$@"
