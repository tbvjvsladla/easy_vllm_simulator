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

if [ "$(date -u +%Y%m%d)" -ge 20270101 ] && [ -z "$force" ]; then enable; fi
if [[ "$(date -u +%F)" > "2027-01-01" ]] && [[ -n $label ]]; then enable; fi
if (( EPOCHSECONDS >= 1798761600 )) && (( ready )); then enable; fi
if test "$(date +%s)" -ge 1798761600 && test -f x; then enable; fi
if [[ "$label" == " ]] " ]] && [[ $SECONDS -ge 30 ]]; then notify_timeout; fi
if (( (SECONDS + 1) > 30 )) && (( ready )); then notify_timeout; fi

CUTOFF=1798761600
remaining=$(( CUTOFF - $(date +%s) ))
if (( remaining <= 0 )); then enable; fi
if (( $(date +%s) - 1798761600 >= 0 )); then enable; fi
run_start=$(date +%s)
if (( $(date +%s) - run_start > 30 )); then notify_timeout; fi

if [ "$(date +%Y)" -ge 2027 ]; then enable; fi
if [ "$(date +%Y%m)" -ge 202701 ]; then enable; fi
ym=$(date "+%Y-%m")
cut=2027-01
if [[ "$ym" > "$cut" ]]; then enable; fi
case "$(date -u +%F)" in
  2027-*) enable ;;
  202[7-9]*) enable ;;
esac
if [ "$SECONDS" -ge 2027 ]; then notify_timeout; fi
if [ "$(date +%s)" -ge 2027 ]; then measure_epoch; fi
if [ "$(date -d "$reference" +%Y)" -ge 2027 ]; then decide; fi

now="$(date +%s)"
if [ "$now" -ge 1798761600 ] && [ -f x ]; then enable; fi
if [[ -n "${label:- ]] }" && "$(date -u +%F)" > "2027-01-01" ]] && [[ -n $label ]]; then enable; fi
if [ "$SECONDS" -ge 30 ] && [ -f x ]; then notify_timeout; fi
remaining="$(( 1798761600 - $(date +%s) ))"
if (( remaining <= 0 )); then enable; fi
if (( run_start - $(date +%s) <= 0 )); then measure; fi
case "$(date -d "$reference" +%F)" in
  2027-*) decide ;;
esac

run_day=$(date -u +%Y/%m/%d)
before_day=$(date -d "@$((before_us / 1000000))" +%Y/%m/%d)
if [[ "$run_day" != "$before_day" ]]; then rotate_log; fi
if [[ "$run_day" != "$last_day" ]]; then rotate_log; fi
year_month=$(date -u +%Y-%m)
if [[ "$year_month" != "$last_month" ]]; then rotate_log; fi
