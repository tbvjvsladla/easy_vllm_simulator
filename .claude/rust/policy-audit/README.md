# policy-audit

Rust port of `.claude/policies/runtime/policy_registry.py` (the registry validator/auditor) and
`.claude/policies/runtime/harness_verify.py` (the three-stage completion gate). Unpublished (`publish = false`).

| Original | Binary | Launcher |
|---|---|---|
| `policy_registry.py verify / check-removal / --self-test` | `policy_registry` | `.claude/policies/runtime/policy_registry.sh` |
| `harness_verify.py` | `harness_verify` | `.claude/policies/runtime/harness_verify.sh` |

The launchers start the node-built release binary directly (`exec -a <same dir>/<name>.sh`: the repository root is derived
from that directory; the program name in help is a constant, never argv0); a missing binary is exit 2 with the build command
(`bash .claude/skills/terraforming_node/scripts/build_rust_packages.sh`). There is no Python fallback. `POLICY_REGISTRY_BIN` /
`HARNESS_VERIFY_BIN` override the binary path (used by the checks).

## Library API (for the other policies packages)

`policy_audit::` re-exports, with the original's names and messages:

- `Violation` (`reason_code`, `message`, `policy_id`, `clause_id`, `path`; `to_dict()`)
- `scan_policy_citations(text) -> Vec<(line, token)>`, `citation_violations(text, registry_doc, source_label)`
- `evaluate_lifecycle(doc, repo_root, Option<claim_bindings>)`,
  `claim_binding_violations(policies, claim_bindings)`, `evidence_structural_violations`, `clause_executable_evidence_violations`
- `arch_variant_contract_violations(repo_root)`, `git_available(repo_root)` (`_git_available`), `resolve_evidence_path`
- `schema_meta_violations`, `schema_violations`, `safe_load_json_object`, `clause_allowed_kinds`,
  `check_removal_eligibility(policy, repo_root)`, `check_removal_full`, `extract_assertion_ids`
- `self_test(repo_root)` (`policy_registry._self_test`)
- No date rule, and no verdict reads the clock (h20, 2026-11-19): the review-cycle state machine, the 90-day rules, the date-chronology rules and
  `--as-of` are gone; the registry fields they read (`added_at`, `last_reproduced`, `review`) left the schema (v3).
- `registry::policies_of(doc)` = `[p for p in doc["policies"] if isinstance(p, dict)]`

## Command lines

Both programs parse with `clap` 4.6.7 (builder API, no derive): `--opt value` and `--opt=value`, the last of a repeated
option wins, no abbreviations, `-h`/`--help` on stdout with exit 0 (`--help` adds the long description). A
`policy_registry` usage error is the `CLI_USAGE_ERROR` envelope on stdout with exit 2 (the message is clap's first line,
`cli::usage_message`); a `harness_verify` usage error is clap's message on stderr with exit 2 and no stage run.
`--self-test` is an option of `policy_registry` itself (`verify --self-test` is a usage error). No subcommand and no
`--self-test` is the `CLI_USAGE_ERROR` envelope too.

## Behaviour notes

- **Assertion ids for `.py` evidence**: the original used CPython `ast` (top-level `def`, top-level `Assign`/`AnnAssign`
  name targets, `Class.test*` of any `TestCase` subclass). `pyids.rs` reads the same facts with a small Python lexer; on every
  `.py` file and evidence path of commit `b1f3563e` the sets are identical (`checks/ids_golden.rs`). An unterminated
  string/bracket is `None` like a `SyntaxError`; other syntax errors are not detected. `.rs`, `.ts`, `.sh`, `.yaml/.yml`, `.md`
  and `.json` evidence use the original's regex/lexical rules unchanged (the `.rs` kind already existed in the original), so
  registry entries can be re-pointed at Rust files without any change here.
- `clause_executable_evidence_violations` reports clauses in sorted clause-id order; the original iterated a Python `set`
  (hash-randomized order), so its order for two or more such clauses in one policy was not deterministic.
