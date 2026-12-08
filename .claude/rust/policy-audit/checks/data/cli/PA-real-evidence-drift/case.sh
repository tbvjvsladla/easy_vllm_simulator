# shellcheck shell=bash
PROG_KIND=policy_registry
ARGS=(verify --registry "$ROOT/r/.claude/policies/registry.yaml" --schema "$ROOT/r/.claude/schemas/policy-registry.schema.json" --repo-root "$ROOT/r")
setup() {
. "$SDIR/fixture_lib.sh"
fx_real || return 1
rm "$ROOT/r/.claude/rust/policy-gate/src/completion_gate.rs" || return 1
sed -i 's/^pub fn request_contract_violations(/pub fn renamed_request_check(/' \
  "$ROOT/r/.claude/skills/terraforming_node/rust-main/src/agent_control.rs" || return 1
fx_commit || return 1
}
