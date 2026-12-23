# shellcheck shell=bash
PROG_KIND=policy_registry
ARGS=(verify --registry "$ROOT/r/policies/registry.yaml" --schema "$ROOT/r/schemas/policy-registry.schema.json" --repo-root "$ROOT/r")
setup() {
. "$SDIR/fixture_lib.sh"
fx_real || return 1
sed -i 's/--cell-env "$EF"/--cell-env "$EFC"/' "$ROOT/r/skills/upstream-version-watch/scripts/multinode_serve_smoke.sh" || return 1
fx_commit || return 1
}
