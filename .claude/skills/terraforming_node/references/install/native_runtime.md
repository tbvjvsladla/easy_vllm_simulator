# Owner-private Native runtime for Single

Terraforming provisions a separate runtime for each Single main or independent Single sub. The node's existing shared workspace W keeps its canonical path and permissions. The runtime's installation declaration records that path as external identity. All Native commands run from the protected repository-shaped root R and use R for their repository argument. Docker continues to use the existing workspace launchers and its installed build-method contract.

## Initial owner provisioning

Select a new R under a local parent whose complete absolute path is made of real directories owned by the node account or root, with no group or other write permissions. Create R using the provisioning command below. It uses mode 0700 and requires the executable and authoritative paths to remain under protected ancestry. The owner who provisions R runs Native actions under the same UID. W can be shared and group-writable. R and the source bundle both live outside W, and R lives outside the bundle source checkout. Retire other serving and benchmark sessions on the node before starting Native. Keep only one operational Native installation per node. Native and an independent Docker checkout cannot coordinate their budgets through separate roots.

Obtain a local Git bundle from the approved source owner. Match its sole `refs/heads/single-node` to the full reviewed commit ID using `git bundle list-heads`. Review that exact commit and the bundle's authorized source, and protect the bundle, compiler, cache, and provisioning shell before running anything from them. Preserve the topology-specific Single declaration. On a Single sub, use a separately reviewed parentless Single release snapshot of the sub's authorized source projection, with the Native build and local owner dependencies included. Keep main-only instructions, orchestration and private configuration out of that snapshot and bundle. Build locally on both roles. The full main Git history is unsuitable as sub install input. The Git ID identifies reviewed source. The owner establishes bundle authenticity and the origin of the compiler and build inputs.

For the sub source snapshot, start from Terraforming's authorized Single overlay projection of the reviewed product, with the Single topology declaration, upstream and benchmark tool blocks, shared Rust dependencies, and Terraforming's local Rust, campaign, manifest, and blackbox support. Include only reviewed source and templates in the parentless Git commit. Materialize the sub's manifest and campaign inputs on the target separately. Use the existing tool-plane delivery rules for the scope of the projection.

For the first installation, materialize the bundle in a separate owner-protected bootstrap checkout from the reviewed commit. The following commands assume the owner already set absolute `BOOT`, `BUNDLE`, `R`, `W` and `RUST_RUNTIME` paths, the approved full `COMMIT`, and `ROLE` as `main` or `sub`. Run from a trusted shell with a system tool PATH and no Git, Cargo, loader, or interpreter overrides. Use a previously provisioned pinned Rust runtime and offline cache under protected ancestry. Do this only during authorized node provisioning.

```sh
set -eu
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_NO_REPLACE_OBJECTS=1
umask 077
mkdir -m 700 "$BOOT"
git init --template= --initial-branch=single-node "$BOOT"
git -C "$BOOT" bundle unbundle "$BUNDLE"
git -C "$BOOT" reset --hard "$COMMIT"
test "$(git -C "$BOOT" rev-parse --verify HEAD)" = "$COMMIT"
T=.claude/skills/terraforming_node
B=.claude/skills/adversarial-benchmark
CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0 bash "$BOOT/$T/scripts/rust_bootstrap.sh" exec \
  --runtime-home "$RUST_RUNTIME" -- cargo build --release --offline --locked \
  --manifest-path "$BOOT/$T/rust/Cargo.toml" --target-dir "$BOOT/$T/rust/target" --bin native_runtime
BOOTSTRAP="$BOOT/$T/rust/target/release/native_runtime"
"$BOOTSTRAP" provision-source "$R" "$BUNDLE" "$COMMIT" "$W" "$ROLE"
CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0 bash "$R/$T/scripts/build_rust_packages.sh" \
  --offline --runtime-home "$RUST_RUNTIME"
CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0 bash "$R/$B/scripts/build_rust.sh" \
  --offline --runtime-home "$RUST_RUNTIME"
```

