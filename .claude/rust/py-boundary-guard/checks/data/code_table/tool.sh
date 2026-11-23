#!/bin/bash
# Planted shell script (fx/scripts/tool.sh): literal, dynamic, quoted and here-document exits, an inline JSON value
# and a case pattern holding the old spelling.
set -u
[ $# -ge 1 ] || exit 3
case "$1" in
  pass) echo 'matched the old spelling' ;;
  *) echo 'exit 8 inside quotes is not an exit' ;;
esac
cat <<EOF
exit 9 inside a here-document is not an exit
EOF
printf '{"status": "ok"}\n'
false || exit 5
rc=1
exit "$rc"
