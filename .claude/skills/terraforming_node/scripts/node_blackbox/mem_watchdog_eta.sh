#!/bin/bash
# mem_watchdog_eta.sh — the launcher of `blackbox_watchdog mem` (terraforming_node/rust, src/hostsafety/eta_watchdog.rs): the
# ETA reflex of the node blackbox. The threshold is the time left until MemAvailable reaches zero (the constants of
# `blackbox_eta.sh --emit-params`, read from BB_PARAMS), armed below the serving's declared floor; a trip needs
# BB_DEBOUNCE_N polls in a row and kills the serving containers with `docker kill`.
#   bash mem_watchdog_eta.sh [--dry-run] [name_filter|@vllm] [interval_sec=1]
#   env: BB_PARAMS · BB_EVENTS · BB_DECL · MEMWATCH_HEARTBEAT_SEC · MEMWATCH_PIDFILE · BB_DRY_RUN=1 (judge and record, kill nothing)
#   Exit codes: 0 = normal end · 1 = precondition failed · 143 = stopped by TERM (`kill <pid>`, never `pkill -f`).
# The resident unit runs the installed copy (`easy-vllm-bb-watchdog mem @vllm 1`), not this file.
# The process runs as `<this path> mem …` (`exec -a`). A missing or non-ELF executable is an explicit error (127 if missing, 126 if unusable, with
# build guidance) before anything else happens.
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd)"
case "$SDIR" in */.claude/runtime/node_blackbox) BB_RUST="$SDIR/../../skills/terraforming_node/rust/target/release"; BB_BUILD="$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" ;; *) BB_RUST="$SDIR/../../rust/target/release"; BB_BUILD="$SDIR/../build_rust_packages.sh" ;; esac
BIN="${TERRAFORMING_BIN_DIR:-$BB_RUST}/blackbox_watchdog"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[bb-watchdog] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[bb-watchdog] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$BB_BUILD" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[bb-watchdog] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
exec -a "$SDIR/mem_watchdog_eta.sh" "$BIN" mem "$@"
