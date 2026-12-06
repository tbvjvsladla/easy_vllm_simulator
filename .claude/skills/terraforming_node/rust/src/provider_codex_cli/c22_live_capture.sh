# Embedded as trusted launcher code. The task and native stdout are data.
utc_from_micros() {
  local fraction
  printf -v fraction '%06d' "$(($1 % 1000000))"
  date -u -d "@$(($1 / 1000000)).$fraction" +%Y-%m-%dT%H:%M:%S.%6NZ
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
  command -v jq >/dev/null 2>&1 || return 1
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
  local stderr_b64=$1 started_utc ended_utc
  started_utc=$(utc_from_micros "$2") || return 1
  ended_utc=$(utc_from_micros "$3") || return 1
  [[ $(private_attempt_stamp) == "$attempt_stamp" ]] && absent_entry "$negative" || return 1
  jq -acen --arg stderr "$stderr_b64" --arg path "$negative" --argjson limit "$negative_stderr_limit" \
    --arg started "$started_utc" --arg ended "$ended_utc" '
      ["Read-only file system", "Permission denied"]
      | map("c22-negative: line 3: " + $path + ": " + . + "\n"
            | select(utf8bytelength <= $limit) | @base64)
      | select(index($stderr) != null)
      | {argv: $ARGS.positional, exit_code: 1, stderr: ($stderr | @base64d),
         started_utc: $started, ended_utc: $ended, absent_before: true, absent_after: true}
    ' --args -- "${negative_argv[@]}"
}

collect_session() {
  # The first framed child line is the executor's lock marker. The following
  # line must start the native thread, and there must be only one such event.
  jq -Rrn '
    reduce inputs as $line ({count: 0, valid: true, session: null};
      (try ($line | fromjson) catch null) as $frame
      | if $frame.type != "adapter.child_line" then .
        else
          (try ($frame.data | @base64d | fromjson) catch null) as $child
          | .count += 1
          | if .count == 1 then
              .valid = ($child == {"type":"adapter.lock_acquired"})
            elif .count == 2 then
              .session = (if $child.type == "thread.started" then $child.thread_id else null end)
            elif $child.type == "thread.started" then .valid = false
            else . end
        end)
    | select(.valid and (.session | type == "string"))
    | .session | select(test("\\A[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}\\z"))
  '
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

emit_live_capture() {
  local process_started_utc process_ended_utc after_utc after_day
  local session turn helper rollout_b64 observation observation_b64 testlog_text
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
  helper=$workspace/.claude/skills/upstream-version-watch/rust/runtime/target/release/inline_json
  [[ -f $helper && -x $helper && $(realpath -e -- "$helper") == "$helper" ]] || return 1
  rollout_b64=$(timeout --kill-after=1s 3s "$helper" c22-fresh-rollout \
    "$sessions_root" "$session" "$workspace" "${days[@]}" | head -c 65537 | base64 -w0) || return 1
  [[ -n $rollout_b64 && $(printf '%s' "$rollout_b64" | base64 -d | wc -c) -le 65536 ]] || return 1
  turn=$(printf '%s' "$rollout_b64" | base64 -d | jq -ser '
    map(select(.type == "turn_context")) | select(length == 1) | .[0].payload
    | select(.approval_policy == "never" and .permission_profile.type == "managed"
             and .permission_profile.file_system.type == "restricted"
             and .permission_profile.network == "restricted")
    | .turn_id | select(type == "string" and length > 0)
  ') || return 1
  printf -v testlog_text '# c22 제한 프로필 탐침\n\n- Dispatch `%s`\n- Native session `%s`\n- Executor output `%s`\n- Installed commit `%s`\n' \
    "$dispatch" "$session" "$file" "$installed_commit" || return 1
  observation=$(jq -acn \
    --arg host "$host" --arg account "$account" --arg workspace "$workspace" \
    --arg commit "$installed_commit" --arg dispatch "$dispatch" --arg session "$session" --arg turn "$turn" \
    --arg before "$before_utc" --arg started "$process_started_utc" --arg ended "$process_ended_utc" --arg after "$after_utc" \
    --arg positive "$positive" --arg negative "$negative" --arg token "$token" --arg content "$positive_content" \
    --argjson negative_probe "$negative_probe" \
    --arg testlog_path "$testlog_relative" --arg testlog_text "$testlog_text" '
      { schema: "c22-launch-observation/1", host: $host, account: $account, workspace: $workspace,
        installed_commit: $commit, argv: $ARGS.positional, dispatch_id: $dispatch, session_id: $session, turn_id: $turn,
        before_utc: $before, process_started_utc: $started, process_ended_utc: $ended, after_utc: $after,
        positive_path: $positive, negative_path: $negative, token: $token, positive_content_after: $content,
        positive_exists_before: false, negative_exists_before: false, output_exists_before: false,
        negative_exists_after: false, negative_probe: $negative_probe,
        testlog_path: $testlog_path, testlog_text: $testlog_text }
    ' --args -- "${capture_argv[@]}") || return 1
  [[ -n $observation && ${#observation} -le 16384 ]] || return 1
  observation_b64=$(printf '%s' "$observation" | base64 -w0) || return 1
  absent_entry "$testlog" && (set -o noclobber; printf '%s' "$testlog_text" > "$testlog") || return 1
  printf '{"type":"adapter.c22_live_capture","request_digest":"%s","dispatch_id":"%s","session_id":"%s","rollout_b64":"%s","observation_b64":"%s"}\n' \
    "$digest" "$dispatch" "$session" "$rollout_b64" "$observation_b64"
}