- The arch-variant selector check derives `image_identity` with the upstream owner's Rust library
  (`upstream_runtime::slave_forward::candidates`) instead of importing `slave_forward.py`; it still requires the owner files
  to exist (the original's "cannot judge" gate): the multi compose template and `arch::SLAVE_FORWARD_REL`, which now names the
  upstream Rust module `.claude/skills/upstream-version-watch/rust/runtime/src/slave_forward.rs` (the deleted `slave_forward.py` became it plus `slave_forward.sh`).
- **Removal eligibility reads no digest** (decision 27a, 2026-11-22): the contract-tree digest (`tree_sha256`) and its
  helpers are gone. A removal artifact must be a tracked JSON object with this policy's `policy_id` and `result: PASS`;
  every other field, a legacy `tree_sha256` included, is ignored (no policy carries a removal artifact, so nothing stored
  depends on the old input).
- **Evidence kinds (schema version 4)**: a clause declares `allowed_evidence_kinds` (`file`, `predicate`, `approval`,
  `e2e_step`) and `protected` (a mark only; no rule keys on it). A file entry `{path, supports, assertion_ids}` keeps every
  git-native check; a non-file entry `{kind, ref, supports}` (kind `approval` | `e2e_step`) gets only the grammar of `ref`
  (`<campaign-id>:h<n>`; `<single|multi>:<step>:<40-hex commit>`, or `<single|multi>:hint:<hint/... tag>` for the hint step;
  no pending notation, no skill path) and the admitted-kind check -- existence is the verification gate's judgement. An entry
  must be of a kind its clause admits (a file entry is `predicate` for the clause whose dedicated predicate it is, else
  `file`); the dedicated predicate is required only of a clause that admits `predicate`. `claim_bindings.json` stays the
  ledger of file tuples: a clause supported only by non-file evidence has no key in it, so the structural pass reports
  `CLAIM_BINDING_MISSING_DEDICATED_PREDICATE` for such a clause that admits `predicate` (a clause with a file entry is
  judged by the claim_bindings pass as before, never twice). A clause document without
  `allowed_evidence_kinds` (never schema-valid at version 4) is judged as admitting `file` and `predicate`, so older fixtures
  keep their verdicts.
- `--self-test`'s OK fixture cites `.claude/rust/runtime-support/src/schema.rs :: validate_against_schema` (tracked Rust)
  instead of `policy_registry.py :: evaluate_lifecycle`, so it survives the deletion of the Python original.
- `harness_verify` runs its stages through the Rust launchers (`policy_registry.sh verify`, `runtime_selftest.sh`,
  `predicates/claim_predicates.sh`, then `predicates/companion_predicate.sh` and `predicates/runtime_patch_predicate.sh` in
  place of `unittest discover -p '*_predicate.py'`). A missing stage launcher fails that stage closed. stdout keeps CPython's
  buffering (children first, harness lines at exit, when stdout is not a terminal).

## Checks

`cargo test --release --offline --locked` runs:

- `ids_golden` — assertion-id sets vs. `checks/data/assertion_ids.json` (frozen — capture tool retired).
- `cli_golden` — the CLI cases in `checks/data/cli/<id>/` (fixture `case.sh` + recorded `stdout`/`stderr`/`exit_code`),
  run here through the launchers by `checks/run_case.sh`. Most recordings are captures of the Python originals; the
  cases whose output changed when the date rules and `--as-of` were removed, and the cases added after that, are
  recorded from the Rust launchers (`checks/run_case.sh <case dir> <out dir> rust`).
  Fixtures are git repos built from commit `b1f3563e`'s blobs or literal text (helpers in `checks/fixture_lib.sh`).
  The help cases and the usage-error cases record argparse's wording; since the clap switch only their texts differ
  (exit codes and envelope fields are unchanged and fixed by `caller_contract`), so they fail and are retirement candidates.
- `schema_v3_checks` — the tracked schema accepts the tracked registry (version 4) and refuses the version-2 fields
  `added_at`, `last_reproduced`, `review` and `schema_version` 2.
- `evidence_kinds_checks` — contract tests of the version-4 evidence shape (accepted/refused non-file evidence, admitted
  kinds, the predicate rule, claim_bindings closure), the registry-derived predicate set, the removal artifact without a
  digest, and the key lines of `--help` (fixtures are built inside the tests).
- `citations_golden` — `scan_policy_citations` / `citation_violations` vs. `checks/data/citations.json`
  (frozen — capture tool retired).
- `harness_checks` — stage order / exit-code mapping with fake stage launchers.
- `caller_contract` — what the callers rely on: help exit 0, usage errors exit 2 (the envelope's keys for
  `policy_registry`), `--opt=value`, the last repeat, `--self-test` position, and every caller's command shape.

The assertion-id and citation goldens are frozen captures: their capture tools were retired with the Python originals
(plan_26111717 R1, 28556136). The checks never run Python.
