#!/bin/bash
# Offline hardware fixtures and harness contracts. No live container or GPU is required.
set -euo pipefail
cd "$(dirname "$0")/.."
tn=skills/terraforming_node
smoke=skills/upstream-version-watch/scripts/check_smoke_model.sh
suite(){
  local crate=$1
  shift
  bash "$tn/scripts/rust_bootstrap.sh" exec -- cargo test --offline --manifest-path "$crate/Cargo.toml" "$@"
}
profiles="$(suite rust/role-contract --lib gpu_profile_fixtures -- --nocapture)"
for hw in 'GB10 unified' '5090 wsl_discrete' '4090 linux_discrete' 'PRO6000 linux_discrete'; do
  grep -Fx "PROFILE $hw" <<<"$profiles"
done
wd="$(suite "$tn/rust" --lib hostsafety::)"
grep -F 'excludes_buildx_builders ... ok' <<<"$wd"
grep -F 'exact_target_queries_only_its_immutable_id_and_fails_closed ... ok' <<<"$wd"
grep -F 'a_wddm_host_is_device_level_whatever_the_process_list_says ... ok' <<<"$wd"
bash "$tn/scripts/node_blackbox/vram_watchdog.sh" --self-test
echo 'PASS GB10 unified'
echo 'PASS 5090 wsl_discrete'
echo 'PASS 4090 linux_discrete'

tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
base="$tmp/output/single"
mkdir -p "$base/configs" "$tmp/models/bf16"
printf 'model: /app/models/bf16\ntensor-parallel-size: 1\nkv-cache-memory-bytes: 1073741824\n' >"$base/configs/test.yaml"
printf 'services:\n  serve:\n    volumes:\n      - ${NAS_MODEL_PATH}:/app/models:ro\n' >"$base/docker-compose.yaml"
truncate -s 55000000000 "$tmp/models/bf16/model.safetensors"
echo '{"metadata":{"total_size":55000000000},"weight_map":{"layer.weight":"model.safetensors"}}' >"$tmp/models/bf16/model.safetensors.index.json"
echo '{"torch_dtype":"bfloat16"}' >"$tmp/models/bf16/config.json"
printf 'gpu_model: RTX PRO 6000\ngpu_memory_model: discrete\nhost_env_profile: linux_discrete\nmodel_source: custom\n' >"$base/manifest.yaml"
if bash "$smoke" --custom-mount-root "$base"; then exit 1; fi
printf 'registered_external_spaces:\n  main:\n    - {path: %s/models, level: insert, purpose: model-root, source: user, reason: approved}\n' "$tmp" >"$tmp/output/registered_external_spaces.yaml"
test "$(bash "$smoke" --custom-mount-root "$base")" = "$tmp/models"
report="$(bash "$smoke" test --base "$base" --emit-gate-params --no-spec-layout-check)"
grep -F 'RAM-gate N/A (linux_discrete)' <<<"$report"
grep -F 'BUDGET_PARAMS ckpt_mib=52452' <<<"$report"
echo 'PASS PRO6000 linux_discrete 55GB BF16'

# Cargo unit tests run from target/debug/deps, one level below the release launcher.
main="$(TERRAFORMING_OWNER_PATH="$PWD/$tn/scripts/bootstrap_canary.sh" suite "$tn/rust-main" --lib)"
grep -F 'provider_agy::tests::native_outcomes ... ok' <<<"$main"
echo 'PASS provider_agy'
grep -F 'permission_surface::tests::unmeasured_is_unknown_and_measured_wins ... ok' <<<"$main"
echo 'PASS permission_surface claude_code codex_cli agy'
drift="$(suite "$tn/rust" --lib permission_drift::)"
grep -F 'permission_drift::tests::report_paths_and_exit_classes ... ok' <<<"$drift"
echo 'PASS permission_drift claude_code codex_cli agy'

# Exercise the production tokenizer mapping against the shared ledger.
mkdir -p "$tmp/output/multi"
ln -s "$PWD/skills" "$tmp/skills"
mapping="$(sed -n '/^  local NAS HOSTTOK$/,/^  \[ -d "\$HOSTTOK" \]/p' skills/adversarial-benchmark/scripts/run_bench.sh)"
test -n "$mapping"
{
  echo 'map_tokenizer() {'
  echo "$mapping"
  echo 'echo "$HOSTTOK"'
  echo '}'
} >"$tmp/mapping.sh"
(
  source "$tmp/mapping.sh"
  REPO=$tmp SERVE_PLANE=docker MODEL_PATH=/app/models/bf16 TOPO=multi CTR=fixture
  echo 'model_source: custom' >"$tmp/output/multi/manifest.yaml"
  test "$(map_tokenizer)" = "$tmp/models/bf16"
  echo 'nas_model_path: /stale' >>"$tmp/output/multi/manifest.yaml"
  test "$(map_tokenizer)" = "$tmp/models/bf16"
  TOPO=single
  docker() { printf '/app/models\t%s\n' "$mount"; }
  mount=$tmp/models
  test "$(map_tokenizer)" = "$tmp/models/bf16"
  mount=/stale
  if map_tokenizer; then exit 1; else test "$?" = 2; fi
)
echo 'PASS CUSTOM multi and single tokenizer roots'

# A failing guard must retain supervision until termination or confirmed removal.
mkdir "$tmp/bin"
ln -s /bin/false "$tmp/bin/blackbox_watchdog"
cat >"$tmp/bin/docker" <<'DOCKER'
#!/bin/bash
set -eu
echo "$*" >>"$LOG"
[[ "${!#}" == "$CID" ]] || exit 3
case "$1" in
  inspect)
    if [[ "$SCENARIO" == removed ]]; then echo "Error: No such container: $CID" >&2; exit 1; fi
    if [[ $(grep -c '^inspect ' "$LOG") == 1 ]]; then echo offline >&2; exit 1; fi
    if [[ $(grep -c '^kill ' "$LOG") == 2 ]]; then echo false; else echo true; fi ;;
  kill) [[ $(grep -c '^kill ' "$LOG") == 2 ]] ;;
  *) exit 3 ;;
esac
DOCKER
chmod +x "$tmp/bin/docker"
(
  export CID="$(printf '%064d' 8)" LOG="$tmp/docker.log" PATH="$tmp/bin:$PATH" TERRAFORMING_BIN_DIR="$tmp/bin"
  for SCENARIO in recovery removed; do
    export SCENARIO
    : >"$LOG"
    if timeout 10 bash "$tn/scripts/node_blackbox/vram_watchdog.sh" --supervise "$CID" --strict sample; then
      exit 1
    else
      test "$?" = 1
    fi
    if [[ "$SCENARIO" == recovery ]]; then
      test "$(grep -Fxc "kill $CID" "$LOG")" = 2
      test "$(grep -c '^inspect ' "$LOG")" = 4
    else
      test "$(wc -l <"$LOG")" = 1
      grep -F 'inspect ' "$LOG"
    fi
  done
)
echo 'PASS watchdog recovery and removal'