The provision command requires a new R and initializes its own local Git object store from the selected bundle. Build helpers keep their normal release locations. The bootstrap operation may leave an unpublished R if it fails. Diagnose the input and use a fresh R to retry. The installation entrypoint is published only after sealing succeeds.

## Install the local inputs and seal

- Have Terraforming issue or individually review and materialize `R/output/single/manifest.yaml` with the current Flag and local role. The Single sub issues its own manifest and records the main's confirmation through its existing contract. The owner confirms the declared role against the local node. For a planned one-off Native run, retain the installed Docker default.
- Prepare the authorized local campaign in R and set `R/campaigns/ACTIVE` through the campaign owner. Include its campaign declaration, selected cell and grounding inputs. Have their owners generate or individually review the materialized Single config YAML and runner, per-config env, root env, Compose metadata used for provenance, and any dataset inputs. Copy only explicitly reviewed individual inputs as independent files under R, or generate them there with the current owners. Keep runtime paths anchored in R. Supply reviewed host model roots and pinned package inputs with protected ancestry. Packages and model code are executable inputs. W's mutable model/source mappings and unreviewed copies cannot vouch for them.
- Seed the approved local vLLM wheelhouse stage and its closure into `R/.claude/runtime/native/wheelhouse`. Provision the approved GuideLLM distribution in place at `R/.claude/runtime/guidellm/venv` with the authentic installer provenance, linked interpreter and tracked release pin required by the benchmark owner. These are separate explicit acts. Protect approved system tools and dependencies. Keep venvs at their final paths so console shebangs resolve correctly.
- Let the owners create serving state, blackbox sessions, budget records and benchmark decisions in R. Begin with empty operational state. Keep shared replies, old run state, logs and writeback mirrors out of the installation. Keep package and source updates outside live runs.

```sh
"$BOOTSTRAP" seal "$R"
NATIVE="$R/.claude/runtime/native/native_runtime"
"$NATIVE" describe
```

Sealing checks the reviewed revision and branch, installed role, Flag, campaign grounding, root and paths, and refuses pre-existing Native serving, budget, HITL or report state. It verifies the report ELF and its help interface at the standard Terraforming release path before publishing the absolute entrypoint and private install declaration. A missing or foreign declaration, unsafe ancestry, changed checkout, incompatible mode, and unsafe state or executable path fail before dispatch. Retrying a failed preflight performs no Native action. A failure while publishing leaves an unpublished installation for owner inspection. Use a new installation for an approved source update and keep the old one available for cleanup until idle.

## Run and decide from the private entrypoint

Use the exact absolute `$NATIVE` shown above in a trusted owner shell. `describe` reports W and the installation binding. Use the existing upstream and benchmark options for the action listed by `$NATIVE --help`. The entry supplies Single, Native, R and the local serving node. It resolves relative paths under R and bounds user-selected outputs to the private benchlog and sweep state to the active private campaign. Standalone Native dataset preparation runs through the existing full/sweep dispatcher and its supervised environment.

```sh
"$NATIVE" prepare-vllm "$CELL" "$APPROVED_UV"
"$NATIVE" up "$CELL" --overhead-mib "$OVERHEAD_MIB"
"$NATIVE" lite "$CELL" --native-run-id "$RUN" --backend openai
"$NATIVE" down "$CELL" "$RUN"
```

The upstream owner returns RUN when ready. Full, sweep and broad use its live same-run C1 attachment and the same private owner paths. Native lite stays local. For the full resource decision (see the `run_bench.sh` and `bench_shell` rows in [codes.tsv](../../../../rules/codes.tsv)), find the request under `R/output/single/benchlog/native_resource/CAMPAIGN/CELL/RUN/`. Wait for the owner's explicit answer. Use `reply CELL RUN CAMPAIGN REQUEST_ID lite-only` to approve lite on that same eligible run and `retain-lite CELL RUN CAMPAIGN REQUEST_ID RAW` with the verified private lite raw path to finish. Use `reply CELL RUN CAMPAIGN REQUEST_ID reduce-vllm` to authorize the upstream owner to materialize a smaller reviewed config in R and explicitly `up` with `--replace-native-run OLD --resource-request-id REQUEST_ID`. Use `successor CELL NEW_RUN CAMPAIGN OLD_RUN REQUEST_ID` before resuming full. D34's owners validate the exact request, current run identity, allowed transition and capacity.

