#!/bin/bash
# Discrete GPU guard, including the WSL driver store.
export PATH="$PATH:/usr/lib/wsl/lib"
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
case "$SDIR" in */runtime/node_blackbox) BB_RUST="$SDIR/../../skills/terraforming_node/rust/target/release"; BB_BUILD="$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" ;; *) BB_RUST="$SDIR/../../rust/target/release"; BB_BUILD="$SDIR/../build_rust_packages.sh" ;; esac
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
if [[ "${1:-}" == --supervise ]]; then
  cid="${2:-}"
  [[ "$cid" =~ ^[0-9a-f]{64}$ ]] || exit 2
  shift 2
  # Loss of protection must stop only this launch, even after its name is reused.
  stop_launch() {
    local state
    while true; do
      if state=$(docker inspect --type container --format '{{.State.Running}}' "$cid" 2>&1); then
        case "$state" in
          false) return 0 ;;
          true)
            if docker kill "$cid"; then continue; fi
            echo "[bb-watchdog] kill failed for $cid, retrying" >&2 ;;
          *) echo "[bb-watchdog] unexpected state for $cid: $state" >&2 ;;
        esac
      else
        case "$state" in
          "Error: No such container: $cid"|"Error: No such object: $cid"|"Error response from daemon: No such container: $cid") return 0 ;;
          *) echo "[bb-watchdog] inspect failed for $cid: $state" >&2 ;;
        esac
      fi
      sleep 1
    done
  }
  trap stop_launch EXIT
  bash "$SDIR/vram_watchdog.sh" --container-id "$cid" "$@"
  exit 0
fi
exec -a "$SDIR/vram_watchdog.sh" "$BIN" vram "$@"
