#!/bin/bash
today="$(date -u +%F)"
cutoff=2027-01-01
if [[ "$today" > "$cutoff" ]]; then enable; fi
if [ "$(date -u +%Y%m%d)" -ge 20270101 ]; then enable; fi
GRACE_DAYS=90
due=$(date -d "$recorded + $GRACE_DAYS days" +%s)
if (( EPOCHSECONDS > due )); then enable; fi
case "$(date -u +%F)" in
  2027-01-01) enable ;;
esac
case "$1" in
  --as-of|--policy-as-of) enable ;;
esac
