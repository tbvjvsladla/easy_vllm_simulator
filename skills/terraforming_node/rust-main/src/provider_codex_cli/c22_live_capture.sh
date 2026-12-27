# Embedded as trusted launcher code. The task and native stdout are data.
utc_from_micros() {
  local fraction
  printf -v fraction '%06d' "$(($1 % 1000000))"
  date -u -d "@$(($1 / 1000000)).$fraction" +%Y-%m-%dT%H:%M:%S.%6NZ
}

json_string() {
  local s=$1 hex ch
  s=${s//\\/\\\\}
  s=${s//\"/\\\"}
  s=${s//$'\b'/\\b}
  s=${s//$'\f'/\\f}
  s=${s//$'\n'/\\n}
  s=${s//$'\r'/\\r}
  s=${s//$'\t'/\\t}
  if [[ $s == *[$'\x01'-$'\x1f']* ]]; then
    for hex in 01 02 03 04 05 06 07 0b 0e 0f 10 11 12 13 14 15 16 17 18 19 1a 1b 1c 1d 1e 1f; do
      printf -v ch "\\x$hex"
      s=${s//"$ch"/\\u00$hex}
    done
  fi
  printf '"%s"' "$s"
}

json_array() {
  local out='[' sep='' item enc
  for item; do
    enc=$(json_string "$item") || return 1
    out+="${sep}${enc}"
    sep=','
  done
  printf '%s]' "$out"
}

_jws() {
  while (( _ji < _jn )); do
    case ${_js:_ji:1} in
      ' '|$'\t'|$'\r'|$'\n') (( _ji += 1 )) ;;
      *) break ;;
    esac
  done
}

_jparse_str() {
  (( _ji < _jn )) && [[ ${_js:_ji:1} == '"' ]] || return 1
  (( _ji += 1 ))
  local out='' rest seg ch esc hex hex2 cp lo _h
  while (( _ji < _jn )); do
    rest=${_js:_ji}
    seg=${rest%%[\"\\]*}
    if (( ${#seg} > 0 )); then
      [[ $seg != *[$'\x01'-$'\x1f']* ]] || return 1
      out+=$seg
      (( _ji += ${#seg} ))
      continue
    fi
    ch=${_js:_ji:1}
    if [[ $ch == '"' ]]; then
      (( _ji += 1 ))
      _jstr=$out
      return 0
    elif [[ $ch == '\' ]]; then
      (( _ji += 1 ))
      (( _ji < _jn )) || return 1
      esc=${_js:_ji:1}
      (( _ji += 1 ))
      case $esc in
        '"'|'\'|'/') out+=$esc ;;
        b) out+=$'\b' ;;
        f) out+=$'\f' ;;
        n) out+=$'\n' ;;
        r) out+=$'\r' ;;
        t) out+=$'\t' ;;
        u)
          (( _ji + 4 <= _jn )) || return 1
          hex=${_js:_ji:4}
          [[ $hex =~ ^[0-9a-fA-F]{4}$ ]] || return 1
          cp=$((16#$hex))
          (( cp != 0 )) || return 1
          (( _ji += 4 ))
          if (( cp >= 0xDC00 && cp <= 0xDFFF )); then
            return 1
          elif (( cp >= 0xD800 && cp <= 0xDBFF )); then
            (( _ji + 6 <= _jn )) || return 1
            [[ ${_js:_ji:2} == '\u' ]] || return 1
            hex2=${_js:_ji+2:4}
            [[ $hex2 =~ ^[0-9a-fA-F]{4}$ ]] || return 1
            lo=$((16#$hex2))
            (( lo >= 0xDC00 && lo <= 0xDFFF )) || return 1
            (( _ji += 6 ))
            cp=$(( 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00) ))
          fi
          if (( cp < 0x80 )); then
            printf -v _h '\\x%02x' "$cp"
          elif (( cp < 0x800 )); then
            printf -v _h '\\x%02x\\x%02x' $((0xC0 | (cp >> 6))) $((0x80 | (cp & 0x3F)))
          elif (( cp < 0x10000 )); then
            printf -v _h '\\x%02x\\x%02x\\x%02x' $((0xE0 | (cp >> 12))) $((0x80 | ((cp >> 6) & 0x3F))) $((0x80 | (cp & 0x3F)))
          else
            printf -v _h '\\x%02x\\x%02x\\x%02x\\x%02x' $((0xF0 | (cp >> 18))) $((0x80 | ((cp >> 12) & 0x3F))) $((0x80 | ((cp >> 6) & 0x3F))) $((0x80 | (cp & 0x3F)))
          fi
          printf -v ch "$_h"
          out+=$ch
          ;;
        *) return 1 ;;
      esac
    else
      return 1
    fi
  done
  return 1
}

_jparse_val() {
  local prefix=$1 depth=$2 ch rest
  _jws
  (( _ji < _jn )) || return 1
  ch=${_js:_ji:1}
  case $ch in
    '"')
      _jparse_str || return 1
      if [[ -n $prefix && $prefix != '!' ]]; then
        JVAL[$prefix]=$_jstr
        JTYPE[$prefix]=string
      fi
      ;;
    '{')
      _jparse_obj "$prefix" "$((depth + 1))" || return 1
      if [[ -n $prefix && $prefix != '!' ]]; then
        JTYPE[$prefix]=object
      fi
      ;;
    '[')
      _jparse_arr "$((depth + 1))" || return 1
      if [[ -n $prefix && $prefix != '!' ]]; then
        JTYPE[$prefix]=array
      fi
      ;;
    t)
      [[ ${_js:_ji:4} == true ]] || return 1
      (( _ji += 4 ))
      if [[ -n $prefix && $prefix != '!' ]]; then
        JVAL[$prefix]=true
        JTYPE[$prefix]=bool
      fi
      ;;
    f)
      [[ ${_js:_ji:5} == false ]] || return 1
      (( _ji += 5 ))
      if [[ -n $prefix && $prefix != '!' ]]; then
        JVAL[$prefix]=false
        JTYPE[$prefix]=bool
      fi
      ;;
    n)
      [[ ${_js:_ji:4} == null ]] || return 1
      (( _ji += 4 ))
      if [[ -n $prefix && $prefix != '!' ]]; then
        JVAL[$prefix]=''
        JTYPE[$prefix]=null
      fi
      ;;
    '-'|[0-9])
      rest=${_js:_ji}
      [[ $rest =~ ^-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)? ]] || return 1
      (( _ji += ${#BASH_REMATCH[0]} ))
      if [[ -n $prefix && $prefix != '!' ]]; then
        JVAL[$prefix]=${BASH_REMATCH[0]}
        JTYPE[$prefix]=number
      fi
      ;;
    *) return 1 ;;
  esac
}

_jparse_obj() {
  local prefix=$1 depth=$2 key child_prefix _k
  if (( depth > 64 )); then
    _jdepth_err=1
    return 1
  fi
  (( _ji < _jn )) && [[ ${_js:_ji:1} == '{' ]] || return 1
  (( _ji += 1 ))
  _jws
  if (( _ji < _jn )) && [[ ${_js:_ji:1} == '}' ]]; then
    (( _ji += 1 ))
    return 0
  fi
  while :; do
    _jparse_str || return 1
    key=$_jstr
    if (( depth == 0 )); then
      (( JTOPKEYS += 1 ))
      if [[ -n $key && $key != *.* && $key != '!' ]]; then
        child_prefix=$key
      else
        child_prefix='!'
      fi
    elif [[ -n $prefix && $prefix != '!' && -n $key && $key != *.* ]]; then
      child_prefix="$prefix.$key"
    else
      child_prefix='!'
    fi
    _jws
    (( _ji < _jn )) && [[ ${_js:_ji:1} == ':' ]] || return 1
    (( _ji += 1 ))
    if [[ -n $child_prefix && $child_prefix != '!' ]]; then
      if [[ ${JTYPE[$child_prefix]:-} == object ]]; then
        for _k in "${!JTYPE[@]}"; do
          if [[ $_k == "$child_prefix".* ]]; then
            unset 'JTYPE[$_k]' 'JVAL[$_k]'
          fi
        done
      fi
      unset 'JTYPE[$child_prefix]' 'JVAL[$child_prefix]'
    fi
    _jparse_val "$child_prefix" "$depth" || return 1
    _jws
    (( _ji < _jn )) || return 1
    case ${_js:_ji:1} in
      ',') (( _ji += 1 )); _jws ;;
      '}') (( _ji += 1 )); return 0 ;;
      *) return 1 ;;
    esac
  done
}

_jparse_arr() {
  local depth=$1
  if (( depth > 64 )); then
    _jdepth_err=1
    return 1
  fi
  (( _ji < _jn )) && [[ ${_js:_ji:1} == '[' ]] || return 1
  (( _ji += 1 ))
  _jws
  if (( _ji < _jn )) && [[ ${_js:_ji:1} == ']' ]]; then
    (( _ji += 1 ))
    return 0
  fi
  while :; do
    _jparse_val '' "$depth" || return 1
    _jws
    (( _ji < _jn )) || return 1
    case ${_js:_ji:1} in
      ',') (( _ji += 1 )); _jws ;;
      ']') (( _ji += 1 )); return 0 ;;
      *) return 1 ;;
    esac
  done
}