For `broad map`, supply `--state` under the active campaign's private `sweeps` directory and `--out-md` under R's benchlog. The optional `--out-json` uses the same private benchlog. Use the current campaign's existing `--now-utc` input.

## Export a direct Native benchmark

Choose a fresh ATTEMPT for each producer invocation. Use the current campaign and eligible READY run, with the same CONFIG as the serving cell. The entrypoint reserves the attempt directory and records the producer's exit and evidence digests there. Choose a fresh attempt if the directory already exists or its completion record predates evidence digests.

```sh
full_rc=0
"$NATIVE" full "$CONFIG" --report-attempt "$ATTEMPT" --native-run-id "$RUN" \
  --tool guidellm --bench-budget-mib "$BENCH_BUDGET_MIB" --concurrency "$CONCURRENCY" \
  --input-len "$INPUT_LEN" --output-len "$OUTPUT_LEN" --num-prompts "$NUM_PROMPTS" \
  --warmups "$WARMUPS" --backend "$BACKEND" --dataset-spec "$DATASET_SPEC" || full_rc=$?
if [ "$full_rc" -eq 0 ]; then
  "$NATIVE" report "$CAMPAIGN" "$CONFIG" "$RUN" full "$ATTEMPT"
else
  printf 'Native full exited %s\n' "$full_rc" >&2
fi
```

The protected `full` action defaults to GuideLLM. Use the approved measurement shape, allocation and dataset spec under R's Single output. Real dataset runs also require the existing private `--dataset-cache`, `--dataset-run-index` and, when applicable, `--dataset-sweep-salt` inputs. Export after the direct full returns 0. For the resource decision, follow the `run_bench.sh` and `bench_shell` rows in [codes.tsv](../../../../rules/codes.tsv).

```sh
lite_rc=0
"$NATIVE" lite "$CONFIG" --report-attempt "$LITE_ATTEMPT" --native-run-id "$RUN" \
  --backend "$BACKEND" || lite_rc=$?
case "$lite_rc" in
  0|6|7) "$NATIVE" report "$CAMPAIGN" "$CONFIG" "$RUN" lite "$LITE_ATTEMPT" ;;
  *) printf 'Native lite exited %s\n' "$lite_rc" >&2 ;;
esac
```

Export lite for the completed verdict codes in the examples above. See the `lite_bench.sh` and `global` rows in [codes.tsv](../../../../rules/codes.tsv). For the h25 lite-only choice, use the existing protected `reply` and `retain-lite` commands with the original `R/output/single/benchlog/native_reports/CAMPAIGN/CONFIG/RUN/LITE_ATTEMPT/lite_raw_CONFIG.json`. For a resize choice, use the successor run and a fresh attempt after the existing private successor check.

The reserved path is `R/output/single/benchlog/native_reports/CAMPAIGN/CONFIG/RUN/ATTEMPT`. Use `--report-attempt` in place of `--out-dir` for exportable runs. The directory belongs to one direct producer, so keep copies and edits outside it. Default benchlog outputs, sweep and broad aggregates, and retired runs are ineligible. Export while the original run is still current, before teardown or replacement. The report carries an allowlisted evidence projection and the installation's declared W, Single role, node, revision and run scope. It writes one JSON object to stdout after validating the evidence. See the `native_runtime`, `native_runtime_report`, and `native_single_serve` rows in [codes.tsv](../../../../rules/codes.tsv) for exit codes. For a Multi preparation with an older seal, use a fresh run and prepare it again. The receiving evidence owner may retain the JSON from stdout. Owner-side redirection belongs inside protected storage.

R is the authority for all decisions and control state. A shared report or reply cannot authorize a Native action. Service deployment and hardware evidence follow the existing campaign approvals. Multi Native startup remains subject to its separate fail-closed contract.
