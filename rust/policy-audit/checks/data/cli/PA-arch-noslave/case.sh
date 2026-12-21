# shellcheck shell=bash
PROG_KIND=policy_registry
ARGS=(verify --registry "$ROOT/r/policies/registry.yaml" --schema "$ROOT/r/schemas/policy-registry.schema.json" --repo-root "$ROOT/r")
setup() {
. "$SDIR/fixture_lib.sh"
fx_real || return 1
rm "$ROOT/r/skills/upstream-version-watch/rust/runtime/src/slave_forward.rs" || return 1
fx_commit || return 1
}
