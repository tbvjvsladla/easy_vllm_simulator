#!/bin/bash
# Proof-of-capture gate — the launcher of `bb_host verify` (terraforming_node/rust, src/hostsafety/verify.rs).
#   --check        non-destructive checks (default); checks that need a crash stay pending
#   --crash-test   DESTRUCTIVE forced kernel panic and reboot (gates: no vLLM container running, a capture path,
#                  --confirm=CRASH-<hostname>)
#   --post-crash   after the reboot: efi_pstore landing confirmed → capture_proven in capture_verified.json
#   Run by a human with sudo:  sudo bash verify_node_blackbox.sh --check
#   Exit codes: 0 = no failed checks or help · 1 = precondition or check failure · 2 = invalid arguments ·
#   3 = crash test refused.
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
  printf '[bb-verify] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[bb-verify] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$BB_BUILD" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[bb-verify] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
# The executable finds the engine launchers and the watchdog scripts it tests from this path.
export TERRAFORMING_OWNER_PATH="$SDIR/verify_node_blackbox.sh"
exec "$BIN" verify "$@"
