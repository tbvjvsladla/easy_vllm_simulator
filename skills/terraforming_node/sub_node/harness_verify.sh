#!/bin/bash
# Validate the single A2A sub's delivered policy, built runtime and staging.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
jq -e '.schema_version == 3 and (.source_build_variants | type == "object" and length > 0)' policies/arch_variant_ledger.json >/dev/null
for pair in requirements_ceiling:ceilings serving_substitute:entries source_build:validated_keys; do
    jq -e --arg key "${pair#*:}" '.schema_version == 1 and (.[$key] | type == "array" and length > 0)' \
        "policies/${pair%:*}_ledger.json" >/dev/null
done
jq -e '
    .capabilities.extensions | map({key:.uri, value:.params}) | from_entries |
    .["urn:easy-vllm:ext:node-role:v1"] as $r |
    $r.topology == "single" and $r.sub_mode == "a2a-agent" and
    ($r.tool_plane | sort) == ["adversarial-benchmark","hint-publisher","upstream-version-watch","vllm-recipe-explorer","wiki-desk"] and
    (.["urn:easy-vllm:ext:permission-surface:v1"].capabilities | keys) == ["agy","claude_code","codex_cli"]
' Agent_Card.json >/dev/null
for file in policies/runtime/{completion_gate,topology_parity}.sh runtime/node_blackbox/{install,verify}_node_blackbox.sh; do
    [[ -s $file ]]
    bash -n "$file"
done
bin=skills/terraforming_node/rust/target/release
for prog in logs_lifecycle adversarial_stress seed_from_journal mem_watchdog; do
    "$bin/$prog" --self-test >/dev/null
done
for mode in mem thermal; do
    "$bin/blackbox_watchdog" "$mode" --self-test >/dev/null
done
# The main parity predicate recognizes single-node. The local sub branch is single.
[[ $(git branch --show-current) == single ]]
git diff --quiet HEAD -- policies schemas rules Agent_Card.json permission_staging
for layer in rules/strategy.topology.md policies/handoff_exception.topology.md; do
    grep -qF '**topology: single**' "$layer"
done
mode=$(bash skills/terraforming_node/scripts/node_role_contract.sh evaluate \
    --manifest output/single/manifest.yaml --topology single --field sub_mode --format value)
[[ $mode == a2a-agent ]]
[[ -s AGENTS.md && $(cat CLAUDE.md) == @AGENTS.md ]]
for old in .claude/{rules,policies,schemas,rust,permission_staging}; do
    [[ ! -e $old && ! -L $old ]]
done
shopt -s nullglob dotglob
for dir in .agents/skills .claude/skills; do
    entries=("$dir"/*)
    [[ -d $dir && ! -L $dir && ${#entries[@]} == 5 ]]
    for name in adversarial-benchmark hint-publisher upstream-version-watch vllm-recipe-explorer wiki-desk; do
        [[ ! -L skills/$name && $(readlink "$dir/$name") == "../../skills/$name" && -s $dir/$name/SKILL.md ]]
    done
done
stage=permission_staging/single
for file in settings.local.json agy/agy-settings.local.json; do
    jq -e '.permissions | type == "object" and length > 0' "$stage/$file" >/dev/null
done
jq -e '.hooks.PreToolUse | length > 0' "$stage/managed-settings.json" >/dev/null
jq -e '.space_gate.PreToolUse | length > 0' "$stage/agy/hooks.json" >/dev/null
[[ -s $stage/codex/config.toml && -s $stage/codex/rules/sub.rules && -x $bin/space_gate ]]
echo '[harness_verify] PASS: single sub policy, offline runtime and harness staging'
