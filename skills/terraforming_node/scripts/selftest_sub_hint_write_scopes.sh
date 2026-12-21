#!/bin/bash
# The `selftest_sub_hint_write_scopes` suite through its node-local Rust executable (`terraforming_node/rust-main`, binary `selftest_sub_hint_write_scopes`; the
# port of `selftest_sub_hint_write_scopes.py`, plan_26111615). Offline fixtures only. Installation and build are explicit operations
# (`build_rust_packages.sh`); a missing or non-executable binary is an explicit error (127 if missing, 126 if unusable, with build guidance). There is no
# Python route.
set -euo pipefail
# Self-contained: builtins only (no `dirname` is looked up in the caller's PATH).
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${TERRAFORMING_BIN_DIR:-$SDIR/../rust-main/target/release}/selftest_sub_hint_write_scopes"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[selftest_sub_hint_write_scopes] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[selftest_sub_hint_write_scopes] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/build_rust_packages.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[selftest_sub_hint_write_scopes] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
# The scripts directory under test (the retired program's location, never user intent; the file itself need not exist).
export TERRAFORMING_OWNER_PATH="$SDIR/selftest_sub_hint_write_scopes.sh"
exec "$BIN" "$@"
