//! `render_dockerfile.py`, unit B: the template render (`--template`/`--resolved`, `--canonical-kind`/`--topology`) with the source-build key
//! guard, the build-ledger stanza, the Flag gate and the COPY-context directories. `--self-test` is `render_selftest` (see
//! `render_dockerfile::run`).
//!
//! The ledger body (`_LEDGER_PY` of the original) is not run here: it is the byte-for-byte text of the original literal
//! (`render_ledger_body.txt`) with its two `__EASY_VLLM_LEDGER_*__` tokens replaced by `json.dumps` text.

use crate::gate_cli::{self, Values};
use crate::render_dockerfile::{
    json_string, key_error, os_error, py_repr_str, type_name, value_error, Raised, V,
};
use crate::shell_json::{LoadError, ShellJson};
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::yaml;
use recipe_runtime::error::ErrorKind;
use role_contract::manifest_gate::{evaluate_manifest_value, manifest_or_empty, GateFailure};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const IMAGE_NAME: &str = "easy-vllm";
const LEDGER_BODY: &str = include_str!("render_ledger_body.txt");

/// The tracked source-build ledger (validated keys, the ray requirement used when the target declares none, the compile-job memory that turns
/// manifest host facts into `BUILD_JOBS`), relative to the repository root. Freezing a key is an edit of this file with its evidence.
pub const SOURCE_BUILD_LEDGER: &str =
    role_contract::repo_input::RepoInput::runtime("policies/source_build_ledger.json").rel;

/// The tracked architecture variant ledger referenced by `Dockerfile.source-build.template` and `sub_node/harness_verify.sh`.
pub const ARCH_VARIANT_LEDGER: &str =
    role_contract::repo_input::RepoInput::runtime("policies/arch_variant_ledger.json").rel;

/// The parsed source-build ledger.
#[derive(Clone, Debug)]
pub struct SourceBuildLedger {
    /// `(NGC base tag, vLLM version)` pairs whose source build and smoke passed.
    pub validated: Vec<(String, String)>,
    /// The ray requirement used only when the target's requirements declare no ray.
    pub ray: String,
    /// MiB of host memory one compile job is given.
    pub compile_job_mib: u64,
}

impl SourceBuildLedger {
    pub fn has(&self, ngc_tag: &str, vllm: &str) -> bool {
        self.validated.iter().any(|(a, b)| a == ngc_tag && b == vllm)
    }
}

fn ledger_error(message: String) -> Raised {
    Raised {
        kind: ErrorKind::Value,
        message: format!("source-build ledger ({SOURCE_BUILD_LEDGER}): {message} — fail-closed"),
    }
}

/// Reads and validates the ledger at `path`.
pub fn load_source_build_ledger(path: &Path) -> Result<SourceBuildLedger, Raised> {
    let bytes = std::fs::read(path).map_err(|e| ledger_error(format!("{}: {e}", path.display())))?;
    let doc: Value = agent_runtime_support::serde_json::from_slice(&bytes)
        .map_err(|e| ledger_error(format!("not JSON: {e}")))?;
    if doc.get("schema_version").and_then(Value::as_u64) != Some(1) {
        return Err(ledger_error("schema_version must be 1".into()));
    }
    let text = |v: Option<&Value>, what: &str| -> Result<String, Raised> {
        v.and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| ledger_error(format!("{what} must be a non-empty string")))
    };
    let mut validated = Vec::new();
    for (at, key) in doc
        .get("validated_keys")
        .and_then(Value::as_array)
        .ok_or_else(|| ledger_error("validated_keys must be an array".into()))?
        .iter()
        .enumerate()
    {
        text(key.get("evidence"), &format!("validated_keys[{at}].evidence"))?;
        validated.push((
            text(key.get("ngc_tag"), &format!("validated_keys[{at}].ngc_tag"))?,
            text(key.get("vllm"), &format!("validated_keys[{at}].vllm"))?,
        ));
    }
    let ray = doc.get("ray");
    text(ray.and_then(|r| r.get("evidence")), "ray.evidence")?;
    let ray = text(ray.and_then(|r| r.get("requirement")), "ray.requirement")?;
    let jobs = doc.get("compile_job_mib");
    text(jobs.and_then(|j| j.get("evidence")), "compile_job_mib.evidence")?;
    let compile_job_mib = jobs
        .and_then(|j| j.get("value"))
        .and_then(Value::as_u64)
        .filter(|v| *v > 0)
        .ok_or_else(|| ledger_error("compile_job_mib.value must be a positive integer".into()))?;
    Ok(SourceBuildLedger {
        validated,
        ray,
        compile_job_mib,
    })
}

/// The tracked ledger found above the running executable.
pub fn source_build_ledger() -> Result<SourceBuildLedger, Raised> {
    let exe = std::env::current_exe().map_err(|e| ledger_error(format!("current executable unknown: {e}")))?;
    let path = exe
        .ancestors()
        .map(|dir| dir.join(SOURCE_BUILD_LEDGER))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| ledger_error(format!("not found above {}", exe.display())))?;
    load_source_build_ledger(&path)
}

/// The validated `(NGC base, vLLM)` keys of the tracked ledger.
pub fn validated_source_build_keys() -> Result<Vec<(String, String)>, Raised> {
    source_build_ledger().map(|ledger| ledger.validated)
}

/// One hand-written entry of `INHERITED_SOURCE_BUILD_KEYS` (a human adds a line at gate G1.6; the ledger is empty on purpose).
#[derive(Clone)]
struct InheritEntry {
    key: (&'static str, &'static str),
    inherits: (&'static str, &'static str),
    attestation: &'static str,
    approved_by: &'static str,
    approved_kst: &'static str,
}
const INHERITED_SOURCE_BUILD_KEYS: &[InheritEntry] = &[];
const INHERIT_ATTESTATION_SUFFIX: &str = "#upstream_delta";

fn attr_error<T>(v: &V) -> Result<T, Raised> {
    Err(Raised {
        kind: ErrorKind::Attribute,
        message: format!("'{}' object has no attribute 'get'", type_name(v)),
    })
}

