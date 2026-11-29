#!/bin/bash
# Direct normal ELF startup; no install/build/download or Python business fallback.
set -euo pipefail
SCRIPT_PATH=${BASH_SOURCE[0]}
case "$SCRIPT_PATH" in */*) SCRIPT_DIR=${SCRIPT_PATH%/*}; [ -n "$SCRIPT_DIR" ] || SCRIPT_DIR=/ ;; *) SCRIPT_DIR=. ;; esac
SDIR="$(cd "$SCRIPT_DIR" && pwd -P)"
if [ "${EASY_VLLM_RECIPE_RUNTIME_ROOT+set}" = set ]; then
  runtime_root="$EASY_VLLM_RECIPE_RUNTIME_ROOT"
  if [ -z "$runtime_root" ]; then
    printf '[estimate_vram] ERROR explicit upstream runtime root is empty\n' >&2
    exit 2
  fi
else
  runtime_root="$SDIR/../rust/runtime"
fi
binary="$runtime_root/target/release/estimate_vram"
if [ ! -f "$binary" ] || [ ! -x "$binary" ]; then
  printf '[estimate_vram] ERROR normal Rust ELF missing/non-executable: %s\n' "$binary" >&2
  printf '[estimate_vram] build first: bash .claude/skills/terraforming_node/scripts/build_rust_packages.sh\n' >&2
  if [ ! -e "$binary" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$binary" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[estimate_vram] ERROR normal Rust ELF invalid: %s\n' "$binary" >&2
  exit 126
fi
# argv[0] names the skill that owns this launcher (<skill>/rust/runtime/target/release/estimate_vram), never a retired .py path.
exec -a "${SDIR%/*}/rust/runtime/target/release/estimate_vram" "$binary" "$@"
