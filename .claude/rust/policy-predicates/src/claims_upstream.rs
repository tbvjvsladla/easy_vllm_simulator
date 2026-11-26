//! Clauses ported against the upstream-version-watch owner (see claims.rs for the mapping):
//! RUNTIME_PATCH_NO_CARRY_FORWARD.C1/C4 and ARCH_WALL_VARIANT_LADDER.C1-C5.
//!
//! The original imported `render_dockerfile.py` / `classify_failure.py` / `policy_registry.py` and called them in-process.
//! Here the same owner functions are linked in-process from their Rust owners:
//!   * `upstream_runtime::render_template::{build_context, patch_guard, VALIDATED_SOURCE_BUILD_KEYS}` and
//!     `upstream_runtime::render_dockerfile::RUNNER_SCRIPTS` (render_dockerfile);
//!   * `upstream_runtime::classify_source::{load_pattern_records, PatternRecord}` (classify_failure);
//!   * `policy_audit::arch::arch_variant_contract_violations` (policy_registry).
//!
//! Re-targeted atoms (the original inspected Python objects that have no Rust equivalent):
//!   * `inspect.signature(build_context)` -> the parameter list of `pub fn build_context(` read from the owner's Rust
//!     source (`render_template.rs`). The Rust function carries the original's module global `ALLOW_UNVALIDATED` as an
//!     explicit `allow_unvalidated` render flag; the invariant kept is the same: no model/patch-identifying input.
//!   * the `ALLOW_UNVALIDATED = True` monkeypatch -> `patch_guard(.., allow_unvalidated=true)`; "the frozen set is never
//!     mutated" -> the set is a Rust `const` in the owner source (asserted textually) and equal before/after.
//!   * `_arch_fixture_git` (stubs git's index oracle so the index = the bytes on disk) -> a real `git init` in the fixture
//!     and `git add -A` before each verdict, which makes the index exactly the bytes on disk.
use crate::support::*;
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use agent_runtime_support::serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use upstream_runtime::classify_source::{load_pattern_records, PatternRecord};
use upstream_runtime::render_dockerfile::V;
use upstream_runtime::render_template as rt;

const SYNC_TO_SUB: &str = ".claude/skills/upstream-version-watch/scripts/sync_to_sub.sh";
/// The Rust owner of `render_dockerfile.build_context` (read for the signature atom).
pub const RENDER_TEMPLATE_RS: &str = ".claude/skills/upstream-version-watch/rust/runtime/src/render_template.rs";
const FAILURE_PATTERNS: &str = ".claude/skills/upstream-version-watch/failure_patterns.yaml";
const LEDGER: &str = ".claude/policies/arch_variant_ledger.json";
const WORKFLOW: &str = ".claude/rules/workflow.md";
const DOCKERFILE_TEMPLATE: &str = ".claude/skills/upstream-version-watch/templates/Dockerfile.source-build.template";
const UPSTREAM_SKILL: &str = ".claude/skills/upstream-version-watch/SKILL.md";
const PROVENANCE: &str = ".claude/policies/provenance/plan_26062818_RouteB_jasl-fork_SM12x_DeepSeek-V4-Flash_2노드서빙.md";
const VARIANT: &str = "deepseek-v4-flash-sm12x";

