# Fixture helpers sourced by checks/data/cli/*/case.sh (bash; runs inside run_case.sh with ROOT and REPO set).
# The audit's checkout tests use tracked inputs from HEAD. Synthetic cases use a small caller-provided schema.
fx_init() {
  mkdir -p "$ROOT/r"
  git init -q -b single-node "$ROOT/r"
}

fx_commit() {
  git -C "$ROOT/r" add -A
  git -C "$ROOT/r" commit -q -m fixture
}

fx_copy_tracked() {
  git -C "$REPO" archive -o "$ROOT/sub.tar" HEAD -- "$@" || return 1
  tar -x -C "$ROOT/r" -f "$ROOT/sub.tar" || return 1
  rm -f -- "$ROOT/sub.tar"
}

fx_real() {
  fx_init || return 1
  fx_copy_tracked .claude/policies/registry.yaml .claude/policies/claim_bindings.json \
    .claude/schemas/policy-registry.schema.json .claude/policies/arch_variant_ledger.json \
    .claude/policies/arch_variant_evidence .claude/policies/provenance \
    .claude/skills/upstream-version-watch/templates/Dockerfile.source-build.template \
    .claude/skills/upstream-version-watch/scripts/multinode_serve_smoke.sh \
    .claude/skills/upstream-version-watch/rust/runtime/src/slave_forward.rs \
    .claude/skills/upstream-version-watch/rust/runtime/src/render_dockerfile.rs \
    .claude/skills/upstream-version-watch/templates/docker-compose.multi.template.yaml \
    .claude/rules/workflow.md .claude/skills/upstream-version-watch/SKILL.md || return 1
  local -a evidence
  mapfile -t evidence < <( {
    jq -r '.policies[].evidence[]? | .path // empty' "$ROOT/r/.claude/policies/registry.yaml"
    jq -r '.bindings[][].path' "$ROOT/r/.claude/policies/claim_bindings.json"
  } | sort -u)
  fx_copy_tracked "${evidence[@]}"
}

# jq-edit a fixture file in place: fx_jq FILE FILTER
fx_jq() {
  local f="$ROOT/r/$1"
  jq --indent 2 "$2" "$f" >"$f.new" && mv -- "$f.new" "$f"
}

# A synthetic repo: the real schema plus small evidence files of every kind.
fx_synth() {
  fx_init
  mkdir -p "$ROOT/r/ev" "$ROOT/r/.claude/policies" "$ROOT/r/.claude/schemas"
  cat >"$ROOT/r/.claude/schemas/policy-registry.schema.json" <<'JSON'
{
  "type": "object",
  "required": ["schema_version", "policies"],
  "properties": {
    "schema_version": {"type": "integer"},
    "policies": {
      "type": "array",
      "items": {
        "type": "object",
        "required": ["owner"],
        "properties": {
          "status": {"enum": ["active", "candidate", "retired"]}
        }
      }
    }
  }
}
JSON
  printf 'pub fn alpha() {}\npub fn beta() {}\nconst X: i32 = 1;\n' >"$ROOT/r/ev/a.rs"
  cat >"$ROOT/r/ev/a.py" <<'PY'
import unittest
X = 1
Y: int = 2
A = B = 3
a, b = 4, 5
def alpha():
    return "def hidden(): pass"
async def beta():
    pass
class K(unittest.TestCase):
    def test_one(self):
        pass
    def helper(self):
        pass
class Plain:
    def test_two(self):
        pass
PY
  cat >"$ROOT/r/ev/b.sh" <<'SH'
#!/bin/bash
KEY_OK=1
do_thing() { :; }
# RETIRED_VAR=1
case "$1" in --topology) ;; esac
SH
  printf '# Heading One\n\nprose\n## Second heading\n' >"$ROOT/r/ev/c.md"
  printf 'top_key: 1\nblock: |\n  hidden_key: 2\nother.key: x # trailing\n' >"$ROOT/r/ev/d.yaml"
  printf '{"alpha_key": 1, "beta_key": {"inner": 2}}\n' >"$ROOT/r/ev/e.json"
  printf 'export function tsFn() {}\n/* const hiddenTs = 1 */\nconst tsConst = 2\n' >"$ROOT/r/ev/f.ts"
  printf 'pub fn rs_fn() {}\nconst RS_CONST: u8 = 1;\n    fn indented() {}\n' >"$ROOT/r/ev/g.rs"
  printf 'plain text\n' >"$ROOT/r/ev/h.txt"
  printf '{"schema_version": 1, "bindings": {}}\n' >"$ROOT/r/.claude/policies/claim_bindings.json"
}