/// `v.get(k1, {}).get(k2, {})....get(last)`: an absent intermediate is an empty dict, a present non-dict one raises.
fn chain<'a>(v: &'a V, keys: &[&str]) -> Result<Option<&'a V>, Raised> {
    let mut cur = v;
    for (i, key) in keys.iter().enumerate() {
        if !matches!(cur, V::Dict(_)) {
            return attr_error(cur);
        }
        match cur.get(key) {
            None => return Ok(None),
            Some(next) => {
                if i + 1 == keys.len() {
                    return Ok(Some(next));
                }
                cur = next;
            }
        }
    }
    Ok(Some(cur))
}

fn str_or(v: Option<&V>, default: &str) -> String {
    v.map_or_else(|| default.to_string(), V::py_str)
}

/// `str(x or "")`
fn str_truthy(v: Option<&V>) -> String {
    match v {
        Some(x) if x.truthy() => x.py_str(),
        _ => String::new(),
    }
}

fn opt_repr(v: Option<&V>) -> String {
    v.map_or_else(|| "None".to_string(), V::py_repr)
}

fn echo_safe(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('"', "'")
        .replace('\\', "/")
}

fn norm_ref(v: Option<&V>) -> String {
    let r = str_truthy(v);
    let r = r.trim();
    r.strip_prefix('v').unwrap_or(r).to_string()
}

