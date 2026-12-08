#!/bin/bash
# Host-safety installer — the launcher of `bb_host host-safety` (terraforming_node/rust, src/hostsafety/host_safety.rs).
#   Installs ① the persistent memwatch unit (easy-vllm-memwatch.service, `@vllm <host_safety.mem_floor_mib> 1`) ② the vllm-drop-caches helper
#   and its single sudoers NOPASSWD line (②b on a discrete-GPU node: the VRAM watchdog copy easy-vllm-vramwatch) ③ earlyoom
#   ⑤ the SBSA hardware watchdog (RuntimeWatchdogSec). ④ kdump is
#   removed: `--with-kdump` is refused (efi_pstore capture is install_node_blackbox.sh --level=L3).
#   Run by a human with sudo (the terraforming "호스트 안전체계" step); the default is a dry-run:
#     sudo bash .claude/skills/terraforming_node/scripts/host_safety/install_host_safety.sh --apply --manifest output/<topology>/manifest.yaml
#   The node values (threshold, GPU memory model, VRAM margin) come only from that manifest; none has a default.
#   See --help for the bb_host exit codes.
# A missing or non-ELF executable is an explicit error (127 if missing, 126 if unusable, with build guidance) before anything else happens.
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd)"
# A Sub carries this launcher at .claude/runtime/host_safety/ (render_sub_env); its executable is the one of the delivered
# terraforming crate built on the Sub (build_rust_packages.sh) — the same place as on the main node.
case "$SDIR" in */.claude/runtime/host_safety) BB_RUST="$SDIR/../../skills/terraforming_node/rust/target/release"; BB_BUILD="$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" ;; *) BB_RUST="$SDIR/../../rust/target/release"; BB_BUILD="$SDIR/../build_rust_packages.sh" ;; esac
BIN="${TERRAFORMING_BIN_DIR:-$BB_RUST}/bb_host"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[host-safety] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[host-safety] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$BB_BUILD" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[host-safety] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
# The executable finds its sibling assets (mem_watchdog.sh, host/vllm-drop-caches.sh) from this path.
export TERRAFORMING_OWNER_PATH="$SDIR/install_host_safety.sh"
exec "$BIN" host-safety "$@"
