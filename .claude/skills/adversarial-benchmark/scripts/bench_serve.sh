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