fn py_list_repr(items: &[String]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|s| py_repr_str(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn is_int_one(v: Option<&V>) -> bool {
    match v {
        Some(V::Int(n)) => n == "1",
        Some(V::Bool(b)) => *b,
        Some(V::Float(f)) => *f == 1.0,
        _ => false,
    }
}

type Checks = Vec<(&'static str, bool, String)>;

/// `_inherit_eligibility`: (ok, checks, attestation)
fn inherit_eligibility<'a>(
    validated: &SourceBuildLedger,
    ngc_tag: &str,
    vllm_version: &str,
    entry: &InheritEntry,
    resolved: &'a V,
) -> (bool, Checks, Option<&'a V>) {
    let mut checks: Checks = Vec::new();
    let mut ck = |name: &'static str, ok: bool, detail: String| {
        checks.push((name, ok, detail));
    };
    let mut missing = Vec::new();
    for (name, empty) in [
        ("inherits", false),
        ("attestation", entry.attestation.is_empty()),
        ("approved_by", entry.approved_by.is_empty()),
        ("approved_kst", entry.approved_kst.is_empty()),
    ] {
        if empty {
            missing.push(name.to_string());
        }
    }
    ck(
        "entry_shape",
        missing.is_empty(),
        format!("필수 필드 결손: {}", py_list_repr(&missing)),
    );
    ck("base_shape", true, String::new());
    ck(
        "base_same_ngc",
        entry.inherits.0 == ngc_tag,
        format!("상속원 NGC({}) != 대상 NGC({ngc_tag}) — 출구①은 **같은 NGC 베이스** 위의 vLLM bump 만 덮는다", entry.inherits.0),
    );
    ck(
        "base_validated",
        validated.has(entry.inherits.0, entry.inherits.1),
        format!(
            "상속원 ('{}', '{}') 가 검증 원장(source_build_ledger.json validated_keys)에 없음 — 상속의 상속(체인) 금지",
            entry.inherits.0, entry.inherits.1
        ),
    );
    let ptr = entry.attestation;
    ck(
        "attestation_pointer",
        ptr.ends_with(INHERIT_ATTESTATION_SUFFIX)
            && ptr.chars().count() > INHERIT_ATTESTATION_SUFFIX.chars().count(),
        format!(
            "attestation 포인터가 '<경로>{INHERIT_ATTESTATION_SUFFIX}' 형식이 아님: {}",
            py_repr_str(ptr)
        ),
    );
    let att = resolved
        .get("upstream_delta")
        .filter(|a| matches!(a, V::Dict(d) if !d.is_empty()));
    let Some(att) = att else {
        ck(
            "attestation_present",
            false,
            "렌더 입력(resolved)에 'upstream_delta' 블록이 없다 — judge_version_delta.sh --write-resolved 로 발행하지 않았거나 다른 resolved 를 렌더 중이다".into(),
        );
        return (false, checks, None);
    };
    ck("attestation_present", true, String::new());
    ck(
        "attestation_schema",
        is_int_one(att.get("schema_version")),
        format!(
            "attestation schema_version={} 이 승인목록 [1] 밖",
            opt_repr(att.get("schema_version"))
        ),
    );
    let prov = att.get("provenance");
    ck(
        "attestation_provenance",
        matches!(prov, Some(V::Str(s)) if s == "measured"),
        format!(
            "provenance={} (measured 만 상속 근거가 된다 — 모의·dry-run 금지)",
            opt_repr(prov)
        ),
    );
    let to_ok = norm_ref(att.get("to_ref")) == vllm_version;
    let from_ok = norm_ref(att.get("from_ref")) == entry.inherits.1;
    ck(
        "attestation_refs",
        to_ok && from_ok,
        format!(
            "attestation {}->{} 이 상속 주장 {}->{vllm_version} 와 불일치",
            opt_repr(att.get("from_ref")),
            opt_repr(att.get("to_ref")),
            entry.inherits.1
        ),
    );
    let verdict_of = |key: &str| -> Option<&V> {
        att.get(key)
            .filter(|b| b.truthy())
            .and_then(|b| b.get("verdict"))
    };
    let ax_a = verdict_of("axis_A_build_input");
    ck(
        "axis_A_no_impact",
        matches!(ax_a, Some(V::Str(s)) if s == "NO_IMPACT"),
        format!("axis_A={} (NO_IMPACT 필요)", opt_repr(ax_a)),
    );
    let ax_b_block = att.get("axis_B_port_scope").filter(|b| b.truthy());
    let ax_b = ax_b_block.and_then(|b| b.get("verdict"));
    let srr = ax_b_block.and_then(|b| b.get("silent_revert_risk"));
    ck(
        "axis_B_no_silent_revert",
        matches!(srr, Some(V::List(l)) if l.is_empty()),
        format!(
            "axis_B.silent_revert_risk={} — 빈 리스트여야 한다(axis_B.verdict={}; WOULD_REVERT/UNDETERMINED 프로브가 남아 있거나 필드가 없다)",
            opt_repr(srr),
            opt_repr(ax_b)
        ),
    );
    let gv = att.get("verdict");
    ck(
        "global_verdict",
        matches!(gv, Some(V::Str(s)) if s == "NO_IMPACT" || s == "IMPACT"),
        format!("전역 verdict={} — UNDETERMINED/미지 는 상속 근거가 아니다(미판정이 무영향으로 세탁되는 것을 막는다)", opt_repr(gv)),
    );
    let unk = att.get("unknown");
    ck(
        "unknown_empty",
        matches!(unk, Some(V::List(l)) if l.is_empty()),
        format!("unknown={} (비어 있어야 한다)", opt_repr(unk)),
    );
    let _ = entry.key;
    (checks.iter().all(|(_, ok, _)| *ok), checks, Some(att))
}

fn patch_guard_with(
    validated: &SourceBuildLedger,
    ledger: &[InheritEntry],
    ngc_tag: &str,
    vllm: &str,
    resolved: &V,
    allow_unvalidated: bool,
) -> String {
    let key = (ngc_tag, vllm);
    if validated.has(ngc_tag, vllm) {
        return format!(
            "RUN echo \"[guard] source-build key ({ngc_tag} x vLLM {vllm}): validated patch set ((ngc_base x vllm_version) keyed) — proceeding.\""
        );
    }
    if let Some(entry) = ledger.iter().find(|e| e.key == key) {
        let (ok, checks, att) = inherit_eligibility(validated, ngc_tag, vllm, entry, resolved);
        let base_s = format!("('{}', '{}')", entry.inherits.0, entry.inherits.1);
        if let (true, Some(att)) = (ok, att) {
            let ax_c = att
                .get("axis_C_model_path")
                .filter(|b| b.truthy())
                .and_then(|b| b.get("verdict"));
            let axa = att
                .get("axis_A_build_input")
                .filter(|b| b.truthy())
                .and_then(|b| b.get("verdict"));
            let axb = att.get("axis_B_port_scope").filter(|b| b.truthy());
            let srr_len = match axb.and_then(|b| b.get("silent_revert_risk")) {
                Some(V::List(l)) => l.len(),
                _ => 0,
            };
            let unk_len = match att.get("unknown") {
                Some(V::List(l)) => l.len(),
                _ => 0,
            };
            let basis = format!(
                "axis_A={} axis_B={}(silent_revert_risk={srr_len}) unknown={unk_len}",
                axa.map_or("None".to_string(), V::py_str),
                axb.and_then(|b| b.get("verdict"))
                    .map_or("None".to_string(), V::py_str)
            );
            let es = |v: Option<&V>| echo_safe(&v.map_or("None".to_string(), V::py_str));
            return format!(
                "RUN echo \"[guard] source-build key ({ngc_tag} x vLLM {vllm}): INHERITED from {}.\" && \\\n    echo \"  -> basis: upstream_delta {} verdict={} {}\" && \\\n    echo \"  -> attestation: {} (judge_version_delta.sh · provenance={} · delta_source={})\" && \\\n    echo \"  -> approved_by: {} @ {} (HITL 게이트 G1.6 — 이 항목은 사람이 손으로 등재했다. Judge 는 가드를 넓히지 않는다)\" && \\\n    echo \"  -> scope: 상속되는 것은 **빌드 키**(패치 셋 적용가능성)뿐이다. 기능 판정 아님 — axis_C={}.\" && \\\n    echo \"  -> arbiter = smoke (workflow S3 · HITL 게이트 ③). 상속은 스모크를 면제하지 않는다.\" && \\\n    echo \"  -> 출구① 계약: skills/upstream-version-watch/references/source-build.md §3.1\"",
                echo_safe(&base_s),
                echo_safe(&format!("{}->{}", opt_repr_py(att.get("from_ref")), opt_repr_py(att.get("to_ref")))),
                es(att.get("verdict")),
                echo_safe(&basis),
                echo_safe(entry.attestation),
                es(att.get("provenance")),
                es(att.get("delta_source")),
                echo_safe(entry.approved_by),
                echo_safe(entry.approved_kst),
                es(ax_c),
            );
        }
        let reasons: Vec<String> = checks
            .iter()
            .filter(|(_, ok, _)| !ok)
            .map(|(n, _, d)| format!("{n}: {d}"))
            .collect();
        let reasons = if reasons.is_empty() {
            "unknown".to_string()
        } else {
            reasons.join("; ")
        };
        return format!(
            "RUN echo \"ERROR: source-build key ({ngc_tag} x vLLM {vllm}) declares an INHERITED_SOURCE_BUILD_KEYS entry, but the inheritance is NOT eligible.\" && \\\n    echo \"  -> refused: {}\" && \\\n    echo \"  -> 상속은 **증거로만** 성립한다 — 성립 조건 정본 = skills/upstream-version-watch/references/source-build.md §3.1. 선언은 증거가 아니다.\" && \\\n    echo \"  -> --allow-unvalidated 로 우회되지 않는다 — 이것은 미검증 키가 아니라 **원장 항목의 결함**이다(D3: 우회 말고 경로를 고친다).\" && \\\n    echo \"  -> fix: judge_version_delta.sh 를 재실행해 resolved.json#upstream_delta 를 갱신하거나, INHERITED 항목을 지우고 출구②(--allow-unvalidated)/③(source-build.md §3)로 간다.\" && exit 1",
            echo_safe(&reasons)
        );
    }
    if allow_unvalidated {
        return format!(
            "RUN echo \"WARN: source-build key ({ngc_tag} x vLLM {vllm}) is UNVALIDATED — attempt-build under HITL override (--allow-unvalidated).\" && \\\n    echo \"  -> arbiter = smoke (workflow S3). REQUIRED: record this attempt in docs/testlog/.\" && \\\n    echo \"  -> on smoke PASS: codify the key into policies/source_build_ledger.json validated_keys (skills/upstream-version-watch/references/source-build.md §3).\""
        );
    }
    format!(
        "RUN echo \"ERROR: source-build key ({ngc_tag} x vLLM {vllm}) has NO validated patch set.\" && \\\n    echo \"  -> this is UNVALIDATED, not IMPOSSIBLE — 미검증이지 불가 판정 아님(시도-우선 따름정리).\" && \\\n    echo \"  -> run skills/upstream-version-watch/references/source-build.md §3 HITL discovery loop, then graduate the verified\" && \\\n    echo \"     patches into Dockerfile.source-build.template ((ngc_base x vllm_version) guarded, P6 catalog).\" && \\\n    echo \"  -> or: human-approved attempt-build via render --allow-unvalidated (WARN + testlog 의무).\" && \\\n    echo \"  -> refusing to build on unvalidated determinism (plan rev3 §5).\" && exit 1"
    )
}

/// `_patch_guard(ngc_tag, vllm_version)` of the original (`resolved=None`, the production `INHERITED_SOURCE_BUILD_KEYS`);
/// the original's module global `ALLOW_UNVALIDATED` is the explicit `allow_unvalidated` argument here.
pub fn patch_guard(ngc_tag: &str, vllm: &str, allow_unvalidated: bool) -> String {
    let validated = match source_build_ledger() {
        Ok(ledger) => ledger,
        Err(error) => {
            return format!(
                "RUN echo \"ERROR: {}\" && exit 1",
                echo_safe(&error.message)
            )
        }
    };
    patch_guard_with(
        &validated,
        INHERITED_SOURCE_BUILD_KEYS,
        ngc_tag,
        vllm,
        &V::None,
        allow_unvalidated,
    )
}

/// `f"{x}"` of a value (the `str()` form)
fn opt_repr_py(v: Option<&V>) -> String {
    v.map_or_else(|| "None".to_string(), V::py_str)
}

fn compact_cuda(cuda: &str) -> String {
    if cuda.contains('.') {
        let mut parts = cuda.split('.');
        let a = parts.next().unwrap_or("");
        let b = parts.next().unwrap_or("");
        format!("{a}{b}")
    } else {
        cuda.to_string()
    }
}

/// The local version label of the resolved wheel asset (`vllm-<v>[+cuNNN]-cp38-…`): `"+cuNNN"`, or `""` for an
/// upstream default variant. Read from `resolved.wheel.asset_name` — the name resolve_wheel found on the release —
/// never assembled from a CUDA guess. Source-build does not install a wheel, so it gets `""` without a check.
fn wheel_local(resolved: &V, vllm: &str, source: bool) -> Result<String, Raised> {
    if source {
        return Ok(String::new());
    }
    let asset = str_or(chain(resolved, &["wheel", "asset_name"])?, "");
    let prefix = format!("vllm-{vllm}");
    let label = asset
        .strip_prefix(&prefix)
        .and_then(|rest| rest.split_once("-cp").map(|(label, _)| label.to_string()));
    match label {
        Some(label) if label.is_empty() || label.starts_with('+') => Ok(label),
        _ => value_error(format!(
            "[render] FAIL: wheel 트랙인데 resolved.wheel.asset_name({asset:?})에서 vllm-{vllm}[+label]-cp… 를 읽을 수 없다 — resolve_wheel.sh 의 asset_name 을 넣어라"
        )),
    }
}

type ContextResult = Result<Vec<(&'static str, String)>, Raised>;

/// `build_context`: the ordered placeholder map.
pub fn build_context(manifest: &V, resolved: &V, allow_unvalidated: bool) -> ContextResult {
    build_context_with(
        INHERITED_SOURCE_BUILD_KEYS,
        manifest,
        resolved,
        allow_unvalidated,
    )
}

fn build_context_with(
    ledger: &[InheritEntry],
    manifest: &V,
    resolved: &V,
    allow_unvalidated: bool,
) -> ContextResult {
    if !matches!(resolved, V::Dict(_)) {
        return Err(Raised {
            kind: ErrorKind::Type,
            message: "resolved is not a mapping".into(),
        });
    }
    let Some(vllm) = resolved.get("vllm_version") else {
        return key_error("vllm_version".into());
    };
    let vllm = vllm.py_str();
    if !matches!(manifest, V::Dict(_)) {
        return Err(Raised {
            kind: ErrorKind::Type,
            message: "manifest is not a mapping".into(),
        });
    }
    let Some(arch) = manifest.get("cpu_arch") else {
        return key_error("cpu_arch".into());
    };
    let arch = arch.py_str();
    let validated = source_build_ledger()?;
    let torch_pin = str_or(chain(resolved, &["torch", "pin"])?, "");
    let ngc_tag = str_or(chain(resolved, &["ngc_base", "tag"])?, "");
    let decision = str_or(chain(resolved, &["build_track", "decision"])?, "");
    let source = decision.contains("source");
    let track = if source { "source" } else { "wheel" };
    let (wheel_cuda, wheel_manylinux) =
        if source && matches!(resolved.get("wheel"), None | Some(V::None)) {
            (String::new(), String::new())
        } else {
            (
                str_truthy(chain(resolved, &["wheel", "cuda"])?),
                str_truthy(chain(resolved, &["wheel", "manylinux"])?),
            )
        };
    let cuda;
    let dockerfile;
    if source {
        let c = compact_cuda(&str_or(chain(resolved, &["ngc_base", "cuda_version"])?, ""));
        if c.is_empty() {
            return value_error(
                "[render] FAIL: source-build 인데 resolved.ngc_base.cuda_version 미해소 — IMAGE_TAG 의 cu 를 정할 수 없다(resolve_ngc_tag.sh 의 cuda_version 을 넣어라 · 기본값 없음)".into(),
            );
        }
        cuda = c;
        dockerfile = "Dockerfile.source-build";
        let a = chain(resolved, &["source_build", "torch_cuda_arch"])?;
        let bad = match a {
            None | Some(V::None) => true,
            Some(x) => matches!(x.py_str().trim(), "" | "None" | "null"),
        };
        if bad {
            return Err(Raised {
                kind: ErrorKind::Exit(1),
                message: format!(
                    "[render] FAIL: source-build 인데 resolved.source_build.torch_cuda_arch 미해소({}) — resolve_build_track.sh 를 --sm-arch 또는 manifest compute_capability(terraforming_node 스캔)로 다시 돌려라. 다른 GPU 의 arch 를 기본값으로 쓰지 않는다.",
                    opt_repr(a)
                ),
            });
        }
    } else {
        // The image tag names the CUDA the vLLM binary runs on: the wheel's own label when the asset carries one
        // (+cuNNN), otherwise the base image's (an upstream default variant has no cu label of its own).
        cuda = if wheel_cuda.is_empty() {
            compact_cuda(&str_or(chain(resolved, &["ngc_base", "cuda_version"])?, ""))
        } else {
            wheel_cuda.clone()
        };
        if cuda.is_empty() {
            return value_error(
                "[render] FAIL: wheel 트랙인데 resolved.wheel.cuda 도 resolved.ngc_base.cuda_version 도 없다 — IMAGE_TAG 의 cu 를 정할 수 없다(기본값 없음)".into(),
            );
        }
        dockerfile = "Dockerfile";
    }
    let image_tag = format!("{vllm}-cu{cuda}-{arch}-{track}");
    let torch_cuda_arch = str_or(chain(resolved, &["source_build", "torch_cuda_arch"])?, "");
    let nas = str_or(manifest.get("nas_model_path"), "");
    Ok(vec![
        ("VLLM_VERSION", vllm.clone()),
        ("CPU_ARCH", arch),
        ("NGC_TAG", ngc_tag.clone()),
        ("TORCH_PIN", torch_pin),
        ("VLLM_REF", format!("v{vllm}")),
        ("TORCH_CUDA_ARCH", torch_cuda_arch),
        ("NAS_MODEL_PATH", nas),
        ("IMAGE_NAME", IMAGE_NAME.to_string()),
        ("IMAGE_TAG", image_tag),
        ("DOCKERFILE", dockerfile.to_string()),
        (
            "SOURCE_BUILD_PATCH_GUARD",
            patch_guard_with(&validated, ledger, &ngc_tag, &vllm, resolved, allow_unvalidated),
        ),
        ("CUDA_VERSION", wheel_cuda),
        ("VLLM_WHEEL_LOCAL", wheel_local(resolved, &vllm, source)?),
        ("VLLM_MANYLINUX", wheel_manylinux),
    ])
}

// ── placeholder scan ───────────────────────────────────────────────────────────────────────────────

/// Match `{{\s*<inner>\s*}}` at `i`; returns the end index.
fn match_placeholder(
    chars: &[char],
    i: usize,
    inner: &dyn Fn(&[char], usize) -> Option<usize>,
) -> Option<usize> {
    if chars.get(i) != Some(&'{') || chars.get(i + 1) != Some(&'{') {
        return None;
    }
    let mut j = i + 2;
    while j < chars.len() && chars[j].is_whitespace() {
        j += 1;
    }
    j = inner(chars, j)?;
    while j < chars.len() && chars[j].is_whitespace() {
        j += 1;
    }
    if chars.get(j) == Some(&'}') && chars.get(j + 1) == Some(&'}') {
        Some(j + 2)
    } else {
        None
    }
}

fn replace_key(text: &str, key: &str, value: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let key_chars: Vec<char> = key.chars().collect();
    let inner = |c: &[char], j: usize| -> Option<usize> {
        if c.len() >= j + key_chars.len() && c[j..j + key_chars.len()] == key_chars[..] {
            Some(j + key_chars.len())
        } else {
            None
        }
    };
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = match_placeholder(&chars, i, &inner) {
            out.push_str(value);
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn leftovers(text: &str) -> BTreeSet<String> {
    let chars: Vec<char> = text.chars().collect();
    let inner = |c: &[char], j: usize| -> Option<usize> {
        let mut k = j;
        while k < c.len() && (c[k].is_ascii_uppercase() || c[k].is_ascii_digit() || c[k] == '_') {
            k += 1;
        }
        // `[A-Z0-9_]+` is greedy but the closing `\s*}}` cannot start with such a character: no backtracking needed
        if k > j {
            Some(k)
        } else {
            None
        }
    };
    let mut found = BTreeSet::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = match_placeholder(&chars, i, &inner) {
            found.insert(chars[i..end].iter().collect());
            i = end;
        } else {
            i += 1;
        }
    }
    found
}

fn substitute(text: &str, context: &[(&'static str, String)]) -> Result<String, Raised> {
    let mut text = text.to_string();
    for (key, val) in context {
        text = replace_key(&text, key, val);
    }
    let left = leftovers(&text);
    if !left.is_empty() {
        let items: Vec<String> = left.into_iter().collect();
        return value_error(format!(
            "미치환 플레이스홀더 잔존(컨텍스트 누락): {}",
            py_list_repr(&items)
        ));
    }
    Ok(text)
}

#[path = "render_selftest.rs"]
pub(crate) mod selftest;

// ── build ledger stanza ────────────────────────────────────────────────────────────────────────────

const LEDGER_STANZA_HEAD: &str = "# ═════════════════════════════════════════════════════════════════════════════\n\
# [빌드 원장] /opt/easy-vllm/build_ledger.json — 이미지 자기서술(render_dockerfile.sh 단일 소유 주입)\n\
#   build-arg 목록 = 이 템플릿의 `^ARG` 줄에서 렌더 시 파생 · 분류 = 상태 줄 > 로그 토큰 > 종료코드.\n\
#   **마지막 RUN** 이어야 한다 — 이 레이어만 바뀌면 `_C` 컴파일 캐시가 보존된다.\n\
#   `import vllm._C` 금지(빌드 시 libcuda 없음) · 베이스 사실은 파일에서 읽는다(ARG 가 ENV 를 가린다).\n\
# ═════════════════════════════════════════════════════════════════════════════\n";

/// `re.findall(r"^ARG\s+([A-Za-z_][A-Za-z0-9_]*)", text, re.M)`, de-duplicated in order.
fn ledger_build_args(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let line_start = i == 0 || chars[i - 1] == '\n';
        if line_start && chars[i..].starts_with(&['A', 'R', 'G']) {
            let mut j = i + 3;
            let ws_start = j;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j > ws_start
                && j < chars.len()
                && (chars[j].is_ascii_alphabetic() || chars[j] == '_')
            {
                let mut k = j;
                while k < chars.len() && (chars[k].is_ascii_alphanumeric() || chars[k] == '_') {
                    k += 1;
                }
                let name: String = chars[j..k].iter().collect();
                if !out.contains(&name) {
                    out.push(name);
                }
                i = k;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn json_list(items: &[String]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|s| json_string(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn ledger_dockerfile_name(template_path: &Path) -> String {
    let name = template_path.file_name().map_or_else(
        || gate_cli::display_path(template_path),
        |n| n.to_string_lossy().into_owned(),
    );
    name.strip_suffix(".template")
        .map_or(name.clone(), str::to_string)
}

fn build_ledger_stanza(build_args: &[String], dockerfile: &str) -> String {
    let body = LEDGER_BODY
        .replace("__EASY_VLLM_LEDGER_ARGS__", &json_list(build_args))
        .replace("__EASY_VLLM_LEDGER_DOCKERFILE__", &json_string(dockerfile));
    format!("{LEDGER_STANZA_HEAD}RUN python3 - <<'PY'\n{body}PY")
}

fn json_load_error(error: &LoadError) -> Raised {
    Raised {
        kind: ErrorKind::from_class(error.class()).unwrap_or(ErrorKind::External(error.class())),
        message: error.to_string(),
    }
}

fn read_text(path: &Path) -> Result<String, Raised> {
    let bytes = std::fs::read(path).map_err(|e| os_error("open", &e, path))?;
    agent_runtime_support::encoding::decode_file_utf8(&bytes)
        .map(std::borrow::Cow::into_owned)
        .map_err(|error| Raised {
            kind: ErrorKind::TextDecode,
            message: error.to_string(),
        })
}

fn load_json(path: &Path) -> Result<V, Raised> {
    let text = read_text(path)?;
    let value = ShellJson::text(&text).map_err(|e| json_load_error(&e))?;
    Ok(match value {
        ShellJson::Native(value) => V::from_json(value),
        ShellJson::Wire(value) => V::from_wire(value),
    })
}

fn render(
    template_path: &Path,
    manifest: &V,
    resolution: &V,
    allow_unvalidated: bool,
) -> Result<String, Raised> {
    let text = read_text(template_path)?;
    let mut ctx = build_context(manifest, resolution, allow_unvalidated)?;
    // Values only some templates use are derived only when the template asks for them, so a wheel render does not need build-host facts.
    if uses_placeholder(&text, "BUILD_JOBS") || uses_placeholder(&text, "RAY_REQUIREMENT") {
        let ledger = source_build_ledger()?;
        if uses_placeholder(&text, "BUILD_JOBS") {
            ctx.push(("BUILD_JOBS", build_jobs(manifest, &ledger)?));
        }
        if uses_placeholder(&text, "RAY_REQUIREMENT") {
            ctx.push(("RAY_REQUIREMENT", ray_requirement(resolution, &ledger)?));
        }
    }
    let stanza = build_ledger_stanza(
        &ledger_build_args(&text),
        &ledger_dockerfile_name(template_path),
    );
    ctx.push(("BUILD_LEDGER_STANZA", stanza));
    let out = substitute(&text, &ctx)?;
    Ok(out)
}

// ── canonical (shared) render ──────────────────────────────────────────────────────────────────────

fn shared_template(topology: &str, kind: &str) -> Option<&'static str> {
    match (topology, kind) {
        ("single" | "multi", "dockerfile") => Some("Dockerfile.template"),
        ("single" | "multi", "source-build") => Some("Dockerfile.source-build.template"),
        ("single", "compose") => Some("docker-compose.single.template.yaml"),
        ("multi", "compose") => Some("docker-compose.multi.template.yaml"),
        _ => None,
    }
}

fn render_shared(
    skill_root: &Path,
    kind: &str,
    topology: &str,
    manifest: &V,
    resolved: &V,
    allow_unvalidated: bool,
) -> Result<String, Raised> {
    let Some(name) = shared_template(topology, kind) else {
        return value_error(format!(
            "unknown topology/artifact kind: {}/{}",
            py_repr_str(topology),
            py_repr_str(kind)
        ));
    };
    let path = skill_root.join("templates").join(name);
    if !path.is_file() {
        return Err(Raised {
            kind: ErrorKind::FileNotFound,
            message: format!("shared template missing: {}", path.display()),
        });
    }
    render(&path, manifest, resolved, allow_unvalidated)
}

// ── Flag gate · COPY context dirs ──────────────────────────────────────────────────────────────────

fn load_manifest(path: &Path) -> Result<Value, Raised> {
    let bytes = std::fs::read(path).map_err(|e| os_error("open", &e, path))?;
    match yaml::from_slice(&bytes) {
        Ok(mut v) => {
            if let Some(ws) = role_contract::space_ledger::workspace_of(path) {
                role_contract::space_ledger::overlay_common(&mut v, &ws).map_err(|message| Raised { kind: ErrorKind::Value, message })?;
            } else if v.get("model_source").and_then(Value::as_str) == Some("custom") {
                return Err(Raised { kind: ErrorKind::Value, message: "CUSTOM manifest must be under output/<topology> to resolve the common ledger".into() });
            }
            Ok(v)
        },
        Err(error) => Err(Raised {
            kind: ErrorKind::Yaml,
            message: error.to_string(),
        }),
    }
}

/// `_require_terraform_flag`: `Some(status)` ends the program, `None` lets the render go on.
fn require_terraform_flag(manifest_path: &Path) -> Result<Option<i32>, Raised> {
    if !manifest_path.is_file() {
        gate_cli::write_err("[render] FAIL: manifest 부재 — 테라포밍 미완(fail-closed).\n");
        return Ok(Some(4));
    }
    let fail_closed = |message: String| {
        gate_cli::write_err(&format!(
            "[render] FAIL: manifest readiness 판정 불가(fail-closed): {message}\n"
        ));
        Ok(Some(4))
    };
    let man = match load_manifest(manifest_path) {
        Ok(v) => manifest_or_empty(v),
        Err(e)
            if matches!(
                e.kind,
                ErrorKind::Io
                    | ErrorKind::FileNotFound
                    | ErrorKind::PermissionDenied
                    | ErrorKind::Value
            ) =>
        {
            return fail_closed(e.message)
        }
        Err(e) => return Err(e),
    };
    let topology = match man.as_object() {
        Some(fields) => fields.get("topology").unwrap_or(&Value::Null),
        None => return attr_error(&V::from_json(man)),
    };
    match evaluate_manifest_value(&man, topology) {
        Ok(ev) => {
            if ev.flag() {
                return Ok(None);
            }
            let reason = ev.reason_text();
            gate_cli::write_err(&format!(
                "[render] FAIL: manifest/Flag readiness 거부 — {reason}\n"
            ));
            let code = ev.exit_code();
            Ok(Some(if code == 0 { 4 } else { code }))
        }
        Err(GateFailure::Raised(r)) => {
            let kind = ErrorKind::from_class(r.class).unwrap_or(ErrorKind::External(r.class));
            match kind {
                ErrorKind::Value | ErrorKind::Io => fail_closed(r.message),
                _ => Err(Raised {
                    kind,
                    message: r.message,
                }),
            }
        }
        Err(GateFailure::Unsupported { boundary, detail }) => {
            fail_closed(format!("{boundary}: {detail}"))
        }
    }
}

/// `^\s*COPY\s+(?:--\S+\s+)*([A-Za-z0-9._-]+)/\s+\S` (re.M): the directory names COPY'd from the build context.
fn copy_context_dirs(rendered: &str) -> BTreeSet<String> {
    let c: Vec<char> = rendered.chars().collect();
    let ws = |mut i: usize| -> usize {
        while i < c.len() && c[i].is_whitespace() {
            i += 1;
        }
        i
    };
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-');
    // after the options: ident+ '/' \s+ \S
    fn try_at(c: &[char], q: usize, is_ident: &dyn Fn(char) -> bool) -> Option<(String, usize)> {
        // option first (greedy), then the directory form
        if c.get(q) == Some(&'-') && c.get(q + 1) == Some(&'-') {
            let mut j = q + 2;
            let s = j;
            while j < c.len() && !c[j].is_whitespace() {
                j += 1;
            }
            if j > s {
                let k0 = j;
                let mut k = k0;
                while k < c.len() && c[k].is_whitespace() {
                    k += 1;
                }
                if k > k0 {
                    if let Some(r) = try_at(c, k, is_ident) {
                        return Some(r);
                    }
                }
            }
        }
        let mut j = q;
        while j < c.len() && is_ident(c[j]) {
            j += 1;
        }
        if j > q && c.get(j) == Some(&'/') {
            let mut k = j + 1;
            let s = k;
            while k < c.len() && c[k].is_whitespace() {
                k += 1;
            }
            if k > s && k < c.len() && !c[k].is_whitespace() {
                return Some((c[q..j].iter().collect(), k + 1));
            }
        }
        None
    }
    let mut found = BTreeSet::new();
    let mut i = 0;
    while i < c.len() {
        if i == 0 || c[i - 1] == '\n' {
            let j = ws(i);
            if c[j..].starts_with(&['C', 'O', 'P', 'Y']) {
                let k0 = j + 4;
                let k = ws(k0);
                if k > k0 {
                    if let Some((dir, end)) = try_at(&c, k, &is_ident) {
                        found.insert(dir);
                        i = end;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    found
}

fn ensure_copy_context_dirs(rendered: &str, out_path: &Path) -> Result<(), Raised> {
    let abs: PathBuf = if out_path.is_absolute() {
        PathBuf::from(out_path)
    } else {
        std::env::current_dir().unwrap_or_default().join(out_path)
    };
    let base = abs.parent().map(Path::to_path_buf).unwrap_or_default();
    for d in copy_context_dirs(rendered) {
        let target = base.join(&d);
        if !target.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| os_error("makedirs", &e, &target))?;
            gate_cli::write_err(&format!("[render] 빌드 컨텍스트 디렉터리 생성 → {d}/ (COPY 대상 · 비추적 슬롯이라 clone 에 부재)\n"));
        }
        let keep = target.join(".gitkeep");
        if !keep.exists() {
            std::fs::write(&keep, b"").map_err(|e| os_error("open", &e, &keep))?;
            gate_cli::write_err(&format!("[render] 뼈대 선언 → {d}/.gitkeep\n"));
        }
    }
    Ok(())
}

fn non_empty(values: &Values, key: &str) -> Option<String> {
    gate_cli::text(values, key).filter(|s| !s.is_empty())
}

fn non_empty_path(values: &Values, key: &str) -> Option<PathBuf> {
    gate_cli::path(values, key).filter(|path| !path.as_os_str().is_empty())
}

/// `--canonical-kind` / `--template`: `None` when neither is given (the caller falls through to the self-test message).
pub fn run_render(
    values: &Values,
    scripts: &Path,
    manifest_path: &Path,
    allow_unvalidated: bool,
) -> Result<Option<i32>, Raised> {
    let kind = non_empty(values, "canonical_kind");
    let template = non_empty_path(values, "template");
    if kind.is_none() && template.is_none() {
        return Ok(None);
    }
    if let Some(status) = require_terraform_flag(manifest_path)? {
        return Ok(Some(status));
    }
    let skill_root = scripts
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| scripts.to_path_buf());
    let load_render_manifest = || -> Result<V, Raised> {
        let value = load_manifest(manifest_path)?;
        Ok(V::from_json(manifest_or_empty(value)))
    };
    let out = if let Some(kind) = kind {
        let topology = non_empty(values, "topology");
        let resolved_path = non_empty_path(values, "resolved");
        if topology.is_none() || template.is_some() || resolved_path.is_none() {
            gate_cli::write_err("[render] FAIL: --canonical-kind requires --topology and --resolved (this bump's resolved.json — the last verified record under assets/ is not a default) and forbids --template\n");
            return Ok(Some(2));
        }
        let resolved = load_json(&resolved_path.unwrap_or_default())?;
        render_shared(
            &skill_root,
            &kind,
            &topology.unwrap_or_default(),
            &load_render_manifest()?,
            &resolved,
            allow_unvalidated,
        )?
    } else {
        let manifest = load_render_manifest()?;
        let resolved = load_json(
            &non_empty_path(values, "resolved").unwrap_or_else(|| "resolved.json".into()),
        )?;
        let template = template.unwrap_or_default();
        render(&template, &manifest, &resolved, allow_unvalidated)?
    };
    match non_empty_path(values, "out") {
        Some(path) => {
            std::fs::write(&path, out.as_bytes()).map_err(|e| os_error("open", &e, &path))?;
            gate_cli::write_err(&format!(
                "[render] deterministic render → {} ({} bytes)\n",
                gate_cli::display_path(&path),
                out.chars().count()
            ));
            ensure_copy_context_dirs(&out, &path)?;
        }
        None => gate_cli::write_out(&out),
    }
    Ok(Some(0))
}

/// Whether `{{ KEY }}` occurs in the template.
fn uses_placeholder(text: &str, key: &str) -> bool {
    replace_key(text, key, "\u{0}") != text
}

fn host_fact(manifest: &V, key: &str) -> Result<u64, Raised> {
    let value = chain(manifest, &["host_safety", key])?;
    let number = match value {
        Some(V::Int(text)) => text.parse::<u64>().ok(),
        _ => None,
    };
    number.ok_or_else(|| Raised {
        kind: ErrorKind::Value,
        message: format!(
            "[render] FAIL: manifest host_safety.{key} 부재/비정수({}) — BUILD_JOBS 를 정할 수 없다. terraforming_node 초기화 갱신으로 채운다(기본값 없음 · fail-closed)",
            opt_repr(value)
        ),
    })
}

/// `BUILD_JOBS` from the manifest's host facts: `min(host_cpu_count, (host_ram_mib − mem_floor_mib) / compile_job_mib)`, at least 1.
pub fn build_jobs(manifest: &V, ledger: &SourceBuildLedger) -> Result<String, Raised> {
    let cpus = host_fact(manifest, "host_cpu_count")?;
    let ram = host_fact(manifest, "host_ram_mib")?;
    let floor = host_fact(manifest, "mem_floor_mib")?;
    if cpus == 0 || ram <= floor {
        return value_error(format!(
            "[render] FAIL: host_safety host_cpu_count={cpus} host_ram_mib={ram} mem_floor_mib={floor} — 컴파일에 쓸 메모리가 없다(fail-closed)"
        ));
    }
    let by_memory = (ram - floor) / ledger.compile_job_mib;
    Ok(by_memory.clamp(1, cpus).to_string())
}

/// `RAY_REQUIREMENT`: the target's own ray declaration (`resolved.requirements.declared_ray`, written by `regen_requirements.sh --resolved`),
/// else the ledger entry. A resolved without the `requirements` record has not been through regen: fail closed.
pub fn ray_requirement(resolved: &V, ledger: &SourceBuildLedger) -> Result<String, Raised> {
    let Some(record) = resolved.get("requirements").filter(|r| matches!(r, V::Dict(_))) else {
        return value_error(
            "[render] FAIL: resolved.requirements 부재 — regen_requirements.sh --resolved 를 먼저 실행해 대상의 ray 선언 여부를 기록하라(fail-closed)"
                .into(),
        );
    };
    let text = match record.get("declared_ray") {
        Some(V::Str(declared)) if !declared.trim().is_empty() => declared.clone(),
        Some(V::None) | None => ledger.ray.clone(),
        Some(other) => {
            return value_error(format!(
                "[render] FAIL: resolved.requirements.declared_ray={} 를 읽을 수 없다",
                other.py_repr()
            ))
        }
    };
    Ok(text.split_whitespace().collect())
}

#[cfg(test)]
mod derived_input_tests {
    use super::*;

    #[test]
    fn custom_manifest_uses_common_ledger_not_stale_inline_copy() {
        let dir = std::env::temp_dir().join(format!("evs-render-ledger-{}", std::process::id()));
        let sub = dir.join("output/single");
        std::fs::create_dir_all(&sub).unwrap();
        let file = sub.join("manifest.yaml");
        std::fs::write(&file, "model_source: custom\nregistered_external_spaces: {}\n").unwrap();
        std::fs::write(dir.join("output/registered_external_spaces.yaml"), "registered_external_spaces:\n  main:\n    - {path: /data/models, level: insert, purpose: model-root, source: user, reason: approved}\n").unwrap();
        let m = load_manifest(&file).unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(role_contract::space_ledger::model_mount_root(&m).unwrap().0, "/data/models");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn dict(items: Vec<(&str, V)>) -> V {
        V::Dict(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    fn host(cpu: Option<&str>, ram: &str, floor: &str) -> V {
        let mut facts = vec![
            ("host_ram_mib", V::Int(ram.into())),
            ("mem_floor_mib", V::Int(floor.into())),
        ];
        if let Some(cpu) = cpu {
            facts.push(("host_cpu_count", V::Int(cpu.into())));
        }
        dict(vec![("cpu_arch", V::Str("aarch64".into())), ("host_safety", dict(facts))])
    }

    #[test]
    fn the_tracked_ledger_reads_and_carries_the_validated_keys() {
        let ledger = source_build_ledger().unwrap_or_else(|e| panic!("{}", e.message));
        assert!(ledger.has("26.07-py3", "0.32.0") && !ledger.has("26.07-py3", "0.34.0"));
        assert!(ledger.ray.starts_with("ray"));
    }

    #[test]
    fn build_jobs_come_from_manifest_host_facts_and_fail_closed_without_them() {
        let ledger = source_build_ledger().unwrap_or_else(|e| panic!("{}", e.message));
        // GB10 main: (124608 − 10240) / compile_job_mib, capped by the CPU count
        let jobs: u64 = build_jobs(&host(Some("20"), "124608", "10240"), &ledger).unwrap_or_else(|e| panic!("{}", e.message)).parse().unwrap();
        assert_eq!(jobs, ((124_608 - 10_240) / ledger.compile_job_mib).min(20));
        assert_eq!(build_jobs(&host(Some("4"), "124608", "10240"), &ledger).unwrap_or_else(|e| panic!("{}", e.message)), "4");
        assert_eq!(build_jobs(&host(Some("20"), "12000", "10240"), &ledger).unwrap_or_else(|e| panic!("{}", e.message)), "1");
        assert!(build_jobs(&host(None, "124608", "10240"), &ledger).is_err());
        assert!(build_jobs(&host(Some("20"), "10240", "10240"), &ledger).is_err());
    }

    #[test]
    fn ray_comes_from_the_target_declaration_else_the_ledger_and_needs_the_regen_record() {
        let ledger = source_build_ledger().unwrap_or_else(|e| panic!("{}", e.message));
        let declared = dict(vec![("requirements", dict(vec![("declared_ray", V::Str("ray[cgraph] >= 2.50.0".into()))]))]);
        assert_eq!(ray_requirement(&declared, &ledger).unwrap_or_else(|e| panic!("{}", e.message)), "ray[cgraph]>=2.50.0");
        let silent = dict(vec![("requirements", dict(vec![("declared_ray", V::None)]))]);
        assert_eq!(ray_requirement(&silent, &ledger).unwrap_or_else(|e| panic!("{}", e.message)), ledger.ray);
        assert!(ray_requirement(&dict(vec![]), &ledger).is_err());
    }

    #[test]
    fn a_source_build_without_the_base_cuda_fails_closed_instead_of_tagging_src() {
        let resolved = dict(vec![
            ("vllm_version", V::Str("0.32.0".into())),
            ("ngc_base", dict(vec![("tag", V::Str("26.07-py3".into()))])),
            ("build_track", dict(vec![("decision", V::Str("source-build".into()))])),
            ("source_build", dict(vec![("torch_cuda_arch", V::Str("12.1a".into()))])),
        ]);
        let error = build_context(&host(Some("20"), "124608", "10240"), &resolved, false).unwrap_err();
        assert!(error.message.contains("cuda_version"), "{}", error.message);
    }
}
