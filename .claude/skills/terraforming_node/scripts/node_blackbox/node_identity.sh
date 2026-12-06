#!/bin/bash
# node_identity.sh — the launcher of `bb_host identity` (terraforming_node/rust, src/hostsafety/identity.rs): the single
# node_id resolver (SKILL.md §2.7.6). node_id ::= manifest nodes[].role slug, scheme ^[a-z][a-z0-9-]{0,31}$.
#   bash node_identity.sh --resolve [--repo <path>] [--node-id <slug>]
#   Exit codes: 0 = resolved (one slug line on stdout), self-test passed or help ·
#   1 = resolution or self-test failure · 2 = invalid arguments. There is no hostname fallback.
# Priority, highest first: explicit --node-id · manifest self_role (a Sub) · the only `role: main` (the main node).
# This file is run, not sourced. A missing or non-ELF executable is an explicit error (127 if missing, 126 if unusable, with build guidance).
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd)"
# A Sub carries this launcher at .claude/runtime/node_blackbox/ (render_sub_env); its executable is the one of the delivered
# terraforming crate built on the Sub (build_rust_packages.sh) — the same place as on the main node.
case "$SDIR" in */.claude/runtime/node_blackbox) BB_RUST="$SDIR/../../skills/terraforming_node/rust/target/release"; BB_BUILD="$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" ;; *) BB_RUST="$SDIR/../../rust/target/release"; BB_BUILD="$SDIR/../build_rust_packages.sh" ;; esac
BIN="${TERRAFORMING_BIN_DIR:-$BB_RUST}/bb_host"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[node-identity] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[node-identity] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$BB_BUILD" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[node-identity] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
# The executable derives the default --repo from this path.
export TERRAFORMING_OWNER_PATH="$SDIR/node_identity.sh"
exec "$BIN" identity "$@"
