#!/bin/bash
# Legacy host-safety removal — the launcher of `bb_host purge` (terraforming_node/rust, src/hostsafety/purge.rs).
#   Removes what the old installers placed (memwatch unit and copy, drop-caches helper and sudoers line, earlyoom
#   defaults, our GRUB drop-ins and sysctl files, netconsole, stray narrow watchdogs by PID, leftover telemetry); the
#   SBSA watchdog drop-in is kept unless --purge-watchdog. Removal and installation stay separate programs.
#   Precondition: the Phase 0 journal harvest (seed) — waive explicitly with --no-require-seed or point with --seed-dir.
#   Run by a human with sudo; the default is a dry-run:
#     sudo bash purge_host_safety.sh --apply [--purge-packages] [--seed-dir=<path>]
#   Before rebooting, check with sudo (an unreadable grub.cfg is not a clean one):
#     sudo grep -c 'crashkernel=\|reserve_mem=\|ramoops\.' /boot/grub/grub.cfg   # 0 is clean
#   Exit codes: 0 = success (including dry-run) or help · 1 = precondition, removal or verification failure ·
#   2 = invalid arguments.
# A missing or non-ELF executable is an explicit error (127 if missing, 126 if unusable, with build guidance) before anything else happens.
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd)"
# A Sub carries this launcher at .claude/runtime/node_blackbox/ (render_sub_env); its executable is the one of the delivered
# terraforming crate built on the Sub (build_rust_packages.sh) — the same place as on the main node.
case "$SDIR" in */.claude/runtime/node_blackbox) BB_RUST="$SDIR/../../skills/terraforming_node/rust/target/release"; BB_BUILD="$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" ;; *) BB_RUST="$SDIR/../../rust/target/release"; BB_BUILD="$SDIR/../build_rust_packages.sh" ;; esac
BIN="${TERRAFORMING_BIN_DIR:-$BB_RUST}/bb_host"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[purge] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[purge] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$BB_BUILD" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[purge] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
# The executable resolves the repository (node id, seed) from this path.
export TERRAFORMING_OWNER_PATH="$SDIR/purge_host_safety.sh"
exec "$BIN" purge "$@"