fn vs(s: &str) -> V {
    V::Str(s.to_string())
}
fn vd(items: Vec<(&str, V)>) -> V {
    V::Dict(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// `build_context(manifest, resolved)` -> the ordered placeholder map (a failure is the clause's failure).
fn build_context(manifest: &V, resolved: &V) -> R<Vec<(&'static str, String)>> {
    rt::build_context(manifest, resolved, false).map_err(|e| Fail::new(e.class, e.message))
}

fn ctx_get(ctx: &[(&'static str, String)], key: &str) -> R<String> {
    ctx.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone()).ok_or_else(|| Fail::new("KeyError", repr(key)))
}

fn validated_has(ngc: &str, vllm: &str) -> bool {
    rt::VALIDATED_SOURCE_BUILD_KEYS.iter().any(|(a, b)| *a == ngc && *b == vllm)
}

/// The parameter names of `pub fn <name>(` in a Rust source (the Rust form of `list(inspect.signature(fn).parameters)`).
fn rust_fn_params(src: &str, name: &str) -> R<Vec<String>> {
    let head = format!("pub fn {name}(");
    let start = index(src, &head)? + head.len();
    let end = index_from(src, ")", start)?;
    Ok(src[start..end]
        .split(',')
        .map(|p| strip(p.split(':').next().unwrap_or("")).to_string())
        .filter(|p| !p.is_empty())
        .collect())
}

pub fn predicate_RUNTIME_PATCH_NO_CARRY_FORWARD_C1() -> R {
    let src = read(SYNC_TO_SUB)?;
    let fun = extract_bash_function(&src, "_band2_filters")?;
    crate::claims_text::stem_allowlist(&src)?;
    req(!fun.contains("'/configs/*_patch.py'"), "wildcard runtime-patch transfer is forbidden")?;
    let band2_configs = extract_bash_array(&src, "BAND2_CONFIGS")?;
    req(band2_configs.contains("serve_runner.sh") && band2_configs.contains("debug-init.sh"), "predicate requirement failed at original line 1444")?;
    req(!band2_configs.contains("_patch.py"), "runtime patches must remain separate from generic runner configs")?;

    // "never a derived image": the image-tag/Dockerfile-selection builder takes no model/patch input at all. The Rust
    // owner's parameters are the original's two plus the original's module global ALLOW_UNVALIDATED as an explicit flag.
    let owner = read(RENDER_TEMPLATE_RS)?;
    let params = rust_fn_params(&owner, "build_context")?;
    req(params == ["manifest", "resolved", "allow_unvalidated"], "the image-tag builder must never accept a model/patch parameter -- a model-derived image would require exactly that, and its absence is what forces the stock-image, no-rebuild path")?;
    let sample = build_context(
        &vd(vec![("cpu_arch", vs("aarch64"))]),
        &vd(vec![
            ("vllm_version", vs("0.25.1")),
            ("ngc_base", vd(vec![("tag", vs("26.05-py3")), ("cuda_version", vs("13.2"))])),
            ("build_track", vd(vec![("decision", vs("source-build"))])),
            ("source_build", vd(vec![("torch_cuda_arch", vs("12.1a"))])),
        ]),
    )?;
    let tag = ctx_get(&sample, "IMAGE_TAG")?;
    req(tag == "0.25.1-cu132-aarch64-source", tag.clone())?;
    req(upstream_runtime::render_dockerfile::RUNNER_SCRIPTS.contains(&"arm_patch.sh"), "arm_patch.sh must be one of the generic, model-agnostic runner scripts materialized into the stock image's output pathway regardless of which model is later served")?;

    let arm_src = shared_asset("arm_patch.sh")?;
    req(arm_src.contains("_cfg=\"${RUNTIME_PATCH_STEM:-${CONFIG_FILE:-default}}\"") && arm_src.contains("_patch=\"/app/configs/${_cfg}_patch.py\""), "the patch path must be resolved from a runtime env var, never a name baked in at build time")?;

    let gitignore = read(".gitignore")?;
    let bstart = index(&gitignore, "output/*/*")?;
    let bend = index_from(&gitignore, "\n\n", bstart)?;
    let block = &gitignore[bstart..bend];
    let reincludes = findall(r"(?m)^!(\S+)", block);
    let expected = [
        "output/*/.gitkeep",
        "output/multi/Dockerfile", "output/multi/Dockerfile.source-build",
        "output/multi/Dockerfile.source-build-upstage", "output/multi/docker-compose.yaml",
        "output/multi/requirements.txt",
        "output/single/Dockerfile", "output/single/Dockerfile.source-build",
        "output/single/Dockerfile.source-build-upstage", "output/single/docker-compose.yaml",
        "output/single/requirements.txt",
        "output/*/build_patches/", "output/*/build_patches_src/",
        "output/*/build_patches/.gitkeep", "output/*/build_patches_src/.gitkeep",
    ];
    req(reincludes == expected, format!("unexpected output/ gitignore carve-outs -- must never re-include configs/: {}", repr_list(&reincludes)))?;
    let bp_allowed: BTreeSet<&str> = ["output/*/build_patches/", "output/*/build_patches_src/", "output/*/build_patches/.gitkeep", "output/*/build_patches_src/.gitkeep"].into_iter().collect();
    let bp: BTreeSet<&str> = reincludes.iter().map(String::as_str).filter(|r| r.contains("build_patches")).collect();
    let extra: Vec<&str> = bp.difference(&bp_allowed).copied().collect();
    req(extra.is_empty(), format!("build_patches/ · build_patches_src/ 의 **산출물** 재포함이 되살아났다 — 뼈대(.gitkeep)만 추적한다 (2026-09-10 철회 · 되살리려면 CLAUDE.md 추적 규정부터 고쳐라): {}", repr_list(&extra)))?;
    req(!reincludes.iter().any(|r| r.contains("configs")), "output/<topology>/configs/ (where the compose bind-mount and the runtime patch actually live) must have NO re-inclusion carve-out -- proving it is genuinely, structurally untracked")?;
    let compose = rendered("compose")?;
    req(compose.contains("- ./configs:/app/configs:ro"), "the container must bind-mount the SAME blanket-ignored configs/ directory the patch lives in")?;
    Ok(())
}

pub fn predicate_RUNTIME_PATCH_NO_CARRY_FORWARD_C4() -> R {
    req(validated_has("26.05-py3", "0.24.0"), "predicate requirement failed at original line 1614")?;
    let guarded = rt::patch_guard("26.05-py3", "0.24.0", false);
    req(guarded.contains("validated patch set") && !guarded.contains("exit 1"), "predicate requirement failed at original line 1616")?;

    // The frozen set is a compile-time `const` of the owner (the only way to add a key is a source edit) ...
    let owner = read(RENDER_TEMPLATE_RS)?;
    req(search(r"(?m)^pub const VALIDATED_SOURCE_BUILD_KEYS: \[\(&str, &str\); \d+\] = \[", &owner).is_some(), "the validated source-build key set must be a compile-time constant of render_template.rs -- freezing a key must be a source edit")?;
    let before: Vec<(&str, &str)> = rt::VALIDATED_SOURCE_BUILD_KEYS.to_vec();
    // ... and the HITL override flag (the original's ALLOW_UNVALIDATED = True) only warns.
    let warned = rt::patch_guard("99.99-py3", "9.9.9", true);
    req(warned.contains("UNVALIDATED") && warned.contains("HITL"), "predicate requirement failed at original line 1623")?;
    req(rt::VALIDATED_SOURCE_BUILD_KEYS.to_vec() == before, "even an approved attempt-build must never silently mutate the frozen validated set")?;
    let default_refused = rt::patch_guard("99.99-py3", "9.9.9", false);
    req(default_refused.trim_end().ends_with("exit 1"), "predicate requirement failed at original line 1629")?;

    let dockerfile = rendered("source-build")?;
    let from_idx = index(&dockerfile, "FROM nvcr.io/nvidia/pytorch:")?;
    let from_line_end = index_from(&dockerfile, "\n", from_idx)?;
    let from_line = &dockerfile[from_idx..from_line_end];
    let ngc_tag = strip(from_line.splitn(2, ':').nth(1).unwrap_or("")).to_string();
    let guard_idx = index_from(&dockerfile, "RUN echo \"[guard] source-build key", from_line_end)?;
    let next_run_idx = index_from(&dockerfile, "\nRUN ", guard_idx + 1)?;
    let guard_block = &dockerfile[guard_idx..next_run_idx];
    req(count(guard_block, "RUN echo") == 1, "the frozen guard must be the sole RUN instruction between FROM and the first real build step -- matching the template's own FROM-then-guard placement contract")?;
    req(!guard_block.contains("exit 1"), "the guard actually baked into the tracked, buildable Dockerfile must be a validated/proceeding guard, not a refusal -- proving THIS specific combo was really graduated, not merely theorized in the abstract Python catalog")?;
    let vref = index(&dockerfile, "ARG VLLM_REF=v")?;
    let vref_end = index_from(&dockerfile, "\n", vref)?;
    let line = &dockerfile[vref..vref_end];
    let tracked_vllm = strip(line.splitn(2, "=v").nth(1).unwrap_or("")).to_string();
    req(validated_has(&ngc_tag, &tracked_vllm), format!("tracked source-build key ({}, {}) must be graduated in the production catalog", repr(&ngc_tag), repr(&tracked_vllm)))?;
    let exact = rt::patch_guard(&ngc_tag, &tracked_vllm, false);
    req(exact.contains("validated patch set") && !exact.contains("exit 1"), "production guard must accept the exact tracked Dockerfile source-build pair")?;
    Ok(())
}

/// `_arch_contract_repo(tmp)`: the arch-contract inputs copied into `tmp`. The slave-forward owner file is the one the
/// auditor itself gates on (`policy_audit::arch::SLAVE_FORWARD_REL`), so the fixture follows the auditor.
fn arch_contract_repo(tmp: &Path) -> R<PathBuf> {
    let root = tmp.to_path_buf();
    let rels = [
        LEDGER,
        DOCKERFILE_TEMPLATE,
        ".claude/policies/arch_variant_evidence/source-sm12x-vllm-0.23.0-approval.json",
        PROVENANCE,
        ".claude/skills/upstream-version-watch/scripts/multinode_serve_smoke.sh",
        policy_audit::arch::SLAVE_FORWARD_REL,
        policy_audit::arch::COMPOSE_MULTI_TEMPLATE_REL,
        WORKFLOW,
        UPSTREAM_SKILL,
    ];
    for rel in rels {
        let dst = root.join(rel);
        if let Some(d) = dst.parent() {
            mkdirs(d)?;
        }
        std::fs::copy(repo_root().join(rel), &dst).map_err(|e| Fail::new("FileNotFoundError", format!("{e}: '{}'", repo_root().join(rel).display())))?;
    }
    git(&root, &["init", "-q"])?;
    Ok(root)
}

/// `_arch_codes(root)`: the auditor's reason codes, with the fixture's index = the bytes on disk.
fn arch_codes(root: &Path) -> R<BTreeSet<String>> {
    git(root, &["add", "-A"])?;
    Ok(policy_audit::arch::arch_variant_contract_violations(root).into_iter().map(|v| v.reason_code).collect())
}

fn has(root: &Path, code: &str) -> R<bool> {
    Ok(arch_codes(root)?.contains(code))
}

fn dumps(v: &PyValue) -> R<String> {
    v.dumps_ascii().map_err(|e| Fail::new("TypeError", format!("{e:?}")))
}

fn sort_keys(v: &PyValue) -> PyValue {
    match v.peel() {
        PyValue::Dict(d) => {
            let mut items: Vec<(PyStr, PyValue)> = d.iter().map(|(k, v)| (k.clone(), sort_keys(v))).collect();
            items.sort_by(|a, b| a.0.code_points().cmp(b.0.code_points()));
            let mut out = PyDict::new();
            for (k, v) in items {
                out.insert(k, v);
            }
            PyValue::Dict(out)
        }
        PyValue::List(l) => PyValue::List(l.iter().map(sort_keys).collect()),
        other => other.clone(),
    }
}

/// The mutation fixtures accept historical JSON before choosing an in-memory
/// representation. In particular, an overwritten nonfinite value must parse.
#[derive(Clone)]
enum ArchRecord {
    Native(Value),
    Wire(PyValue),
}

impl ArchRecord {
    fn load(path: &Path) -> R<Self> {
        let wire = json_loads(&read_path(path)?)?;
        Ok(Value::try_from(&wire).map_or(Self::Wire(wire), Self::Native))
    }

    fn field(&self) -> ArchField<'_> {
        match self {
            Self::Native(value) => ArchField::Native(value),
            Self::Wire(value) => ArchField::Wire(value),
        }
    }

    fn object_mut(&mut self, message: &str) -> R<ArchObject<'_>> {
        match self {
            Self::Native(value) => value.as_object_mut().map(ArchObject::Native),
            Self::Wire(PyValue::Dict(fields)) => Some(ArchObject::Wire(fields)),
            Self::Wire(_) => None,
        }.ok_or_else(|| Fail::new("TypeError", message))
    }

    fn into_wire(self) -> PyValue {
        match self {
            Self::Native(value) => PyValue::from(value),
            Self::Wire(value) => value,
        }
    }

    fn write(&self, path: &Path, sorted: bool) -> R {
        // The auditor still observes the original ASCII bytes, spelling and
        // numeric formatting, including for records represented natively.
        let wire = match (self, sorted) {
            (Self::Native(value), true) => {
                let mut value = value.clone();
                value.sort_all_objects();
                PyValue::from(value)
            }
            (Self::Native(value), false) => PyValue::from(value),
            (Self::Wire(value), true) => sort_keys(value),
            (Self::Wire(value), false) => return write(path, &dumps(value)?),
        };
        write(path, &dumps(&wire)?)
    }
}

enum ArchField<'a> {
    Native(&'a Value),
    Wire(&'a PyValue),
}

impl<'a> ArchField<'a> {
    fn get(self, key: &str) -> R<Self> {
        match self {
            Self::Native(value) => record_field(value, key).map(Self::Native),
            Self::Wire(value) => jget(value, key).map(Self::Wire),
        }
    }

    fn text(self) -> Option<String> {
        match self {
            Self::Native(value) => value.as_str().map(str::to_owned),
            Self::Wire(value) => jstr(value),
        }
    }

    fn to_owned(&self) -> ArchRecord {
        match self {
            Self::Native(value) => ArchRecord::Native((*value).clone()),
            Self::Wire(value) => ArchRecord::Wire((*value).clone()),
        }
    }
}

enum ArchObject<'a> {
    Native(&'a mut Map<String, Value>),
    Wire(&'a mut PyDict),
}

impl<'a> ArchObject<'a> {
    fn child(self, key: &str) -> R<Self> {
        let not_object = || Fail::new("TypeError", "not a dict");
        let missing = || Fail::new("KeyError", repr(key));
        match self {
            Self::Native(fields) => fields.get_mut(key).ok_or_else(missing)?
                .as_object_mut().map(Self::Native).ok_or_else(not_object),
            Self::Wire(fields) => match fields.get_mut(key).ok_or_else(missing)? {
                PyValue::Dict(child) => Ok(Self::Wire(child)),
                _ => Err(not_object()),
            },
        }
    }

    fn field(&self, key: &str) -> R<ArchField<'_>> {
        match self {
            Self::Native(fields) => fields.get(key).map(ArchField::Native),
            Self::Wire(fields) => fields.get(key).map(ArchField::Wire),
        }.ok_or_else(|| Fail::new("KeyError", repr(key)))
    }

    fn set(&mut self, key: &str, value: impl Into<Value>) {
        let value = value.into();
        match self {
            Self::Native(fields) => { fields.insert(key.to_owned(), value); }
            Self::Wire(fields) => fields.set(key, PyValue::from(value)),
        }
    }

    fn set_record(&mut self, key: &str, record: ArchRecord) {
        match (self, record) {
            (Self::Native(fields), ArchRecord::Native(value)) => {
                fields.insert(key.to_owned(), value);
            }
            (Self::Wire(fields), value) => fields.set(key, value.into_wire()),
            // These records are copied within the same parsed document.
            (Self::Native(_), ArchRecord::Wire(_)) => unreachable!("record came from this native document"),
        }
    }

    fn remove(&mut self, key: &str) {
        match self {
            Self::Native(fields) => { fields.shift_remove(key); }
            Self::Wire(fields) => *(*fields) = without(fields, key),
        }
    }

    fn empty_record(&self) -> ArchRecord {
        match self {
            Self::Native(_) => ArchRecord::Native(Value::Object(Map::new())),
            Self::Wire(_) => ArchRecord::Wire(PyValue::Dict(PyDict::new())),
        }
    }
}

/// The ledger document of the fixture and a handle on one variant entry.
struct Ledger {
    root: PathBuf,
    doc: ArchRecord,
}

impl Ledger {
    fn load(root: &Path) -> R<Ledger> {
        Ok(Ledger { root: root.to_path_buf(), doc: ArchRecord::load(&root.join(LEDGER))? })
    }
    fn variants(&mut self) -> R<ArchObject<'_>> {
        self.doc.object_mut("not a dict")?.child("source_build_variants")
    }
    fn entry(&mut self, id: &str) -> R<ArchObject<'_>> {
        self.variants()?.child(id)
    }
    fn entry_value(&self, id: &str) -> R<ArchRecord> {
        Ok(self.doc.field().get("source_build_variants")?.get(id)?.to_owned())
    }
    fn save(&self) -> R {
        self.doc.write(&self.root.join(LEDGER), false)
    }
}

