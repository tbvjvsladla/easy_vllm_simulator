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

bench_require_docker_guidellm() {
  [ "$SERVE_PLANE" = docker ] && return 0
  echo "[bench] Native GuideLLM requires verified same-run Native serving proof and approved Native client protection (HOST_SAFETY C10)." >&2
  return 2
}
