#!/bin/bash
# Node blackbox installer — the launcher of `bb_host install` (terraforming_node/rust, src/hostsafety/install.rs).
#   Levels: L1 no reboot (collector · ETA/thermal watchdogs · events · lifecycle · drop-caches · earlyoom) ·
#   L2 netconsole (multi only) · L3 efi_pstore secured (crashkernel/ramoops removed, one reboot by a human).
#   Run by a human with sudo; the default is a dry-run:
#     sudo bash install_node_blackbox.sh --apply --level L1 --manifest output/<topology>/manifest.yaml
#     sudo bash install_node_blackbox.sh --apply --level=L3 --manifest output/<topology>/manifest.yaml
#     sudo bash install_node_blackbox.sh --suggest-ramoops
#   Exit codes: 0 = success (including dry-run) or help · 1 = precondition, install or verification failure ·
#   2 = invalid arguments. `--help` lists every flag (including `--root DIR`, staging under a directory instead of `/`).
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
  printf '[bb-install] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[bb-install] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$BB_BUILD" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[bb-install] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
# The executable finds its sibling assets (watchdog scripts, drop-caches helper, params launchers) from this path.
export TERRAFORMING_OWNER_PATH="$SDIR/install_node_blackbox.sh"
exec "$BIN" install "$@"
