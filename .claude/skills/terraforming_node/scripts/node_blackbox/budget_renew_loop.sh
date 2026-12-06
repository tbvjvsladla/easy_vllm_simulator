#!/bin/bash
# budget_renew_loop.sh — the launcher of `blackbox_session renew-loop` (terraforming_node/rust, src/renew_loop.rs): the
# resident sidecar that keeps a serving's budget declaration alive (W-7). It ends by itself, without renewing, when its
# target is gone, and says why.
#   bash budget_renew_loop.sh --node-dir <docs/logs/<node_id>> --container <name> [--ttl-s <s>] [--interval-s <s>] [--once]
#   bash budget_renew_loop.sh --node-dir <docs/logs/<node_id>> --pgid <N> --starttime <S> [same options]   (native serving)
#   Exit codes: 0 = target gone / --once renewed / declaration superseded · 2 = usage error · 5 = renewal failed.
# The process runs as `<this path> renew-loop …` (`exec -a`), so a teardown that finds the loop by argv matches this file name.
# A missing or non-ELF executable is an explicit error (127 if missing, 126 if unusable, with build guidance) before anything else happens.
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd)"
# A Sub carries this launcher at .claude/runtime/node_blackbox/ (render_sub_env); its executable is the one of the delivered
# terraforming crate built on the Sub (build_rust_packages.sh) — the same place as on the main node.
case "$SDIR" in */.claude/runtime/node_blackbox) BB_RUST="$SDIR/../../skills/terraforming_node/rust/target/release"; BB_BUILD="$SDIR/../../skills/terraforming_node/scripts/build_rust_packages.sh" ;; *) BB_RUST="$SDIR/../../rust/target/release"; BB_BUILD="$SDIR/../build_rust_packages.sh" ;; esac
BIN="${TERRAFORMING_BIN_DIR:-$BB_RUST}/blackbox_session"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[budget-renew] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[budget-renew] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$BB_BUILD" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$BIN" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[budget-renew] ERROR Rust 실행파일이 ELF 가 아니다: %s\n' "$BIN" >&2
  exit 126
fi
export TERRAFORMING_OWNER_PATH="$SDIR/budget_renew_loop.sh"
exec -a "$SDIR/budget_renew_loop.sh" "$BIN" renew-loop "$@"
