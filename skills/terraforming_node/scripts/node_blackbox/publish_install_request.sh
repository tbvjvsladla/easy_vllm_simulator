#!/bin/bash
# `publish_install_request.py` through the node-local Rust executable (`terraforming_node/rust-main`, binary `publish_install_request`). Same command line, exit
# codes, text and files as the original. Installation and build are explicit operations (`build_rust_packages.sh`); a missing
# or non-executable binary is an explicit error (127 if missing, 126 if unusable, with build guidance) before anything else happens. There is no Python
# route and no silent start of another program.
set -euo pipefail
# Self-contained: builtins only (no `dirname` is looked up in the caller's business PATH, which is never modified).
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
# Main-only launcher (`terraforming_node/rust-main`, never delivered to a Sub).
BB_RUST="$SDIR/../../rust-main/target/release"
BB_BUILD="$SDIR/../build_rust_packages.sh"
BIN="${TERRAFORMING_BIN_DIR:-$BB_RUST}/publish_install_request"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[publish_install_request] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[publish_install_request] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$BB_BUILD" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[publish_install_request] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
# `__file__` of the program this one stands for (its location, never user intent): the sibling `publish_install_request.py` path.
export TERRAFORMING_OWNER_PATH="$SDIR/publish_install_request.sh"
exec "$BIN" "$@"
