#!/bin/bash
# Entry points for the delivered native CLIs.
set -eu
case "${1-}" in
  wiki-desk|wiki-desk-gateway|wiki-doc-naming|scan-forbidden-strings|sanitize-check|package-manifest) program="$1"; shift ;;
  *) printf 'Usage: %s {wiki-desk|wiki-desk-gateway|wiki-doc-naming|scan-forbidden-strings|sanitize-check|package-manifest} [ARGS...]\n' "$0" >&2; exit 2 ;;
esac
case "${BASH_SOURCE[0]}" in
  */*) script_dir="${BASH_SOURCE[0]%/*}" ;;
  *) script_dir=. ;;
esac
directory="$(CDPATH= cd -P -- "$script_dir" && pwd -P)"
binary="$directory/target/release/$program"
if [ ! -e "$binary" ]; then
  printf '[%s] Rust executable missing: %s\n' "$program" "$binary" >&2
  printf '[%s] Build with bash %q --offline\n' "$program" "$directory/../../terraforming_node/scripts/build_rust_packages.sh" >&2
  exit 127
fi
magic=''
if [ ! -f "$binary" ] || [ ! -x "$binary" ] || ! IFS= read -r -N 4 magic < "$binary" || [ "$magic" != $'\177ELF' ]; then
  printf '[%s] Invalid Rust executable: %s\n' "$program" "$binary" >&2
  exit 126
fi
exec "$binary" "$@"
