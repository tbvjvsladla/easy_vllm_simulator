#!/bin/bash
# Native startup probes run by build_rust.sh after its explicit build.
# Manifest-contract uses the public Flag gate over a private synthetic single-node manifest.
# Turn-budget uses its public self-test on the main plane. build_rust.sh runs the scan-node P1 self-check.
set -euo pipefail
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd)"
REPO="$(cd "$SDIR/../../../.." && pwd)"
CRATE="${1:-$SDIR/../rust}"
TS="$REPO/.claude/skills/terraforming_node/scripts"
fail() { printf '[native_probe] FAIL %s\n' "$*" >&2; exit 1; }
[ -x /bin/bash ] || { printf '[native_probe] ERROR /bin/bash is required (supported Linux boundary; the probes start every launcher through it)\n' >&2; exit 4; }
for tool in mktemp mkdir rm; do
  command -v "$tool" >/dev/null 2>&1 || { printf '[native_probe] ERROR %s(coreutils) is required for the private manifest fixture\n' "$tool" >&2; exit 4; }
done
PROBE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/manifest-contract-probe.XXXXXX")" || fail "cannot create the private manifest fixture"
trap 'command rm -rf -- "$PROBE_DIR"' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
ran=()
skipped=()
[ -f "$TS/manifest_contract.sh" ] || fail "manifest_contract.sh is not delivered beside this skill: $TS/manifest_contract.sh"
command mkdir -p -- "$PROBE_DIR/output/single" || fail "cannot create the manifest directory"
manifest="$PROBE_DIR/output/single/manifest.yaml"
printf 'topology: single\nmodel_source: managed\nnodes: []\nterraforming:\n  complete: true\n  branch_verified: true\n' > "$manifest"
probe_manifest() {
  # Explicit topology makes the branch optional. The empty fixture PATH prevents a host git lookup.
  PATH="$PROBE_DIR" MANIFEST_CONTRACT_BIN="$CRATE/target/release/manifest_contract" \
    MANIFEST_CONTRACT_VALIDATE_ONLY=0 MANIFEST_CONTRACT_ROUTE_OBSERVER= \
    /bin/bash "$TS/manifest_contract.sh" --topology single --repo "$PROBE_DIR" --require-flag --json </dev/null
}
rc=0
out="$(probe_manifest 2>"$PROBE_DIR/stderr")" || rc=$?
[[ "$rc" == 5 && ! -s "$PROBE_DIR/stderr" \
  && "$out" =~ \"flag\"[[:space:]]*:[[:space:]]*false[,] \
  && "$out" =~ \"manifest_tp\"[[:space:]]*:[[:space:]]*null[,] \
  && "$out" =~ \"exit_code\"[[:space:]]*:[[:space:]]*5[,] \
  && "$out" =~ \"reason\"[[:space:]]*:[[:space:]]*\"Flag\ true\ 이나\ 필수\ HW필드\ 누락:\ gpus_per_node\"[,] ]] \
  || fail "manifest_contract missing gpus_per_node (exit $rc): $out $(<"$PROBE_DIR/stderr")"
printf 'gpus_per_node: 1\n' >> "$manifest"
rc=0
out="$(probe_manifest 2>"$PROBE_DIR/stderr")" || rc=$?
[[ "$rc" == 0 && ! -s "$PROBE_DIR/stderr" \
  && "$out" =~ \"flag\"[[:space:]]*:[[:space:]]*true[,] \
  && "$out" =~ \"exit_code\"[[:space:]]*:[[:space:]]*0[,] \
  && "$out" =~ \"manifest_tp\"[[:space:]]*:[[:space:]]*1[,] ]] \
  || fail "manifest_contract single-node TP (exit $rc): $out $(<"$PROBE_DIR/stderr")"
ran+=("manifest_contract(public --json TP and missing-GPU)")
if [ -f "$TS/turn_budget.sh" ]; then
  tb="$(TURN_BUDGET_BIN="$CRATE/target/release/turn_budget" /bin/bash "$TS/turn_budget.sh" --self-test </dev/null)" || fail "turn_budget --self-test failed"
  [[ "$tb" == *"[PASS]"* ]] && [[ "$tb" != *"[FAIL]"* ]] || fail "turn_budget --self-test did not report only PASS lines"
  ran+=("turn_budget(--self-test)")
else
  skipped+=("turn_budget(turn_budget.sh is not delivered to this plane: main-only)")
fi
printf '[native_probe] RAN: %s\n' "${ran[*]}"
if [ "${#skipped[@]}" -ne 0 ]; then printf '[native_probe] SKIPPED (not passed): %s\n' "${skipped[*]}"; fi
printf '[native_probe] NOT claimed: startup of the other native executables beyond the owner self-checks of build_rust.sh\n'
