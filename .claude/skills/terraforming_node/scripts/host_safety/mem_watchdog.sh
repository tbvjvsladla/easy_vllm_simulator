#!/bin/bash
# mem_watchdog.sh — the launcher of `mem_watchdog` (terraforming_node/rust, src/hostsafety/mem_watchdog.rs): the memory
# reflex of the host-safety layer. Below a MemAvailable threshold it kills the serving: `docker kill` on the containers a
# filter selects (container mode), or TERM→grace→KILL on a native serving's process group (pgid mode).
#   bash mem_watchdog.sh <name_filter|@vllm> <threshold_mib> [interval_sec=1]   (threshold = manifest host_safety.mem_floor_mib; no default)
#   bash mem_watchdog.sh --pgid <N> --starttime <S> --thresh-mib <T> [--interval-s <I>]
#   Exit codes: 0 = pgid target gone · 2 = usage error / arming refused · 143 = stopped by TERM (`kill <pid>`, never `pkill -f`).
# The resident unit does not use this file: it runs the installed copy `/usr/local/sbin/easy-vllm-memwatch @vllm <floor> 1`.
# The process runs as `<this path> …` (`exec -a`), so verify and purge find a narrow instance by the argv name of this file.
# A missing or non-ELF executable is an explicit error (127 if missing, 126 if unusable, with build guidance) before anything else happens.
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd)"
# A Sub carries this launcher at .claude/runtime/host_safety/ (render_sub_env); its executable is the one of the delivered
# terraforming crate built on the Sub (build_rust_packages.sh) — the same place as on the main node.
case "$SDIR" in */.claude/runtime/host_safety) BB_RUST="$SDIR/../../skills/terraforming_node/rust/target/release"; BB_BUILD="$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" ;; *) BB_RUST="$SDIR/../../rust/target/release"; BB_BUILD="$SDIR/../build_rust_packages.sh" ;; esac
BIN="${TERRAFORMING_BIN_DIR:-$BB_RUST}/mem_watchdog"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[mem-watchdog] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[mem-watchdog] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$BB_BUILD" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[mem-watchdog] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
exec -a "$SDIR/mem_watchdog.sh" "$BIN" "$@"
