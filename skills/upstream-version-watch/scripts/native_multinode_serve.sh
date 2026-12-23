#!/bin/bash
# Direct normal ELF startup (up incl. --apply, client, down, --self-test); no hand-off to the original .py. Main only.
set -euo pipefail
SCRIPT_PATH=${BASH_SOURCE[0]}
case "$SCRIPT_PATH" in */*) SCRIPT_DIR=${SCRIPT_PATH%/*}; [ -n "$SCRIPT_DIR" ] || SCRIPT_DIR=/ ;; *) SCRIPT_DIR=. ;; esac
SDIR="$(cd "$SCRIPT_DIR" && pwd -P)"
if [ "${EASY_VLLM_UPSTREAM_RUNTIME_MAIN_ROOT+set}" = set ]; then
  runtime_root="$EASY_VLLM_UPSTREAM_RUNTIME_MAIN_ROOT"
  if [ -z "$runtime_root" ]; then
    printf '[native_multinode_serve] ERROR explicit upstream main runtime root is empty\n' >&2
    exit 2
  fi
else
  runtime_root="$SDIR/../rust/runtime-main"
fi
binary="$runtime_root/target/release/native_multinode_serve"
if [ ! -f "$binary" ] || [ ! -x "$binary" ]; then
  printf '[native_multinode_serve] ERROR normal Rust ELF missing/non-executable: %s\n' "$binary" >&2
  if [ ! -e "$binary" ]; then
    exit 127
  fi
  exit 126
fi
magic=''
IFS= read -r -N 4 magic < "$binary" || :
if [ "$magic" != $'\177ELF' ]; then
  printf '[native_multinode_serve] ERROR normal Rust ELF invalid: %s\n' "$binary" >&2
  exit 126
fi
exec -a "$SDIR/native_multinode_serve.sh" "$binary" "$@"
