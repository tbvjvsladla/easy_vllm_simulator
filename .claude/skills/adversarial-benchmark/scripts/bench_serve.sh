# Shared Terraforming mode selection for benchmark measurement entrypoints.
bench_resolve_serve_plane() {
  local requested="$1"
  local args=("$REPO" "$TOPO")
  [ -z "$requested" ] || args+=("$requested")
  SERVE_PLANE="$(bash "$SDIR/bench_shell.sh" resolve-build-method "${args[@]}")" || return 2
  case "$SERVE_PLANE" in
    docker|native) ;;
    *) echo "[bench] build method resolver did not return docker or native." >&2; return 2 ;;
  esac
  if [ -n "$requested" ] && [ "$SERVE_PLANE" != "$requested" ]; then
    echo "[bench] build method resolver returned a different build method than requested." >&2
    return 2
  fi
}

bench_select_serve_plane() {
  local requested="$SERVE_PLANE_REQUEST"
  # The run ID selects the Native attachment path. Its records are checked before use.
  [ -z "$NATIVE_RUN_ID" ] || requested="${requested:-native}"
  bench_resolve_serve_plane "$requested"
}

bench_native_record() {
  bash "$SDIR/bench_shell.sh" native-attachment "$REPO" "$TOPO" "$1" "$NATIVE_RUN_ID" "$2"
}

bench_attach_native() {
  local cell="$1" campaign="$2" endpoint client engine_log active process source_image
  if [ "$SERVE_PLANE" != native ] || [ "$cell" != "$CONFIG" ]; then
    echo "[bench] Native attachment requires Native mode and the producer's cell as config" >&2
    return 2
  fi
  if [ -z "$NATIVE_RUN_ID" ]; then
    echo "[bench] Native measurement requires the current producer --native-run-id and verified serve proof (source of --engine-log and endpoint)" >&2
    return 2
  fi
  BENCH_NATIVE_RECORD="$(bench_native_record "$cell" "$campaign")" || return 2
  IFS=$'\t' read -r endpoint client engine_log active process source_image <<< "$BENCH_NATIVE_RECORD"
  if [ -z "$endpoint" ] || [ -z "$client" ] || [ -z "$engine_log" ] || [ -z "$active" ] || [ -z "$process" ]; then
    echo "[bench] incomplete Native attachment from bench_shell" >&2
    return 2
  fi
  if { [ -n "$HOST_ENDPOINT" ] && [ "$HOST_ENDPOINT" != "$endpoint" ]; } ||
     { [ -n "$CLIENT_VLLM" ] && [ "$CLIENT_VLLM" != "$client" ]; } ||
     { [ -n "$NATIVE_ELOG" ] && [ "$NATIVE_ELOG" != "$engine_log" ]; } ||
     { [ -n "$NATIVE_CAMPAIGN_ID" ] && [ "$NATIVE_CAMPAIGN_ID" != "$active" ]; } ||
     { [ -n "$NATIVE_PROCESS_ID" ] && [ "$NATIVE_PROCESS_ID" != "$process" ]; }; then
    echo "[bench] Native endpoint, client, engine log, campaign or process conflicts with the current run" >&2
    return 2
  fi
  HOST_ENDPOINT="$endpoint"
  CLIENT_VLLM="$client"
  NATIVE_ELOG="$engine_log"
  NATIVE_CAMPAIGN_ID="$active"
  NATIVE_PROCESS_ID="$process"
  NATIVE_SOURCE_IMAGE="$source_image"
  BENCH_NATIVE_ARGS=(--native-run-id "$NATIVE_RUN_ID" --native-campaign-id "$active" --native-process-id "$process"
                     --host-endpoint "$endpoint" --client-vllm "$client")
}

bench_verify_native_attachment() {
  local current
  [ "$SERVE_PLANE" = native ] || return 0
  current="$(bench_native_record "$CONFIG" "$NATIVE_CAMPAIGN_ID")" || return 2
  if [ "$current" != "$BENCH_NATIVE_RECORD" ]; then
    echo "[bench] Native serve attachment changed after validation" >&2
    return 2
  fi
}

bench_native_model_path() {
  bash "$SDIR/bench_shell.sh" native-attachment "$REPO" "$TOPO" "$CONFIG" \
    "$NATIVE_RUN_ID" "$NATIVE_CAMPAIGN_ID" --model-path "$BENCH_NATIVE_RECORD"
}

