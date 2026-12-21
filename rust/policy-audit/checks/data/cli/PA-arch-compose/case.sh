# shellcheck shell=bash
PROG_KIND=policy_registry
ARGS=(verify --registry "$ROOT/r/policies/registry.yaml" --schema "$ROOT/r/schemas/policy-registry.schema.json" --repo-root "$ROOT/r")
setup() {
. "$SDIR/fixture_lib.sh"
fx_real || return 1
sed -i '/^ *SM12X_PORT:/d' "$ROOT/r/skills/upstream-version-watch/templates/docker-compose.multi.template.yaml" || return 1
fx_commit || return 1
}
