#!/bin/bash
# Start the rebuilt node-local owner by its canonical upstream runtime path.
set -euo pipefail
here="$(cd -- "${BASH_SOURCE[0]%/*}" && pwd -P)"
binary="$here/../rust/runtime/target/release/native_single_serve"
magic=''
if [[ -f "$binary" && -x "$binary" ]]; then
  IFS= read -r -N 4 magic < "$binary" || :
fi
if [[ "$magic" != $'\177ELF' ]]; then
  printf '[native-single] rebuild the node-local upstream runtime: %s\n' "$binary" >&2
  if [ ! -e "$binary" ]; then
    exit 127
  fi
  exit 126
fi
exec "$binary" "$@"