/// `PyDict` with one key removed (`dict.pop(k, None)`), insertion order kept.
fn without(d: &PyDict, key: &str) -> PyDict {
    let mut out = PyDict::new();
    for (k, v) in d.iter() {
        if !k.equals(key) {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

/// `_write_arch_regression_artifact(root, entry)`.
fn write_arch_regression_artifact(root: &Path, mut entry: ArchObject<'_>) -> R {
    let rel = ".claude/policies/arch_variant_evidence/test-regression.json";
    let mut artifact = entry.empty_record();
    {
        let mut fields = artifact.object_mut("not a dict")?;
        fields.set("schema_version", 1);
        fields.set("kind", "arch_variant_regression");
        fields.set("result", "PASS");
        for k in ["variant_id", "vllm_repo", "vllm_ref", "track", "architecture", "image_tag"] {
            fields.set_record(k, entry.field(k)?.to_owned());
        }
        fields.set("existing_models", json!(["fixture-existing-model"]));
    }
    artifact.write(&root.join(rel), true)?;
    entry.set("regression_evidence", json!({"path": rel}));
    Ok(())
}

/// `_mutate_arch_artifact(root, entry, field, mutate)`.
fn mutate_arch_artifact(root: &Path, entry: &ArchRecord, field: &str, mutate: impl FnOnce(ArchObject<'_>)) -> R {
    let rel = entry.field().get(field)?.get("path")?.text().ok_or_else(|| Fail::new("TypeError", "pointer path"))?;
    let path = root.join(rel);
    let mut artifact = ArchRecord::load(&path)?;
    mutate(artifact.object_mut("not a dict")?);
    artifact.write(&path, true)
}

fn replace_in(path: &Path, old: &str, new: &str) -> R {
    let text = read_path(path)?;
    write(path, &text.replace(old, new))
}

/// The first registry record with nonempty matching evidence supplies the class.
fn classify<'a>(patterns: &'a [PatternRecord], text: &str) -> R<&'a str> {
    for p in patterns {
        let evidence = p.evidence(text)
            .map_err(|e| Fail::new("re.error", format!("{e:?}")))?;
        if !evidence.is_empty() {
            return Ok(p.class.as_deref().unwrap_or_default());
        }
    }
    Ok("unknown")
}

pub fn predicate_ARCH_WALL_VARIANT_LADDER_C1() -> R {
    let path = repo_root().join(FAILURE_PATTERNS);
    let patterns = load_pattern_records(&path.to_string_lossy())
        .map_err(|e| Fail::new("OSError", format!("load_patterns failed: {e:?}")))?;
    req(classify(&patterns, "ModuleNotFoundError: No module named 'uvloop'")? == "requirements-fixable", "predicate requirement failed at original line 2753")?;
    req(classify(&patterns, "No module named 'torch._opaque_base'")? == "source-build-class", "predicate requirement failed at original line 2754")?;
    let tmp = TempDir::new("arch-c1-")?;
    let root = arch_contract_repo(tmp.path())?;
    req(arch_codes(&root)?.is_empty(), "predicate requirement failed at original line 2757")?;
    replace_in(&root.join(DOCKERFILE_TEMPLATE), "checkout --detach ${VLLM_REF}", "checkout main")?;
    req(has(&root, "ARCH_VARIANT_SOURCE_OVERRIDE_UNWIRED")?, "predicate requirement failed at original line 2766")?;
    Ok(())
}

pub fn predicate_ARCH_WALL_VARIANT_LADDER_C2() -> R {
    let resolved = vd(vec![
        ("vllm_version", vs("0.25.1")),
        ("torch", vd(vec![("pin", vs("2.11.0"))])),
        ("ngc_base", vd(vec![("tag", vs("26.05-py3")), ("cuda_version", vs("13.2"))])),
        ("build_track", vd(vec![("decision", vs("source-build"))])),
        ("wheel", vd(vec![])),
        ("source_build", vd(vec![("torch_cuda_arch", vs("12.1a"))])),
    ]);
    let manifest = vd(vec![("cpu_arch", vs("aarch64")), ("nas_model_path", vs(""))]);
    let tag = ctx_get(&build_context(&manifest, &resolved)?, "IMAGE_TAG")?;
    req(tag == "0.25.1-cu132-aarch64-source", "predicate requirement failed at original line 2776")?;
    let with_model = vd(vec![("cpu_arch", vs("aarch64")), ("nas_model_path", vs("")), ("model_name", vs("deepseek-v4-flash"))]);
    req(ctx_get(&build_context(&with_model, &resolved)?, "IMAGE_TAG")? == tag, "predicate requirement failed at original line 2778")?;

    let tmp = TempDir::new("arch-c2-")?;
    let root = arch_contract_repo(tmp.path())?;
    let mut l = Ledger::load(&root)?;
    l.entry(VARIANT)?.set("image_tag", "easy-vllm:deepseek-v4-flash-source-sm12x");
    l.save()?;
    req(has(&root, "ARCH_VARIANT_MODEL_KEYED_IMAGE")?, "predicate requirement failed at original line 2785")?;
    // `doc["source_build_variants"]["track-sm12x"] = doc[...].pop("deepseek-v4-flash-sm12x")`
    let moved = l.entry_value(VARIANT)?;
    {
        let mut vars = l.variants()?;
        vars.remove(VARIANT);
        vars.set_record("track-sm12x", moved);
    }
    l.save()?;
    req(has(&root, "ARCH_VARIANT_MODEL_KEYED_IMAGE")?, "renaming the attacker-controlled ledger key must not hide a model-keyed image")?;
    l.entry("track-sm12x")?.set("image_tag", "easy-vllm:0.23.0-cu132-aarch64-source-wrong");
    l.save()?;
    req(has(&root, "ARCH_VARIANT_NOT_SUPERSET_TAG")?, "predicate requirement failed at original line 2794")?;
    Ok(())
}

pub fn predicate_ARCH_WALL_VARIANT_LADDER_C3() -> R {
    {
        let tmp = TempDir::new("arch-c3a-")?;
        let root = arch_contract_repo(tmp.path())?;
        let mut l = Ledger::load(&root)?;
        {
            let mut base = l.entry(VARIANT)?;
            base.set("status", "VALIDATED");
            write_arch_regression_artifact(&root, base)?;
        }
        l.save()?;
        req(!has(&root, "ARCH_VARIANT_MULTIPLE_ACTIVE_TRACKS")?, "predicate requirement failed at original line 2806")?;
        let mut other = l.entry_value(VARIANT)?;
        let mut fields = other.object_mut("entry")?;
        fields.set("image_tag", "easy-vllm:0.23.0-cu132-aarch64-source-sm121a");
        fields.set("track", "source-sm121a");
        l.variants()?.set_record("other-model-sm121a", other);
        l.save()?;
        req(has(&root, "ARCH_VARIANT_MULTIPLE_ACTIVE_TRACKS")?, "predicate requirement failed at original line 2810")?;
    }
    {
        let tmp = TempDir::new("arch-c3b-")?;
        let root = arch_contract_repo(tmp.path())?;
        let mut l = Ledger::load(&root)?;
        let mut hidden = l.entry_value(VARIANT)?;
        let mut fields = hidden.object_mut("entry")?;
        l.variants()?.remove(VARIANT);
        fields.set("status", "VALIDATED");
        fields.remove("regression_evidence");
        fields.set("image_tag", "easy-vllm:deepseek-v4-flash-source-sm12x");
        l.variants()?.set_record("_hidden_active_variant", hidden);
        l.save()?;
        req(has(&root, "ARCH_VARIANT_METADATA_KEY_INVALID")?, "predicate requirement failed at original line 2821")?;
    }
    {
        let tmp = TempDir::new("arch-c3c-")?;
        let root = arch_contract_repo(tmp.path())?;
        let mut l = Ledger::load(&root)?;
        {
            let mut e = l.entry(VARIANT)?;
            e.set("status", "UNVALIDATED");
            write_arch_regression_artifact(&root, e)?;
        }
        l.save()?;
        req(has(&root, "ARCH_VARIANT_ACTIVE_NOT_VALIDATED")?, "predicate requirement failed at original line 2830")?;
    }
    {
        let tmp = TempDir::new("arch-c3d-")?;
        let root = arch_contract_repo(tmp.path())?;
        let mut l = Ledger::load(&root)?;
        for bad in ["SUPERSEDED_PENDING", "SUPERSEDED", "SUPERSEDED@0.24", "SUPERSEDED@0.24.0.1"] {
            {
                let mut e = l.entry(VARIANT)?;
                e.set("status", bad);
                e.remove("regression_evidence");
            }
            l.save()?;
            let codes = arch_codes(&root)?;
            req(codes.contains("ARCH_VARIANT_STATUS_INVALID"), format!("{} must be refused as a malformed retirement marker", repr(bad)))?;
            req(codes.contains("ARCH_VARIANT_ACTIVE_NOT_VALIDATED"), format!("{} must fall through to the active-track gate, never be silently retired", repr(bad)))?;
        }
        l.entry(VARIANT)?.set("status", "SUPERSEDED@0.24.0; whatever prose the maintainer chooses to write here");
        l.save()?;
        let codes = arch_codes(&root)?;
        req(!codes.contains("ARCH_VARIANT_STATUS_INVALID"), "a well-formed retirement marker must be admitted regardless of its trailing prose")?;
        req(!codes.contains("ARCH_VARIANT_ACTIVE_NOT_VALIDATED"), "a retired variant must not be evaluated as an active track")?;
    }
    {
        let tmp = TempDir::new("arch-c3e-")?;
        let root = arch_contract_repo(tmp.path())?;
        let mut l = Ledger::load(&root)?;
        {
            let mut d = l.doc.object_mut("not a dict")?;
            d.set("schema_version", json!([]));
            d.set("unexpected", true);
        }
        l.entry(VARIANT)?.set("unexpected", true);
        l.save()?;
        let codes = arch_codes(&root)?;
        req(codes.contains("ARCH_VARIANT_LEDGER_SHAPE_INVALID"), "predicate requirement failed at original line 2856")?;
        req(codes.contains("ARCH_VARIANT_ENTRY_UNKNOWN_FIELD"), "predicate requirement failed at original line 2857")?;
    }
    Ok(())
}

/// One fixture whose variant's approval artifact is rewritten by `mutate`; returns whether `code` fires.
fn approval_mutation_fires(tag: &str, code: &str, mutate: impl FnOnce(ArchObject<'_>)) -> R<bool> {
    let tmp = TempDir::new(tag)?;
    let root = arch_contract_repo(tmp.path())?;
    let l = Ledger::load(&root)?;
    let entry = l.entry_value(VARIANT)?;
    mutate_arch_artifact(&root, &entry, "evidence", mutate)?;
    l.save()?;
    has(&root, code)
}

pub fn predicate_ARCH_WALL_VARIANT_LADDER_C4() -> R {
    let guard = rt::patch_guard("99.99-py3", "9.9.9", false);
    req(guard.contains("HITL discovery loop"), "predicate requirement failed at original line 2863")?;
    req(guard.trim_end().ends_with("exit 1"), "predicate requirement failed at original line 2864")?;
    req(guard.contains("UNVALIDATED, not IMPOSSIBLE"), "predicate requirement failed at original line 2865")?;
    {
        let tmp = TempDir::new("arch-c4a-")?;
        let root = arch_contract_repo(tmp.path())?;
        let mut l = Ledger::load(&root)?;
        let original_pointer = l.entry(VARIANT)?.field("evidence")?.to_owned();
        l.entry(VARIANT)?.set("evidence", json!({"path": "missing-approval.json"}));
        l.save()?;
        req(has(&root, "ARCH_VARIANT_ARTIFACT_UNBOUND")?, "predicate requirement failed at original line 2873")?;

        l.entry(VARIANT)?.set_record("evidence", original_pointer.clone());
        let apath = root.join(original_pointer.field().get("path")?.text().unwrap_or_default());
        let mut artifact = ArchRecord::load(&apath)?;
        artifact.object_mut("not a dict")?.set("result", "FAIL");
        artifact.write(&apath, true)?;
        l.save()?;
        req(has(&root, "ARCH_VARIANT_ARTIFACT_BINDING_MISMATCH")?, "predicate requirement failed at original line 2893")?;

        l.entry(VARIANT)?.set("evidence", "");
        l.save()?;
        req(has(&root, "ARCH_VARIANT_ARTIFACT_POINTER_INVALID")?, "predicate requirement failed at original line 2897")?;
        replace_in(&root.join(WORKFLOW), "testlog 기록 + 사람 승인", "사람 승인")?;
        req(has(&root, "ARCH_VARIANT_HITL_EVIDENCE_ORDER_INVALID")?, "predicate requirement failed at original line 2900")?;
    }
    req(approval_mutation_fires("arch-c4b-", "ARCH_VARIANT_APPROVAL_IDENTITY_MISSING", |mut a| a.set("approved_by", "HITL:AUTOMATION:unattended"))?,
        "predicate requirement failed at original line 2909")?;
    req(approval_mutation_fires("arch-c4c-", "ARCH_VARIANT_APPROVAL_GROUNDING_MISSING", |mut a| {
        a.set("source_evidence", "x");
        a.set("approved_scope", "x");
    })?, "predicate requirement failed at original line 2920")?;
    for (field, value) in [
        ("source_evidence", "plan_26062818 §999 R999 xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"),
        ("approved_scope", "This explicitly denies that serving smoke remains final arbitration for this variant."),
    ] {
        req(approval_mutation_fires("arch-c4d-", "ARCH_VARIANT_APPROVAL_GROUNDING_MISSING", |mut a| a.set(field, value))?,
            "predicate requirement failed at original line 2933")?;
    }
    {
        let tmp = TempDir::new("arch-c4e-")?;
        let root = arch_contract_repo(tmp.path())?;
        std::fs::remove_file(root.join(PROVENANCE)).map_err(|e| Fail::new("OSError", e.to_string()))?;
        req(has(&root, "ARCH_VARIANT_APPROVAL_GROUNDING_MISSING")?, "predicate requirement failed at original line 2938")?;
    }
    req(approval_mutation_fires("arch-c4f-", "ARCH_VARIANT_ARTIFACT_SHAPE_INVALID", |mut a| {
        a.remove("schema_version");
        a.set("unexpected", true);
    })?, "predicate requirement failed at original line 2949")?;
    Ok(())
}

pub fn predicate_ARCH_WALL_VARIANT_LADDER_C5() -> R {
    let tmp = TempDir::new("arch-c5-")?;
    let root = arch_contract_repo(tmp.path())?;
    let mut l = Ledger::load(&root)?;
    {
        let mut e = l.entry(VARIANT)?;
        e.set("status", "VALIDATED");
        e.remove("regression_evidence");
    }
    l.save()?;
    req(has(&root, "ARCH_VARIANT_REGRESSION_EVIDENCE_MISSING")?, "predicate requirement failed at original line 2961")?;
    write_arch_regression_artifact(&root, l.entry(VARIANT)?)?;
    l.save()?;
    req(!has(&root, "ARCH_VARIANT_REGRESSION_EVIDENCE_MISSING")?, "predicate requirement failed at original line 2964")?;
    let entry = l.entry_value(VARIANT)?;
    let rpath = root.join(entry.field().get("regression_evidence")?.get("path")?.text().unwrap_or_default());
    let mut regression = ArchRecord::load(&rpath)?;
    regression.object_mut("not a dict")?.set("existing_models", json!([]));
    regression.write(&rpath, true)?;
    l.save()?;
    req(has(&root, "ARCH_VARIANT_REGRESSION_MODELS_MISSING")?, "predicate requirement failed at original line 2982")?;
    mutate_arch_artifact(&root, &entry, "regression_evidence", |mut a| a.set("existing_models", true))?;
    l.save()?;
    req(has(&root, "ARCH_VARIANT_REGRESSION_MODELS_MISSING")?, "predicate requirement failed at original line 2986")?;
    Ok(())
}
