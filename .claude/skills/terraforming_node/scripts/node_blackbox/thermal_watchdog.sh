#!/bin/bash
# thermal_watchdog.sh — the launcher of `blackbox_watchdog thermal` (terraforming_node/rust, src/hostsafety/thermal_watchdog.rs):
# the thermal/power envelope watchdog of the node blackbox. Two leaky-bucket axes (GPU power from the collector's CSV tail,
# SoC temperature from sysfs) plus an immediate tier on the SoC temperature; a trip kills the serving containers with `docker kill`.
#   bash thermal_watchdog.sh [--dry-run] [name_filter|@vllm] [interval_sec]
#   env: BB_TP_PARAMS · BB_TP_NODE_DIR (or BB_TP_EVENTS) · BB_TP_EVENTS · BB_TP_THERMAL_ROOT · TW_HEARTBEAT_SEC · TW_PIDFILE · BB_TP_DRY_RUN=1
#   Exit codes: 0 = normal end · 1 = precondition failed (no node directory) · 143 = stopped by TERM (`kill <pid>`).
# The resident unit runs the installed copy (`easy-vllm-bb-tp-watchdog thermal @vllm 1`), not this file.
# The process runs as `<this path> thermal …` (`exec -a`). A missing or non-ELF executable is an explicit error (127 if missing, 126 if unusable, with
# build guidance) before anything else happens.
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd)"
case "$SDIR" in */.claude/runtime/node_blackbox) BB_RUST="$SDIR/../../skills/terraforming_node/rust/target/release"; BB_BUILD="$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" ;; *) BB_RUST="$SDIR/../../rust/target/release"; BB_BUILD="$SDIR/../build_rust_packages.sh" ;; esac
BIN="${TERRAFORMING_BIN_DIR:-$BB_RUST}/blackbox_watchdog"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[tp-watchdog] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[tp-watchdog] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$BB_BUILD" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[tp-watchdog] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
exec -a "$SDIR/thermal_watchdog.sh" "$BIN" thermal "$@"
