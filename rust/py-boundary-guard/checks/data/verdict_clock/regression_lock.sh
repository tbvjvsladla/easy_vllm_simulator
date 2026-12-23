#!/bin/bash
now_utc() { date -u +%F; }
if [[ "$(now_utc)" > \
  "2027-01-01" ]]; then reject; fi
bash -c 'if [[ "$(date -u +%F)" == "2027-01-01" ]]; then reject; fi'
if (( ${EPOCHREALTIME%.*} >= 1798761600 )); then reject; fi

start=$EPOCHSECONDS
if (( EPOCHSECONDS - start > 5 )); then reject; fi
if (( SECONDS > 5 )); then reject; fi
timeout 5 serve
openssl verify -CAfile "$ca" "$cert"
printf '%s\n' "$(date -u +%FT%TZ)" > "$receipt"
printf '%(%FT%TZ)T\n' -1
if [[ "2027-01-01" == "$injected" ]]; then act; fi
converted="$(date -d "$injected" +%F)"
case "$converted" in
  2027-01-01) act ;;
esac
