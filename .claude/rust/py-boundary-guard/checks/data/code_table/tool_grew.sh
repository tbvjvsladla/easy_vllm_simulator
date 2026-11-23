#!/bin/bash
# Variant of tool.sh with a second dynamic exit (the grown count of the ratchet case).
set -u
[ $# -ge 1 ] || exit 3
case "$1" in
  pass) echo 'matched the old spelling' ;;
esac
printf '{"status": "ok"}\n'
false || exit 5
rc=1
[ -n "$1" ] || exit "$rc"
exit "$rc"