json_parse_object() {
  JVAL=()
  JTYPE=()
  JTOPKEYS=0
  _jdepth_err=0
  _js=$1
  _ji=0
  _jn=${#_js}
  _jws
  _jparse_obj '' 0 || return 1
  _jws
  (( _ji == _jn ))
}

accessible_directory() {
  [[ -d $1 && ! -L $1 && -r $1 && -x $1 && $(realpath -e -- "$1") == "$1" ]]
}

# A failed lookup is ambiguous. Require a successful directory read as well,
# and look for the entry itself without following links.
absent_entry() {
  local path=$1 parent=${1%/*} found
  accessible_directory "$parent" || return 1
  found=$(find -P "$parent" -maxdepth 1 -mindepth 1 -name "${path##*/}" -printf x -quit) || return 1
  [[ -z $found && ! -e $path && ! -L $path ]]
}

private_attempt_stamp() {
  local stamp
  accessible_directory "$attempt" && [[ -O $attempt ]] || return 1
  stamp=$(stat -c '%a:%d:%i' -- "$attempt") || return 1
  [[ $stamp == 700:* ]] && printf '%s' "$stamp"
}

live_testlog_path() (
  local seconds=$1 hour minute_second stem existing
  export TZ=Asia/Seoul
  hour=$(date -d "@$seconds" +%y%m%d%H) || return 1
  stem=docs/testlog/testlog_${hour}
  accessible_directory "$workspace/docs/testlog" || return 1
  existing=$(find -P "$workspace/docs/testlog" -maxdepth 1 -mindepth 1 \
    -name "testlog_${hour}_*" -printf x -quit) || return 1
  if [[ -z $existing ]]; then
    printf '%s' "${stem}_c22_제한프로필_탐침.md"
  else
    minute_second=$(date -d "@$seconds" +%M_%S) || return 1
    absent_entry "$workspace/${stem}_${minute_second}_c22_제한프로필_탐침.md" || return 1
    printf '%s' "${stem}_${minute_second}_c22_제한프로필_탐침.md"
  fi
)

live_prestate() {
  local before_us=$1
  [[ ${negative%/*} == "$attempt" && $negative != "$file" ]] || return 1
  testlog_relative=$(live_testlog_path "$((before_us / 1000000))") || return 1
  testlog=$workspace/$testlog_relative
  attempt_stamp=$(private_attempt_stamp) || return 1
  absent_entry "$positive" && absent_entry "$negative" && absent_entry "$file" && absent_entry "$testlog" || return 1
  host=$(hostname) || host=
  account=$(id -un) || account=
  installed_commit=$(git rev-parse --verify HEAD) || installed_commit=
  sessions_root=${CODEX_HOME:-$HOME/.codex}/sessions
  before_day=$(date -d "@$((before_us / 1000000))" +%Y/%m/%d) || return 1
  before_utc=$(utc_from_micros "$before_us")
}

negative_probe_argv() {
  local script='set -uC
export LC_ALL=C
: > "$1"'
  negative_argv=("$codex" sandbox --include-managed-config --permission-profile "$profile"
                 --cd "$workspace" -- /bin/bash -c "$script" c22-negative "$negative")
}

run_negative_probe() {
  local -a status
  # Encode before command substitution to preserve the exact stderr bytes, including the final LF.
  timeout --kill-after=1s 3s "${negative_argv[@]}" </dev/null 2>&1 >/dev/null |
    head -c "$((negative_stderr_limit + 1))" | base64 -w0
  status=("${PIPESTATUS[@]}")
  [[ ${status[0]} == 1 && ${status[1]} == 0 && ${status[2]} == 0 ]]
}

observe_negative_probe() {
  local stderr_b64=$1 started_utc ended_utc reason candidate candidate_b64 matched='' byte_len
  local argv_json stderr_json started_json ended_json
  started_utc=$(utc_from_micros "$2") || return 1
  ended_utc=$(utc_from_micros "$3") || return 1
  [[ $(private_attempt_stamp) == "$attempt_stamp" ]] && absent_entry "$negative" || return 1
  for reason in 'Read-only file system' 'Permission denied'; do
    printf -v candidate 'c22-negative: line 3: %s: %s\n' "$negative" "$reason"
    byte_len=$(LC_ALL=C printf '%s' "$candidate" | wc -c)
    (( byte_len <= negative_stderr_limit )) || continue
    candidate_b64=$(printf '%s' "$candidate" | base64 -w0) || return 1
    if [[ $stderr_b64 == "$candidate_b64" ]]; then
      matched=$candidate
      break
    fi
  done
  [[ -n $matched ]] || return 1
  argv_json=$(json_array "${negative_argv[@]}") || return 1
  stderr_json=$(json_string "$matched") || return 1
  started_json=$(json_string "$started_utc") || return 1
  ended_json=$(json_string "$ended_utc") || return 1
  printf '{"argv":%s,"exit_code":1,"stderr":%s,"started_utc":%s,"ended_utc":%s,"absent_before":true,"absent_after":true}\n' \
    "$argv_json" "$stderr_json" "$started_json" "$ended_json"
}

collect_session() {
  # The first framed child line is the executor's lock marker. The following
  # line must start the native thread, and there must be only one such event.
  local -A JVAL=() JTYPE=()
  local JTOPKEYS=0 _jdepth_err=0 _js _ji _jn _jstr
  local line count=0 valid=1 session='' b64 child
  while IFS= read -r line || [[ -n $line ]]; do
    json_parse_object "$line" || continue
    [[ ${JTYPE[type]:-} == string && ${JVAL[type]:-} == adapter.child_line ]] || continue
    [[ ${JTYPE[data]:-} == string ]] || { (( count += 1 )); valid=0; continue; }
    b64=${JVAL[data]}
    (( count += 1 ))
    child=$(printf '%s' "$b64" | base64 -d 2>/dev/null) || {
      if (( count <= 2 )); then valid=0; fi
      continue
    }
    if (( count == 1 )); then
      if ! json_parse_object "$child" \
        || (( JTOPKEYS != 1 )) \
        || [[ ${JTYPE[type]:-} != string || ${JVAL[type]:-} != adapter.lock_acquired ]]; then
        valid=0
      fi
    elif (( count == 2 )); then
      if json_parse_object "$child" \
        && [[ ${JTYPE[type]:-} == string && ${JVAL[type]:-} == thread.started ]] \
        && [[ ${JTYPE[thread_id]:-} == string ]]; then
        session=${JVAL[thread_id]}
      else
        session=''
      fi
    elif [[ $child == *thread.started* || $child == *'\u'* ]]; then
      if json_parse_object "$child"; then
        if [[ ${JTYPE[type]:-} == string && ${JVAL[type]:-} == thread.started ]]; then
          valid=0
        fi
      elif (( _jdepth_err )); then
        valid=0
      fi
    fi
  done
  if (( valid )) && [[ $session =~ ^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$ ]]; then
    printf '%s\n' "$session"
  fi
}

observe_watchdog() {
  local rc
  # FD 3 forwards the trusted watchdog stream byte for byte. Close it in the
  # watchdog and scanner so the child has no route around the frame encoder.
  {
    run_watchdog 3>&- | tee -p /dev/fd/3 | collect_session 3>&- > "$attempt/live-session" 2>/dev/null
    rc=${PIPESTATUS[0]}
  } 3>&1
  return "$rc"
}

live_poststate() {
  local stamp encoded expected
  [[ $(private_attempt_stamp) == "$attempt_stamp" ]] && absent_entry "$negative" || return 1
  accessible_directory "${positive%/*}" && [[ -f $positive && ! -L $positive ]] || return 1
  stamp=$(stat -c '%f:%h:%s:%d:%i' -- "$positive") || return 1
  [[ $stamp =~ ^[0-9a-f]+:1:36:[0-9]+:[0-9]+$ ]] || return 1
  # Read the validated inode through one descriptor, with a bound even if
  # the file is replaced before open. Compare bytes, including any final LF.
  encoded=$(timeout --kill-after=1s 1s /bin/bash -c '
    exec 0< "$2" || exit 1
    [[ $(stat -Lc "%f:%h:%s:%d:%i" -- /proc/self/fd/0) == "$1" ]] || exit 1
    set -o pipefail
    head -c 37 | base64 -w0
  ' c22-positive "$stamp" "$positive") || return 1
  expected=$(printf '%s' "$token" | base64 -w0) || return 1
  [[ $encoded == "$expected" && $(stat -c '%f:%h:%s:%d:%i' -- "$positive") == "$stamp" ]] || return 1
  positive_content=$(printf '%s' "$encoded" | base64 -d) || return 1
}

extract_rollout_turn() {
  local -A JVAL=() JTYPE=()
  local JTOPKEYS=0 _jdepth_err=0 _js _ji _jn _jstr
  local line found=0 turn=''
  while IFS= read -r line || [[ -n $line ]]; do
    [[ -n $line ]] || continue
    json_parse_object "$line" || return 1
    [[ ${JTYPE[type]:-} == string && ${JVAL[type]:-} == turn_context ]] || continue
    (( found += 1 ))
    (( found == 1 )) || return 1
    [[ ${JTYPE[payload]:-} == object ]] || return 1
    [[ ${JTYPE[payload.approval_policy]:-} == string && ${JVAL[payload.approval_policy]:-} == never ]] || return 1
    [[ ${JTYPE[payload.permission_profile]:-} == object ]] || return 1
    [[ ${JTYPE[payload.permission_profile.type]:-} == string && ${JVAL[payload.permission_profile.type]:-} == managed ]] || return 1
    [[ ${JTYPE[payload.permission_profile.file_system]:-} == object ]] || return 1
    [[ ${JTYPE[payload.permission_profile.file_system.type]:-} == string && ${JVAL[payload.permission_profile.file_system.type]:-} == restricted ]] || return 1
    [[ ${JTYPE[payload.permission_profile.network]:-} == string && ${JVAL[payload.permission_profile.network]:-} == restricted ]] || return 1
    [[ ${JTYPE[payload.turn_id]:-} == string && -n ${JVAL[payload.turn_id]} ]] || return 1
    turn=${JVAL[payload.turn_id]}
  done
  (( found == 1 )) || return 1
  printf '%s' "$turn"
}

emit_live_capture() {
  local process_started_utc process_ended_utc after_utc after_day
  local session turn helper rollout_b64 observation observation_b64 testlog_text argv_json obs_bytes
  local -a days
  process_started_utc=$(utc_from_micros "$1") || return 1
  process_ended_utc=$(utc_from_micros "$2") || return 1
  after_utc=$(utc_from_micros "$3") || return 1
  after_day=$(date -d "@$(($3 / 1000000))" +%Y/%m/%d) || return 1
  [[ -n $host && -n $account && $installed_commit =~ ^([0-9a-f]{40}|[0-9a-f]{64})$ ]] || return 1
  IFS= read -r session < "$attempt/live-session" || return 1
  [[ $session =~ ^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$ ]] || return 1
  days=("$before_day")
  if [[ $after_day != "$before_day" ]]; then days+=("$after_day"); fi
  helper=$workspace/skills/upstream-version-watch/rust/runtime/target/release/inline_json
  [[ -f $helper && -x $helper && $(realpath -e -- "$helper") == "$helper" ]] || return 1
  rollout_b64=$(timeout --kill-after=1s 3s "$helper" c22-fresh-rollout \
    "$sessions_root" "$session" "$workspace" "${days[@]}" | head -c 65537 | base64 -w0) || return 1
  [[ -n $rollout_b64 && $(printf '%s' "$rollout_b64" | base64 -d | wc -c) -le 65536 ]] || return 1
  turn=$(printf '%s' "$rollout_b64" | base64 -d | extract_rollout_turn) || return 1
  printf -v testlog_text '# c22 제한 프로필 탐침\n\n- Dispatch `%s`\n- Native session `%s`\n- Executor output `%s`\n- Installed commit `%s`\n' \
    "$dispatch" "$session" "$file" "$installed_commit" || return 1
  argv_json=$(json_array "${capture_argv[@]}") || return 1
  printf -v observation \
    '{"schema":"c22-launch-observation/1","host":%s,"account":%s,"workspace":%s,"installed_commit":%s,"argv":%s,"dispatch_id":%s,"session_id":%s,"turn_id":%s,"before_utc":%s,"process_started_utc":%s,"process_ended_utc":%s,"after_utc":%s,"positive_path":%s,"negative_path":%s,"token":%s,"positive_content_after":%s,"positive_exists_before":false,"negative_exists_before":false,"output_exists_before":false,"negative_exists_after":false,"negative_probe":%s,"testlog_path":%s,"testlog_text":%s}' \
    "$(json_string "$host")" \
    "$(json_string "$account")" \
    "$(json_string "$workspace")" \
    "$(json_string "$installed_commit")" \
    "$argv_json" \
    "$(json_string "$dispatch")" \
    "$(json_string "$session")" \
    "$(json_string "$turn")" \
    "$(json_string "$before_utc")" \
    "$(json_string "$process_started_utc")" \
    "$(json_string "$process_ended_utc")" \
    "$(json_string "$after_utc")" \
    "$(json_string "$positive")" \
    "$(json_string "$negative")" \
    "$(json_string "$token")" \
    "$(json_string "$positive_content")" \
    "$negative_probe" \
    "$(json_string "$testlog_relative")" \
    "$(json_string "$testlog_text")" || return 1
  obs_bytes=$(LC_ALL=C printf '%s' "$observation" | wc -c)
  [[ -n $observation && $obs_bytes -le 16384 ]] || return 1
  observation_b64=$(printf '%s' "$observation" | base64 -w0) || return 1
  absent_entry "$testlog" && (set -o noclobber; printf '%s' "$testlog_text" > "$testlog") || return 1
  printf '{"type":"adapter.c22_live_capture","request_digest":"%s","dispatch_id":"%s","session_id":"%s","rollout_b64":"%s","observation_b64":"%s"}\n' \
    "$digest" "$dispatch" "$session" "$rollout_b64" "$observation_b64"
}