bench_require_native_flag() {
  local manifest_contract="$REPO/.claude/skills/terraforming_node/scripts/manifest_contract.sh"
  if [ ! -f "$manifest_contract" ] ||
     ! MANIFEST_CONTRACT_VALIDATE_ONLY=1 bash "$manifest_contract" ||
     ! bash "$manifest_contract" --topology "$TOPO" --repo "$REPO" --require-flag >/dev/null 2>&1; then
    echo "[bench] Native measurement requires the current Terraforming Flag." >&2
    return 2
  fi
}

bench_validate_measurement_serve() {
  if [ "$SERVE_PLANE" = native ] || [ -n "$NATIVE_RUN_ID" ]; then
    bench_attach_native "$1" "$2"
  elif [ -n "$HOST_ENDPOINT$CLIENT_VLLM$NATIVE_ELOG$NATIVE_CAMPAIGN_ID$NATIVE_PROCESS_ID" ]; then
    echo "[bench] Native endpoint, client, engine log and attachment inputs require Native mode" >&2
    return 2
  fi
}


bench_require_native_guidellm() {
  local installation
  local paths=()
  installation="$(bash "$SDIR/bench_shell.sh" native-tool-installation \
    "$CLIENT_GUIDELLM" "$NATIVE_GUIDELLM_RUNNER" "${TOOL_VERSION:-}")" || return 2
  mapfile -t paths <<< "$installation"
  [ "${#paths[@]}" = 2 ] && [ -n "${paths[0]}" ] && [ -n "${paths[1]}" ] || return 2
  CLIENT_GUIDELLM="${paths[0]}"
  NATIVE_GUIDELLM_RUNNER="${paths[1]}"
}

# The shared exit status is defined in .claude/rules/codes.tsv.
readonly BENCH_RESOURCE_DECISION_RC=8
bench_native_resource_check() {
  bash "$SDIR/bench_shell.sh" native-resource-check "$REPO" "$TOPO" "$CONFIG" \
    "$NATIVE_RUN_ID" "$NATIVE_CAMPAIGN_ID" "$BENCH_NATIVE_RECORD" "$BENCH_BUDGET_MIB" \
    "$CLIENT_GUIDELLM" "$NATIVE_GUIDELLM_RUNNER" "${TOOL_VERSION:-}"
}

# GuideLLM version for this bench (D7 · plan_26120817). A declared --tool-version (a human instruction) wins; otherwise
# the latest upstream release is queried right before the bench (resolve_guidellm: 20 s per socket operation; the whole
# query is bounded too). The Docker plane records the resolution in bench_tool_pin.json (a record, never a default);
# the Native plane only reads it, because its version is the managed venv's. A failed query stops the bench — there is
# no remembered version to fall back to. Sets BENCH_TOOL_VERSION.
bench_resolve_tool_version() {
  BENCH_TOOL_VERSION="${TOOL_VERSION:-}"
  [ "$TOOL" = guidellm ] || return 0
  [ -z "$BENCH_TOOL_VERSION" ] || return 0
  local res rc=0 record=()
  [ "$SERVE_PLANE" != docker ] || record=(--record)
  res="$(timeout --kill-after=5 60 bash "$SDIR/resolve_guidellm.sh" "${record[@]}" --json)" || rc=$?
  if [ "$rc" != 0 ]; then
    echo "[bench] GuideLLM 최신 릴리즈를 벤치 직전에 조회하지 못했다(rc=$rc) — 기본 버전으로 떨어지지 않는다(fail-closed)." >&2
    echo "  네트워크를 확인하거나 쓸 버전을 사람이 선언하라: --tool-version <x.y.z>" >&2
    return 2
  fi
  BENCH_TOOL_VERSION="$(printf '%s' "$res" | bash "$SDIR/bench_shell.sh" tool-version)" || return 2
  if [ -z "$BENCH_TOOL_VERSION" ]; then
    echo "[bench] GuideLLM 해소 결과에 version 이 없다 — 벤치하지 않는다." >&2
    return 2
  fi
  echo "[bench] GuideLLM $BENCH_TOOL_VERSION (벤치 직전 조회 · 기록=$([ "${#record[@]}" -gt 0 ] && echo bench_tool_pin.json || echo 없음))" >&2
}
