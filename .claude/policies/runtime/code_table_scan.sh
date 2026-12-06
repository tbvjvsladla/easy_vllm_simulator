#!/bin/bash
# Runs the node-built code_table_scan executable (check [...] | --self-test: exit codes and verdict/status values against .claude/rules/codes.tsv; crate .claude/rust/py-boundary-guard).
# Exit codes follow .claude/rules/codes.tsv: the executable missing 127, present but not executable or not an ELF 126 (h32 E1).
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${CODE_TABLE_SCAN_BIN:-$SDIR/../../rust/py-boundary-guard/target/release/code_table_scan}"
if [ ! -e "$BIN" ]; then
  printf '[code_table_scan] ERROR Rust 실행파일이 없다: %s\n' "$BIN" >&2
  printf '[code_table_scan] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" >&2
  exit 127
fi
magic=''
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ] || ! IFS= read -r -N 4 magic < "$BIN" || [ "$magic" != $'\177ELF' ]; then
  printf '[code_table_scan] ERROR 실행할 수 없는 Rust 실행파일(실행 권한 없음 또는 ELF 아님): %s\n' "$BIN" >&2
  exit 126
fi
exec "$BIN" "$@"
