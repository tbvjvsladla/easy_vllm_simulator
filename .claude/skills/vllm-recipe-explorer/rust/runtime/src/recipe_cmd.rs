//! The recipe command owner for estimate, generation, and simulation.
//! The terraforming flag is checked before config is read. The manifest supplies serving topology and hardware,
//! and the branch selects the output channel.
use crate::cli::Run;
use crate::cliparse::{parse as parse_arguments, Kind, Opt, Outcome, Spec, Value};
use crate::error::{Error, ErrorKind};
use crate::estimate_vram::{Candidate, EstimateBudget, EstimateLimits, EstimateModel};
use crate::feedback::{self, Clock};
use crate::model_cli::Streams;
use crate::model_config;
use crate::model_dyn::{json_mapping, json_truthy, Message};
use crate::model_files::{is_dir, is_file, join, read_bytes, read_model_json, ModelValue};
use crate::operation_record::{self, integer, Layout, Members, ObjectFields};
use crate::pyexpr::Res;
use crate::gmu_policy::MemoryModel;
use crate::rank_recipes::{auto_candidates_for, rank_candidates, render_ranking};
use crate::recipe_set::{self, Environment, Image, ServingModel};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::Value as JsonValue;
use agent_runtime_support::yaml;
use num_bigint::BigInt;
use std::borrow::Cow;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const DEFAULT_SAFETY_MARGIN: f64 = 0.90;

/// `_die(msg, code)`; code -1 marks an uncaught exception line (status 1, no `[recipe] 중단:` prefix).
pub struct Die {
    pub code: i32,
    pub text: String,
}

fn die(code: i32, text: &str) -> Die {
    Die {
        code,
        text: text.to_string(),
    }
}

fn die_py(code: i32, text: String) -> Die {
    Die { code, text }
}

fn raised(failure: Error) -> Die {
    Die {
        code: -1,
        text: failure.line(),
    }
}

pub type Step<T> = Result<T, Die>;

fn stop(mut streams: Streams, d: Die) -> Run {
    streams.eprint(&Message::new().lit("[recipe] 중단: ").text(&d.text).done());
    streams.finish(d.code)
}

fn git_out(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

/// Use the checkout discovered by Git, or the deployed skill's three-level layout.
fn repo_root(skill_root: &Path) -> PathBuf {
    if let Some(output) = git_out(skill_root, &["rev-parse", "--show-toplevel"]) {
        let top = output.strip_suffix(b"\n").unwrap_or(&output);
        if !top.is_empty() {
            return PathBuf::from(OsStr::from_bytes(top));
        }
    }
    let mut root = skill_root;
    for _ in 0..3 {
        root = root.parent().unwrap_or(root);
    }
    root.to_path_buf()
}

fn topology_of(root: &Path) -> &'static str {
    if git_out(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .is_some_and(|head| head.trim_ascii() == b"multi-node")
    {
        "multi"
    } else {
        "single"
    }
}

/// The serving topology the triplet is generated for: the manifest's `topology`, its single authority (plan_26111708 B L10 —
/// the generator used to write `single` unconditionally). The git branch only chooses the `output/<t>/` channel the manifest
/// is read from ([`topology_of`]); it never decides the value. A `single…`/`multi…` text maps to `single`/`multi` (the prefix
/// rule `resolve_tp` already applies); anything else is status 5 — there is no silent single.
fn manifest_topology(root: &Path) -> Step<&'static str> {
    let (man, path) = read_manifest(root)?;
    let raw = &man["topology"];
    match raw.as_str() {
        Some(text) if text.starts_with("single") => Ok("single"),
        Some(text) if text.starts_with("multi") => Ok("multi"),
        _ => Err(die_py(
            5,
            Message::new()
                .lit("manifest(")
                .path(&path)
                .lit(") 의 topology=")
                .field(ModelValue::Native(raw))
                .lit(" 는 single/multi 가 아니다 — 트리플렛의 모양(포트·분산 키)을 정할 권위가 없다. terraforming_node 로 manifest 를 고쳐라(브랜치로 추론하지 않는다 · plan_26111708 B L10).")
                .done(),
        )),
    }
}

/// The serving knobs a multi triplet needs that a ranked or trial candidate does not carry (plan_26111708 B L10):
/// `tensor_parallel_size` = the manifest-derived TP (`resolve_tp`: nodes × gpus_per_node, the explorer's TP authority) and
/// `distributed_executor_backend: ray` — the multi master starts a Ray head and `serve_runner.sh` refuses a yaml without
/// `distributed-executor-backend` (upstream-version-watch `assets/configs/serve_runner.sh` §멀티 전용 필수 노브 게이트: without
/// it vLLM goes multiprocessing and dies on `World size > available GPUs`). A backend the candidate already names is kept (a
/// person's choice); a different candidate TP is replaced and reported. TP < 2 under a multi manifest is status 5.
fn apply_multi_knobs(
    recipe: &mut agent_runtime_support::serde_json::Map<String, JsonValue>,
    tp: i64,
) -> Step<Vec<String>> {
    let note = multi_tp_note(
        ModelValue::Native(
            recipe
                .get("tensor_parallel_size")
                .unwrap_or(&JsonValue::Null),
        ),
        tp,
    )?;
    recipe.insert("tensor_parallel_size".into(), JsonValue::from(tp));
    if !recipe
        .get("distributed_executor_backend")
        .is_some_and(json_truthy)
    {
        recipe.insert(
            "distributed_executor_backend".into(),
            JsonValue::from("ray"),
        );
    }
    Ok(note.into_iter().collect())
}

fn multi_tp_note(given: ModelValue<'_>, tp: i64) -> Step<Option<String>> {
    if tp < 2 {
        return Err(die(
            5,
            &format!("manifest topology=multi 인데 해소 TP={} < 2 — 분산 트리플렛을 만들 수 없다(manifest nodes·gpus_per_node 를 확인 · plan_26111708 B L10).", tp),
        ));
    }
    if given.is_truthy() && given.int().ok() != Some(BigInt::from(tp)) {
        return Ok(Some(
            Message::new()
                .lit("[recipe] ⚠ 후보 tensor_parallel_size=")
                .field(given)
                .lit(&format!(" → manifest 해소 TP={} 로 바꾼다(TP 의 권위는 manifest · plan_26111708 B L10).", tp))
                .done(),
        ));
    }
    Ok(None)
}

fn yaml_failure(error: yaml::YamlError) -> Error {
    Error::new(ErrorKind::Yaml, error.to_string())
}

fn load_yaml(bytes: &[u8]) -> Res<JsonValue> {
    yaml::from_slice(bytes).map_err(yaml_failure)
}

fn empty_object() -> JsonValue {
    JsonValue::Object(Default::default())
}

// The KV portability predicate also consumes the Phase 1 guard's source expression.
fn get<'a>(value: &'a JsonValue, key: &str) -> Res<ModelValue<'a>> {
    ModelValue::Native(value).get(key)
}

/// `_read_manifest(repo_root)`: `(manifest, path)`; an absent file gives an empty mapping, an unparseable one status 5.
fn read_manifest(root: &Path) -> Step<(JsonValue, PathBuf)> {
    let path = root
        .join("output")
        .join(topology_of(root))
        .join("manifest.yaml");
    if !is_file(&path) {
        return Ok((empty_object(), path));
    }
    let loaded = read_bytes(&path).and_then(|bytes| load_yaml(&bytes));
    match loaded {
        Ok(JsonValue::Null) => Ok((empty_object(), path)),
        Ok(value) => Ok((value, path)),
        Err(failure) => Err(die_py(
            5,
            Message::new()
                .lit("manifest 파싱 실패(")
                .path(&path)
                .lit("): ")
                .lit(failure.class())
                .lit(": ")
                .text(&failure.message())
                .lit(" — 손상된 HW 사실은 부재가 아니다. 파일을 고치거나 terraforming_node 로 재생성하세요.")
                .done(),
        )),
    }
}

fn manifest_gpus(man: &JsonValue, path: &Path) -> Step<i64> {
    let raw = &man["gpus_per_node"];
    let gpus = ModelValue::Native(raw)
        .int()
        .ok()
        .and_then(|n| i64::try_from(n).ok());
    match gpus {
        Some(n) if n >= 1 => Ok(n),
        _ => Err(die_py(
            5,
            Message::new()
                .lit("manifest(")
                .path(path)
                .lit(") 의 gpus_per_node 가 없거나 유효하지 않다(")
                .field(ModelValue::Native(raw))
                .lit(") — TP 는 HW 사실이지 기본값이 아니다. terraforming_node 스캔으로 채우세요(fail-loud · 침묵 폴백 ✗ · audit_26090515 B4).")
                .done(),
        )),
    }
}

fn node_count(man: &JsonValue) -> i64 {
    man["nodes"]
        .as_array()
        .map_or(0, |nodes| nodes.len() as i64)
}

/// `_require_terraform_flag(repo_root)`.
fn require_terraform_flag(root: &Path) -> Step<()> {
    let (man, path) = read_manifest(root)?;
    if man.as_object().is_none_or(|fields| fields.is_empty()) {
        return Err(die_py(
            4,
            Message::new()
                .lit("manifest 부재(")
                .path(&path)
                .lit(") — 테라포밍 미완(fail-closed). HW 사실 없이 deliverable 생성 ✗.")
                .done(),
        ));
    }
    let terra = &man["terraforming"];
    if terra["complete"].as_bool() != Some(true) || terra["branch_verified"].as_bool() != Some(true)
    {
        return Err(die(
            4,
            "테라포밍 완수 Flag 미발급(terraforming.complete/branch_verified != true) — info-only.",
        ));
    }
    if man["self_role"].as_str() == Some("sub") {
        if terra["issued_by"].as_str() != Some("sub") {
            return Err(die(
                4,
                "self_role=sub 이지만 terraforming.issued_by != 'sub' — 서브가 자기 조립·발급한 manifest가 아니다(fail-closed).",
            ));
        }
        if terra["confirmed_by"].as_str() != Some("main") {
            return Err(die(
                4,
                "self_role=sub 이지만 terraforming.confirmed_by != 'main' — 메인 감독 대조 확인이 없다(fail-closed · info-only).",
            ));
        }
        if !json_truthy(&terra["confirmed_at"]) {
            return Err(die(
                4,
                "self_role=sub 이지만 terraforming.confirmed_at 누락 — 메인 확인 시각이 없다(fail-closed).",
            ));
        }
    }
    let missing: Vec<&str> = ["topology", "gpus_per_node"]
        .into_iter()
        .filter(|key| !json_truthy(&man[*key]))
        .collect();
    if !missing.is_empty() {
        return Err(die(
            5,
            &format!(
                "필수 HW필드 누락({}) — terraforming_node 스캔 완수 먼저(info-only).",
                missing.join(", ")
            ),
        ));
    }
    manifest_gpus(&man, &path)?;
    let source = &man["model_source"];
    if !matches!(source.as_str(), Some("managed" | "ephemeral" | "custom")) {
        return Err(die_py(
            5,
            Message::new()
                .lit("model_source 미설정/오류(")
                .field(ModelValue::Native(source))
                .lit(") — terraforming_node 에서 획득모드 지정 먼저(info-only).")
                .done(),
        ));
    }
    Ok(())
}

/// `resolve_tp(cfg, repo_root)`.
fn resolve_tp(cfg: &JsonValue, root: &Path) -> Step<i64> {
    let explicit = &cfg["tensor_parallel_size"];
    if !explicit.is_null() {
        return ModelValue::Native(explicit)
            .int()
            .map_err(raised)
            .and_then(|n| {
                i64::try_from(n).map_err(|_| die(1, "config.tensor_parallel_size 범위 초과"))
            });
    }
    let (man, path) = read_manifest(root)?;
    let gpus = manifest_gpus(&man, &path)?;
    let topo = &man["topology"];
    let mtopo = if json_truthy(topo) {
        topo.as_str().unwrap_or_default()
    } else {
        topology_of(root)
    };
    if mtopo.starts_with("single") {
        return Ok(gpus);
    }
    let nodes = node_count(&man);
    Ok(if nodes > 0 { nodes * gpus } else { 1 })
}

/// `_guard_tp(tp, repo_root)`.
fn guard_tp(tp: i64, root: &Path) -> Step<()> {
    let (man, path) = read_manifest(root)?;
    let gpus = manifest_gpus(&man, &path)?;
    let nodes = node_count(&man);
    let total = if man["topology"]
        .as_str()
        .is_some_and(|text| text.starts_with("single"))
        || nodes == 0
    {
        gpus
    } else {
        nodes * gpus
    };
    if tp > total {
        return Err(die(
            6,
            &format!(
                "tp={} 가 가용 GPU 합 {} 초과(GPU 초과) — config.tensor_parallel_size 또는 manifest(gpus_per_node·nodes) 확인.",
                tp, total
            ),
        ));
    }
    Ok(())
}

/// `_guard_kv_heads(parsed, tp)`.
fn guard_kv_heads(kvh: ModelValue<'_>, tp: i64) -> Step<()> {
    let Ok(kvh_i) = kvh.int() else { return Ok(()) };
    let tp_i = BigInt::from(tp);
    let zero = BigInt::from(0);
    if kvh_i == zero || tp_i == zero {
        return Ok(());
    }
    let divisible = if kvh_i >= tp_i {
        &kvh_i % &tp_i == zero
    } else {
        &tp_i % &kvh_i == zero
    };
    if !divisible {
        return Err(die_py(
            6,
            Message::new()
                .lit("num_key_value_heads=")
                .field(kvh)
                .lit(&format!(
                    " 가 tp={} 와 상호 분배 불가(양방향 나눗셈 모두 비정수) — tp 조정 필요.",
                    tp
                ))
                .done(),
        ));
    }
    Ok(())
}

/// `load_config(config_path)`.
fn load_config(path: &Path) -> Step<JsonValue> {
    if !is_file(path) {
        return Err(die_py(
            1,
            Message::new().lit("config 파일 없음: ").path(path).done(),
        ));
    }
    let loaded = read_bytes(path).and_then(|bytes| load_yaml(&bytes));
    match loaded {
        Ok(JsonValue::Null) => Ok(empty_object()),
        Ok(value @ JsonValue::Object(_)) => Ok(value),
        Ok(_) => Err(die_py(
            1,
            Message::new()
                .lit("config 형식 오류(매핑 아님): ")
                .path(path)
                .done(),
        )),
        Err(failure) => Err(raised(failure)),
    }
}

fn estimate_spec() -> Spec {
    let opt = |flags: &'static [&'static str],
               dest: &'static str,
               kind: Kind,
               help: Option<&'static str>,
               required: bool,
               group: Option<usize>| Opt {
        flags,
        dest,
        kind,
        help,
        required,
        group,
    };
    Spec {
        prog: "recipe.sh estimate",
        description: "",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help, None, false, None),
            opt(
                &["--config"],
                "config",
                Kind::Text,
                Some("입력 config.yaml 경로. **필수다 — 루트 기본값은 2026-09-06 에 제거했다**."),
                true,
                None,
            ),
            opt(
                &["--auto"],
                "auto",
                Kind::Flag,
                Some("결정론 기본 그리드 후보 사용"),
                false,
                Some(0),
            ),
            opt(
                &["--candidates"],
                "candidates",
                Kind::Text,
                Some("LLM 생성 후보 JSON(list) 경로"),
                false,
                Some(0),
            ),
        ],
        group_required: true,
        positional: None,
    }
}

fn model_path(cfg: &JsonValue) -> Step<&JsonValue> {
    let path = &cfg["target_model"]["path"];
    if !json_truthy(path) {
        return Err(die(1, "config.target_model.path 누락"));
    }
    Ok(path)
}

/// The host NAS model root: config `nas_host_root` > env `NAS_MODEL_PATH` > manifest `nas_model_path` (the node fact). None of
/// them = null, and a container model path then fails closed (plan_26120817 D12: the old `/mnt/models` default named a path
/// this node does not have).
fn nas_root<'a>(cfg: &'a JsonValue, manifest: &'a JsonValue) -> Cow<'a, JsonValue> {
    let configured = &cfg["nas_host_root"];
    if json_truthy(configured) {
        return Cow::Borrowed(configured);
    }
    if let Ok(path) = std::env::var("NAS_MODEL_PATH") {
        if !path.is_empty() {
            return Cow::Owned(JsonValue::String(path));
        }
    }
    let declared = &manifest["nas_model_path"];
    if json_truthy(declared) {
        Cow::Borrowed(declared)
    } else {
        // Unset: only a container model path needs it, and `parse_serving_model` stops there (a host path does not).
        Cow::Owned(JsonValue::Null)
    }
}

const NAS_ROOT_UNSET: &str = "NAS 모델 루트를 정할 수 없다 — 컨테이너 모델 경로인데 config.nas_host_root · env NAS_MODEL_PATH · manifest nas_model_path 모두 없다. terraforming_node 로 manifest nas_model_path 를 채워라(기본값 없음 · fail-closed · plan_26120817 D12).";

fn parse_serving_model(
    model_path: &JsonValue,
    nas_root: &JsonValue,
    container_root: &JsonValue,
) -> Step<(PathBuf, model_config::ParsedModel)> {
    if nas_root.is_null() {
        let container = container_root.as_str().unwrap_or_default().trim_end_matches('/');
        let path = model_path.as_str().unwrap_or_default();
        if !container.is_empty() && (path == container || path.starts_with(&format!("{container}/"))) {
            return Err(die(5, NAS_ROOT_UNSET));
        }
    }
    match model_config::parse_for_serving(
        ModelValue::Native(model_path),
        ModelValue::Native(nas_root),
        ModelValue::Native(container_root),
    ) {
        Ok(parsed) => Ok(parsed),
        Err(failure) if failure.kind() == ErrorKind::FileNotFound => {
            Err(die_py(1, failure.message().into_owned()))
        }
        Err(failure) if failure.kind() == ErrorKind::Value => Err(die_py(
            1,
            Message::new()
                .lit("모델 config 해소 실패: ")
                .text(&failure.message())
                .done(),
        )),
        Err(failure) => Err(raised(failure)),
    }
}

fn config_number(cfg: &JsonValue, key: &str, default: f64) -> Step<f64> {
    cfg.get(key).map_or(Ok(default), |value| {
        ModelValue::Native(value).float().map_err(raised)
    })
}

fn config_integer(cfg: &JsonValue, key: &str, default: i64) -> Res<BigInt> {
    cfg.get(key).map_or_else(
        || Ok(BigInt::from(default)),
        |value| ModelValue::Native(value).int(),
    )
}

fn validate_serving(serving: &JsonValue) -> Step<(String, BigInt, String)> {
    let name = &serving["config_name"];
    let port = &serving["port"];
    let served = &serving["served_model_name"];
    if !json_truthy(name) {
        return Err(die(1, "config.serving.config_name 누락"));
    }
    let name_text = name.as_str().filter(|name| compose_name_ok(name)).ok_or_else(|| {
        die_py(1, Message::new()
            .lit("config.serving.config_name '")
            .field(ModelValue::Native(name))
            .lit(&format!("' 은 docker compose 프로젝트명 규칙 위반 ({} · 점/대문자/공백 불가). 모델명의 점을 빼라(예: glm-4.7 → glm-47). 지금 막지 않으면 3종 세트는 생성되고 compose up 에서만 터진다.", COMPOSE_NAME_RULE))
            .done())
    })?;
    if port.is_null() {
        return Err(die(1, "config.serving.port 누락"));
    }
    if !json_truthy(served) {
        return Err(die(1, "config.serving.served_model_name 누락"));
    }
    let port = ModelValue::Native(port).int().map_err(raised)?;
    Ok((
        name_text.to_string(),
        port,
        ModelValue::Native(served).display_text(),
    ))
}

/// `os.makedirs(dir, exist_ok=True)` then write `text` to `path` (UTF-8).
fn write_text(dir: &Path, path: &Path, text: &str) -> Res<()> {
    use crate::model_files::os_failure;
    if !is_dir(dir) {
        std::fs::create_dir_all(dir).map_err(|e| os_failure(&e, Some(dir)))?;
    }
    std::fs::write(path, text.as_bytes()).map_err(|e| os_failure(&e, Some(path)))
}

/// `cmd_estimate(args)`, after the Flag gate.
#[expect(
    clippy::unnecessary_map_or,
    reason = "the KV portability predicate reads the exact Phase-1 guard"
)]
fn cmd_estimate(
    streams: &mut Streams,
    config_path: &Path,
    candidates_path: Option<&Path>,
    auto: bool,
    root: &Path,
    feedback_dir: &Path,
) -> Step<()> {
    let cfg = load_config(config_path)?;
    if get(&cfg, "target_gpu").map_or(false, |v| v.is_truthy()) {
        return Err(die(
            7,
            "config.target_gpu 정의됨 — Phase-1(estimate)은 gmu-only 라 절대 KV 클램프를 emit 하지 않는다(헌법 §KV 절대클램프 따름정리 · plan_26070809_47_07 §2). `recipe.sh simulate --config <config> --candidate <lockset.json>` 로 Phase-2 측정경로를 사용하세요(타겟 예산은 config.target_gpu 가 그대로 소비됨).",
        ));
    }
    let model_path = model_path(&cfg)?;
    let (man, _) = read_manifest(root)?;
    let nas_root = nas_root(&cfg, &man);
    let budget_raw = &cfg["vram_budget_gb"];
    if budget_raw.is_null() {
        return Err(die(1, "config.vram_budget_gb 누락"));
    }
    let budget_gib = ModelValue::Native(budget_raw).float().map_err(raised)?;
    let margin = config_number(&cfg, "safety_margin", DEFAULT_SAFETY_MARGIN)?;
    let default_container_root = JsonValue::from("/app/models");
    let container_root = cfg
        .get("nas_container_root")
        .unwrap_or(&default_container_root);

    let tp = resolve_tp(&cfg, root)?;
    guard_tp(tp, root)?;

    let (container_path, parsed) = parse_serving_model(model_path, &nas_root, container_root)?;
    guard_kv_heads(parsed.num_key_value_heads.value(), tp)?;
    // KV bytes: a declared config value (human) wins; otherwise the checkpoint kv_cache_scheme, else the tracked substitute.
    let (kv_dtype_bytes, kv_dtype_bytes_source) = match cfg.get("kv_cache_dtype_bytes") {
        Some(value) => (
            ModelValue::Native(value).int().map_err(raised)?,
            "declared(config kv_cache_dtype_bytes)".to_owned(),
        ),
        None => {
            let derived = crate::dtype_bytes::kv_cache_bytes(None, parsed.kv_scheme_bits)
                .map_err(|message| die(5, &message))?;
            (BigInt::from(derived.bytes), derived.source)
        }
    };
    // The gmu rule needs the node memory model (plan_26120817 D6 · D6'' fail-closed).
    let memory = MemoryModel::from_manifest(&man).map_err(|message| die(5, &message))?;

    let limits = EstimateLimits {
        tp: BigInt::from(tp),
        budget_gib,
        margin,
        kv_dtype_bytes,
    };
    let budget = EstimateBudget::Configured(&limits);
    let model = EstimateModel::Parsed(&parsed);
    let result = if let Some(path) = candidates_path {
        if !is_file(path) {
            return Err(die_py(
                1,
                Message::new()
                    .lit("--candidates 파일 없음: ")
                    .path(path)
                    .done(),
            ));
        }
        let document = read_model_json(path).map_err(raised)?;
        let Some(supplied) = document.value().array() else {
            return Err(die(1, "--candidates JSON 은 후보 리스트여야 함"));
        };
        let inputs = supplied
            .enumerate()
            .map(|(index, value)| Candidate::from_rank_input(value, Some(index)));
        rank_candidates(model, inputs, budget)
    } else if auto {
        let generated = auto_candidates_for(model, memory).map_err(raised)?;
        rank_candidates(model, generated.into_iter().map(Ok), budget)
    } else {
        return Err(die(
            1,
            "후보 소스 미지정: --auto 또는 --candidates <file> 중 하나 필요",
        ));
    }
    .map_err(raised)?;
    let report = render_ranking(&result, model, &limits).map_err(raised)?;
    streams.print(&report);

    let mut snapshot = Members::new();
    snapshot.set(
        "model_id",
        crate::operation_record::string(&parsed.model_id),
    );
    snapshot.set(
        "model_path_container",
        crate::operation_record::path_value(&container_path),
    );
    snapshot.set("tp", integer(limits.tp));
    snapshot.set("vram_budget_gb", Record::Float(limits.budget_gib));
    snapshot.set("safety_margin", Record::Float(limits.margin));
    snapshot.set("kv_cache_dtype_bytes", integer(limits.kv_dtype_bytes));
    snapshot.set(
        "kv_cache_dtype_bytes_source",
        crate::operation_record::string(&kv_dtype_bytes_source),
    );
    snapshot.set("gpu_memory_model", crate::operation_record::string(memory.name()));
    snapshot.set("result", Record::Object(result.to_record()));
    let text = operation_record::render(&Record::Object(snapshot), false, Layout::Pretty(2))
        .map_err(|e| die(-1, &format!("{}: json dump 실패", e.class())))?;
    let last_ranking = join(feedback_dir, ".last_ranking.json");
    write_text(feedback_dir, &last_ranking, &text).map_err(raised)?;
    let mut note = String::from("\n[recipe] 랭킹 저장: ");
    note.push_str(&crate::model_files::os_display(last_ranking.as_os_str()));
    streams.eprint(&note);
    let mut hint = String::from("[recipe] generate 로 선택: bash .claude/skills/vllm-recipe-explorer/scripts/recipe.sh generate --config ");
    hint.push_str(&crate::model_files::os_display(config_path.as_os_str()));
    hint.push_str(" --recipe-id <rN>");
    streams.eprint(&hint);
    streams.eprint(&String::from("[recipe] ⚠ Phase-1(estimate→generate)은 max-num-seqs·절대 KV 클램프(kv-cache-memory-bytes)를 emit하지 않는다(공식 per-token이 sliding-window/GQA에서 부정확 — 결함#4). max-num-seqs 는 simulate(Phase-2)가 min(declared_axes.concurrency_requirement, KV_fit@typical_request_tokens) 로 엔진 보고 kv_cache_tokens 에서 산정한다(references/kv-clamp.md §3 · plan_26091407 §4.2)."));
    Ok(())
}

use agent_runtime_support::compose_name::{compose_name_ok, COMPOSE_NAME_RULE};

fn generate_spec() -> Spec {
    let opt = |flags: &'static [&'static str],
               dest: &'static str,
               kind: Kind,
               help: Option<&'static str>,
               required: bool| Opt {
        flags,
        dest,
        kind,
        help,
        required,
        group: None,
    };
    const CONFIG_HELP: &str = "입력 config.yaml 경로. **필수다 — 루트 기본값은 2026-09-06 에 제거했다**(plan_26090616): 기본값이 `config.yaml` 이었기 때문에 캠페인이 셀마다 만든 변형이 저장소 루트에 쌓였고 21개가 공개 원격까지 추적 누출됐다. 자리는 `campaign_init.sh --derive config --cell <cell-id>` 로 파생하라.";
    Spec {
        prog: "recipe.sh generate",
        description: "",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help, None, false),
            opt(&["--config"], "config", Kind::Text, Some(CONFIG_HELP), true),
            opt(&["--recipe-id"], "recipe_id", Kind::Utf8, Some("선택 레시피 id(예: r3)"), true),
            opt(&["--force"], "force", Kind::Flag, Some("기존 파일 덮어쓰기 허용"), false),
            opt(
                &["--image"],
                "image",
                Kind::Utf8,
                Some("컨테이너 이미지 태그 → env 의 IMAGE_TAG. 생략하면 env 에 미지정 표시가 박히고 경고가 나간다(compose 는 비면 낡은 기본값으로 조용히 폴백한다 — D8)."),
                false,
            ),
        ],
        group_required: false,
        positional: None,
    }
}

// ── simulate: GPU roles (`_memory_model` · `_lookup_gpu_spec` · `resolve_target_gpu_budget` · `_target_tp` ·
//    `_resolve_device_total_gib` · `_host_target_gpu` · `_gpu_roles`) ───────────────────────────────────────────────────

/// Tolerance of the host-flow `vram_budget_gb` ↔ node per-card VRAM agreement (`_HOST_BUDGET_MATCH_TOLERANCE`).
const HOST_BUDGET_MATCH_TOLERANCE: f64 = 0.05;

/// `str(man.get(key) or "").strip().strip('"')`.
fn stripped_field(man: &JsonValue, key: &str) -> String {
    man[key]
        .as_str()
        .unwrap_or_default()
        .trim()
        .trim_matches('"')
        .to_owned()
}

/// `SystemExit(message)`: the message on stderr, status 1 (a `-1` Die prints its text bare).
fn system_exit(text: &str) -> Die {
    Die {
        code: -1,
        text: text.to_string(),
    }
}

/// `_lookup_gpu_spec(gpu_model)`: per-card VRAM (GiB) and the unified-memory mark from the `### … <gpu_model> …` header of
/// references.md §4 (`None, None` when the file or the section is absent).
pub fn lookup_gpu_spec(gpu_model: &str, root: &Path) -> (Option<f64>, Option<bool>) {
    let key = gpu_model.trim().to_lowercase();
    let path = root.join(".claude/skills/wiki-desk/reference/references.md");
    if gpu_model.is_empty() {
        return (None, None);
    }
    let Ok(bytes) = std::fs::read(&path) else {
        return (None, None);
    };
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let lines: Vec<&str> = text.split('\n').collect();
    let is_header = |l: &str| {
        let rest = l.strip_prefix("###");
        rest.is_some_and(|r| r.chars().next().is_some_and(char::is_whitespace))
    };
    let Some(at) = lines
        .iter()
        .position(|l| is_header(l) && l.to_lowercase().contains(&key))
    else {
        return (None, None);
    };
    let is_unified = lines[at].contains("통합메모리");
    let is_heading = |l: &str| {
        let hashes = l.chars().take_while(|c| *c == '#').count();
        (1..=3).contains(&hashes) && l.chars().nth(hashes).is_some_and(char::is_whitespace)
    };
    let end = lines[at + 1..]
        .iter()
        .position(|l| is_heading(l))
        .map_or(lines.len(), |p| at + 1 + p);
    let section = lines[at + 1..end].join("\n");
    let mut per_card = None;
    let mut from = 0;
    while let Some(p) = section[from..].find("per-card VRAM") {
        let mut rest = section[from + p + "per-card VRAM".len()..].trim_start();
        if let Some(r) = rest.strip_prefix("(GiB)") {
            rest = r.trim_start();
            if let Some(r) = rest.strip_prefix(':') {
                let r = r.trim_start();
                let digits: String = r
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                if !digits.is_empty() {
                    per_card = digits.parse::<f64>().ok();
                    break;
                }
            }
        }
        from += p + "per-card VRAM".len();
    }
    (per_card, Some(is_unified))
}

/// `_memory_model(man)`: the manifest `gpu_memory_model` and its source sentence. Absent or unknown fails closed with the
/// initialization-defect message (plan_26120817 D6''): it is no longer guessed from `references.md` or `/proc/meminfo`.
fn memory_model(man: &JsonValue) -> Step<(MemoryModel, String)> {
    MemoryModel::from_manifest(man)
        .map(|model| (model, "manifest.gpu_memory_model".to_string()))
        .map_err(|message| system_exit(&message))
}

/// `resolve_target_gpu_budget`: `(per_card_vram_gib, deploy_gmu, gpu_model)`; the unified-memory hard clamp warns on stderr.
pub fn resolve_target_gpu_budget(
    streams: &mut Streams,
    gpu_model: &str,
    target_gmu: f64,
    per_card: Option<f64>,
    root: &Path,
) -> Step<(f64, f64, String)> {
    target_gpu_budget(
        streams,
        ModelValue::Native(&JsonValue::from(gpu_model)),
        ModelValue::Native(&JsonValue::from(target_gmu)),
        ModelValue::Native(&per_card.map_or(JsonValue::Null, JsonValue::from)),
        root,
    )
}

fn target_gpu_budget(
    streams: &mut Streams,
    gpu_model: ModelValue<'_>,
    target_gmu: ModelValue<'_>,
    per_card: ModelValue<'_>,
    root: &Path,
) -> Step<(f64, f64, String)> {
    if !gpu_model.is_truthy() {
        return Err(die(1, "config.target_gpu.gpu_model 누락(타겟 GPU 이식 경로엔 필수 — plan_26070809_47_07 §4.1)"));
    }
    if target_gmu.is_null() {
        return Err(die(
            5,
            "config.target_gpu.target_gmu 누락 — 배포 gmu(safe_gmu)의 정본이며 기본값을 두지 않는다(2026-09-14 · plan_26091407 §4.3). 타겟에서 돌 gpu-memory-utilization 을 선언하라(통합메모리 타겟은 ≤ 0.90). 예산 검증 게이트 승수는 별개 칸 config.safety_margin 이다.",
        ));
    }
    let gmu = target_gmu.float().map_err(raised)?;
    let name = gpu_model
        .text()
        .and_then(|text| text.as_str())
        .unwrap_or_default()
        .to_owned();
    let (looked_up, unified) = lookup_gpu_spec(&name, root);
    let per_card_gib = if per_card.is_null() {
        looked_up.ok_or_else(|| die_py(
            1,
            Message::new()
                .lit("target_gpu.gpu_model=")
                .field(gpu_model)
                .lit(" 의 per-card VRAM 을 references.md §4 에서 찾지 못함 — config.target_gpu.per_card_vram_gib 를 명시하세요(quick-win 우회, plan_26070809_47_07 §6).")
                .done(),
        ))?
    } else {
        per_card.float().map_err(raised)?
    };
    Ok((
        per_card_gib,
        clamp_target_gmu(streams, &name, gmu, unified),
        name,
    ))
}

fn clamp_target_gmu(streams: &mut Streams, name: &str, gmu: f64, unified: Option<bool>) -> f64 {
    if unified != Some(true) {
        return gmu;
    }
    let (used, clamped) = crate::gmu_policy::clamp_unified(gmu);
    if clamped {
        streams.eprint(&format!(
            "[recipe] 경고: 통합메모리 타겟(gpu_model={})은 target_gmu ≤ {:.2} 하드클램프 — {:.2} → {:.2} 하향(HITL 재확인 요망 · {}).",
            name,
            crate::gmu_policy::UNIFIED_GMU,
            gmu,
            used,
            crate::gmu_policy::UNIFIED_GMU_SOURCE
        ));
    }
    used
}

/// `_target_tp`: `target_gpu.cards_per_node × node_count` (node_count 1 on a single topology).
fn target_tp(cfg: &JsonValue, root: &Path) -> Step<i64> {
    let target = &cfg["target_gpu"];
    let cards = if json_truthy(target) {
        json_mapping(target).map_err(raised)?;
        config_integer(target, "cards_per_node", 1).map_err(raised)?
    } else {
        BigInt::from(1)
    };
    let cards = i64::try_from(cards).map_err(|_| die(1, "cards_per_node 범위 초과"))?;
    let (man, _) = read_manifest(root)?;
    if man["topology"]
        .as_str()
        .is_some_and(|text| text.starts_with("single"))
    {
        return Ok(cards);
    }
    Ok(cards * node_count(&man).max(1))
}

/// `_resolve_device_total_gib(cfg)`: device memory total (GiB) and its source; never a hardware constant.
fn resolve_device_total_gib(cfg: &JsonValue, root: &Path) -> Step<(f64, String)> {
    let declared = &cfg["test_device_total_gib"];
    if json_truthy(declared) {
        return Ok((
            ModelValue::Native(declared).float().map_err(raised)?,
            "declared(config test_device_total_gib)".to_string(),
        ));
    }
    let (man, _) = read_manifest(root)?;
    let (mm, mm_src) = memory_model(&man)?;
    let mm = Some(mm.name());
    if mm == Some("discrete") {
        let vram = &man["gpu_vram_mib"];
        if json_truthy(vram) {
            return Ok((
                ModelValue::Native(vram).float().map_err(raised)? / 1024.0,
                format!("measured(manifest gpu_vram_mib · discrete ← {})", mm_src),
            ));
        }
        if let (Some(v), _) = lookup_gpu_spec(&stripped_field(&man, "gpu_model"), root) {
            return Ok((
                v,
                format!("references.md §4 per-card VRAM(discrete ← {})", mm_src),
            ));
        }
        return Err(system_exit(&format!(
            "[recipe] FAIL: discrete GPU({})인데 manifest 에 gpu_vram_mib 가 없다 — 호스트 RAM 을 VRAM 으로 쓰지 않는다.\n  → terraforming_node 재스캔으로 채우거나 config 에 `test_device_total_gib` 를 선언하라.",
            mm_src
        )));
    }
    if mm != Some("unified") {
        return Err(system_exit(&format!(
            "[recipe] FAIL: 디바이스 메모리 total 을 알 수 없다 — 메모리 모델 {}.\n  → config 에 `test_device_total_gib: <실측 GiB>` 를 선언하거나 terraforming_node 재스캔으로 manifest gpu_memory_model 을 채워라(통합메모리일 때만 /proc/meminfo 를 쓴다).",
            mm_src
        )));
    }
    if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
        for line in meminfo.lines() {
            if line.starts_with("MemTotal:") {
                if let Some(kib) = line
                    .split_whitespace()
                    .nth(1)
                    .and_then(|v| v.parse::<i64>().ok())
                {
                    return Ok((
                        kib as f64 / (1024.0 * 1024.0),
                        format!("measured(/proc/meminfo MemTotal · 통합메모리 ← {})", mm_src),
                    ));
                }
                break;
            }
        }
    }
    Err(system_exit(
        "[recipe] FAIL: 디바이스 메모리 total 을 알 수 없다 — 상수를 쓰지 않는다(2026-09-05 · G-B5).\n  → config 에 `test_device_total_gib: <실측 GiB>` 를 선언하거나, 통합메모리 노드에서 /proc/meminfo 를 읽을 수 있게 하라.",
    ))
}

/// The host-flow `target_gpu` block `_host_target_gpu` fills from this node's facts, with the source of each cell.
struct HostBlock {
    gpu_model: String,
    per_card_vram_gib: f64,
    target_gmu: f64,
    per_card_src: String,
    target_gmu_src: String,
}

fn host_target_gpu(cfg: &JsonValue, root: &Path) -> Step<HostBlock> {
    let (man, mpath) = read_manifest(root)?;
    let gpu_model = stripped_field(&man, "gpu_model");
    if gpu_model.is_empty() {
        return Err(die_py(
            5,
            Message::new()
                .lit("host 흐름(target_gpu 미정의)인데 manifest(")
                .path(&mpath)
                .lit(") 에 gpu_model 이 없다 — 이 노드 GPU 의 per-card VRAM·통합메모리 여부를 정할 근거가 없다(추측 ✗). terraforming_node 스캔으로 채우거나 config.target_gpu 블록을 선언하라(plan_26091407 §4.3).")
                .done(),
        ));
    }
    let (looked_up, _) = lookup_gpu_spec(&gpu_model, root);
    let (mm, mm_src) = memory_model(&man)?;
    let mm = Some(mm.name());
    let declared_total = &cfg["test_device_total_gib"];
    let (per_card, per_card_src) = if mm == Some("unified") {
        let (v, src) = resolve_device_total_gib(cfg, root)?;
        (v, format!("통합메모리({}) → {}", mm_src, src))
    } else if json_truthy(declared_total) {
        (
            ModelValue::Native(declared_total).float().map_err(raised)?,
            "declared(config test_device_total_gib)".to_string(),
        )
    } else if mm == Some("discrete") && json_truthy(&man["gpu_vram_mib"]) {
        (
            ModelValue::Native(&man["gpu_vram_mib"])
                .float()
                .map_err(raised)?
                / 1024.0,
            "measured(manifest gpu_vram_mib)".to_string(),
        )
    } else if let Some(v) = looked_up {
        (
            v,
            format!("references.md §4 역룩업(gpu_model={})", gpu_model),
        )
    } else {
        return Err(die_py(
            5,
            Message::new()
                .lit("host 흐름: gpu_model=")
                .lit(&gpu_model)
                .lit(" 의 per-card VRAM 을 정할 수 없다 — references.md §4 미등재 · 통합메모리 표지 없음 · config.test_device_total_gib 미선언. 셋 중 하나를 채워라(호스트 RAM 을 VRAM 으로 가정하지 않는다).")
                .done(),
        ));
    };
    let margin = &cfg["safety_margin"];
    if margin.is_null() {
        return Err(die(
            5,
            "host 흐름: 배포 gmu 를 정할 선언이 없다 — config.target_gpu.target_gmu(타겟 흐름)도 config.safety_margin 명시값(host 흐름 승계)도 없다. 기본값 0.90 을 배포 gmu 로 쓰지 않는다(2026-09-14 · plan_26091407 §4.3).",
        ));
    }
    manifest_gpus(&man, &mpath)?;
    Ok(HostBlock {
        gpu_model,
        per_card_vram_gib: per_card,
        target_gmu: ModelValue::Native(margin).float().map_err(raised)?,
        per_card_src,
        target_gmu_src: "config.safety_margin 승계(host 흐름 — target_gpu.target_gmu 칸이 없다 · gate_margin 과 같은 값을 배포에 쓴다)".to_string(),
    })
}

/// `_gpu_roles` result (the fields `cmd_simulate` reads).
struct Roles {
    flow: &'static str,
    tp_divisor: i64,
    gate_margin: f64,
    gate_margin_source: String,
    budget_gib: f64,
    budget_source: String,
    deploy_gmu: f64,
    deploy_gmu_source: String,
    deploy_gmu_declared: f64,
    gmu_source: &'static str,
    gpu_model: String,
}

fn gpu_roles(streams: &mut Streams, cfg: &JsonValue, tp: i64, root: &Path) -> Step<Roles> {
    let margin = &cfg["safety_margin"];
    let declared = !margin.is_null();
    let gate_margin = if declared {
        ModelValue::Native(margin).float().map_err(raised)?
    } else {
        DEFAULT_SAFETY_MARGIN
    };
    let gate_margin_source = if declared {
        "config.safety_margin".to_string()
    } else {
        "DEFAULT_SAFETY_MARGIN(config.safety_margin 미선언 — Phase-1 과 같은 기본값)".to_string()
    };
    let target = &cfg["target_gpu"];
    let (
        flow,
        tp_divisor,
        budget,
        deploy_gmu,
        gpu_model,
        declared_gmu,
        mut budget_source,
        mut deploy_src,
        gmu_source,
    );
    if json_truthy(target) {
        let ttp = target_tp(cfg, root)?;
        if ttp != tp {
            return Err(die(
                6,
                &format!(
                    "측정 TP({}) ≠ 타겟 TP({}, cards_per_node×node_count) — 1→N 외삽 금지(plan_26070809_47_07 §4.3). config.tensor_parallel_size 를 타겟에 맞추거나 manifest nodes[]/target_gpu.cards_per_node 를 정합시키세요.",
                    tp, ttp
                ),
            ));
        }
        let gmu_decl = &target["target_gmu"];
        let per_card = &target["per_card_vram_gib"];
        let (b, g, m) = target_gpu_budget(
            streams,
            ModelValue::Native(&target["gpu_model"]),
            ModelValue::Native(gmu_decl),
            ModelValue::Native(per_card),
            root,
        )?;
        flow = "target";
        tp_divisor = tp;
        budget = b;
        deploy_gmu = g;
        declared_gmu = ModelValue::Native(gmu_decl).float().map_err(raised)?;
        budget_source = if !per_card.is_null() {
            "config target_gpu.per_card_vram_gib".to_string()
        } else {
            format!("references.md §4 역룩업(gpu_model={})", m)
        };
        deploy_src = "config target_gpu.target_gmu".to_string();
        gmu_source = "target_gmu";
        gpu_model = m;
    } else {
        let block = host_target_gpu(cfg, root)?;
        let (_, unified) = lookup_gpu_spec(&block.gpu_model, root);
        let g = clamp_target_gmu(streams, &block.gpu_model, block.target_gmu, unified);
        flow = "host";
        tp_divisor = 1;
        budget = block.per_card_vram_gib;
        deploy_gmu = g;
        declared_gmu = block.target_gmu;
        budget_source = format!("host 흐름 · {}", block.per_card_src);
        deploy_src = block.target_gmu_src.clone();
        gmu_source = "hand";
        gpu_model = block.gpu_model;
        let vb = &cfg["vram_budget_gb"];
        if !vb.is_null() && budget != 0.0 {
            let gap = (ModelValue::Native(vb).float().map_err(raised)? - budget).abs() / budget;
            if gap > HOST_BUDGET_MATCH_TOLERANCE {
                return Err(die_py(
                    5,
                    Message::new()
                        .lit("host 흐름 simulate: config.vram_budget_gb=")
                        .field(ModelValue::Native(vb))
                        .lit(&format!(" 가 이 노드 per_card_vram={:.2} GiB(", budget))
                        .lit(&block.per_card_src)
                        .lit(&format!(
                            ")와 {:.1}% 다르다(허용 {:.0}%) — 선언 예산과 노드 사실 중 어느 쪽을 클램프 천장·검증 게이트에 쓸지 추측하지 않는다. carve-out(가상 예산)이면 target_gpu 블록(gpu_model·per_card_vram_gib·target_gmu)으로 선언하고, 이 노드 전체가 예산이면 vram_budget_gb 를 per_card_vram 에 맞춰라(plan_26091407 §4.3).",
                            100.0 * gap,
                            100.0 * HOST_BUDGET_MATCH_TOLERANCE
                        ))
                        .done(),
                ));
            }
            budget_source.push_str(" · config.vram_budget_gb=");
            budget_source.push_str(Message::new().field(ModelValue::Native(vb)).done().as_str());
            budget_source.push_str(&format!(" 와 정합(차 {:.1}%)", 100.0 * gap));
        }
    }
    if (declared_gmu - deploy_gmu).abs() > 1e-9 {
        deploy_src.push_str(&format!(
            " · 통합메모리 하드클램프 {:.2}→{:.2}",
            declared_gmu, deploy_gmu
        ));
    }
    Ok(Roles {
        flow,
        tp_divisor,
        gate_margin,
        gate_margin_source,
        budget_gib: budget,
        budget_source,
        deploy_gmu,
        deploy_gmu_source: deploy_src,
        deploy_gmu_declared: declared_gmu,
        gmu_source,
        gpu_model,
    })
}

mod simulate_body;
pub use simulate_body::gmu_units::unit_layer as gmu_unit_layer;
pub use simulate_body::lockset_vocabulary;

fn simulate_spec() -> Spec {
    let opt = |flags: &'static [&'static str],
               dest: &'static str,
               kind: Kind,
               help: Option<&'static str>,
               required: bool| Opt {
        flags,
        dest,
        kind,
        help,
        required,
        group: None,
    };
    const CONFIG_HELP: &str = "입력 config.yaml 경로. **필수다 — 루트 기본값은 2026-09-06 에 제거했다**(plan_26090616): 기본값이 `config.yaml` 이었기 때문에 캠페인이 셀마다 만든 변형이 저장소 루트에 쌓였고 21개가 공개 원격까지 추적 누출됐다. 자리는 `campaign_init.sh --derive config --cell <cell-id>` 로 파생하라.";
    Spec {
        prog: "recipe.sh simulate",
        description: "",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help, None, false),
            opt(&["--config"], "config", Kind::Text, Some(CONFIG_HELP), true),
            opt(&["--candidate"], "candidate", Kind::Text, Some("lock-set 후보 JSON 경로"), true),
            opt(&["--dry-run"], "dry_run", Kind::Flag, Some("docker 없이 mock_profile 로 배선 검증"), false),
            opt(&["--mock-profile"], "mock_profile", Kind::Text, Some("dry-run 시 사용할 vllm_profile+functional JSON 경로"), false),
            opt(&["--run-id"], "run_id", Kind::Utf8, Some("simlog run_id(미지정 시 <YYYYMMDDHH>_1_<topic> 자동)"), false),
            opt(&["--topic"], "topic", Kind::Utf8, Some("run_id 자동생성 시 주제(미지정 시 model_id)"), false),
            opt(&["--cap"], "cap", Kind::Int, Some("reconciliation_cap(기본 3)"), false),
            opt(&["--image"], "image", Kind::Utf8, Some("run_trial docker 이미지(실서빙 트라이얼이면 필수 · 기본값 없음)"), false),
            opt(&["--timeout"], "timeout", Kind::Int, Some("/health 폴링 타임아웃(초)"), false),
            opt(&["--overhead-mib"], "overhead_mib", Kind::Int, Some("예산 선언 overhead(MiB). 미지정 시 config.budget_overhead_mib → run_trial 기본값 순. 실측값이 있으면 넘긴다"), false),
            opt(&["--force"], "force", Kind::Flag, Some("수렴 시 3종 세트 덮어쓰기 허용"), false),
            opt(&["--lockset-out"], "lockset_out", Kind::Text, Some("수렴 시 기계 각인한 lockset(provenance=explorer-phase2 · batch_source·gmu_source·kv_source · trial_provenance)을 쓸 경로. 캠페인 셀이면 `campaign_init.sh --derive lockset --cell <id>` 로 파생한 셀 lockset(보통 --candidate 와 같은 파일)을 준다. 다른 기존 파일은 --force 로만 덮어쓴다. 미지정이면: --candidate 가 캠페인 셀 lockset(campaigns/<id>/cells/<cell>/lockset.json)이면 그 파일에 쓰고, 그 밖이면 run_summary.json 의 lockset 칸에만 남는다(plan_26091407 §4.2)"), false),
        ],
        group_required: false,
        positional: None,
    }
}

/// `_find_recipe(snapshot, recipe_id)`: the candidate and its bucket (ranked → failed → all).
fn find_recipe<'a>(
    snapshot: ModelValue<'a>,
    recipe_id: &str,
) -> Res<Option<(ModelValue<'a>, &'static str)>> {
    let result = snapshot.get("result")?;
    if !result.is_truthy() {
        return Ok(None);
    }
    let result = result.mapping("get")?;
    for bucket in ["ranked", "failed", "all"] {
        let Some(list) = result.get(bucket).filter(|value| value.is_truthy()) else {
            continue;
        };
        let Some(candidates) = list.array() else {
            // Nonempty JSON strings and objects iterate over strings, which have no get.
            return Err(match list.type_name() {
                "str" | "dict" => {
                    Error::new(ErrorKind::Attribute, "'str' object has no attribute 'get'")
                }
                kind => Error::new(ErrorKind::Type, format!("'{kind}' object is not iterable")),
            });
        };
        for candidate in candidates {
            let matches = match candidate.get("id")?.text() {
                Some(id) => String::from(id) == *recipe_id,
                None => false,
            };
            if matches {
                return Ok(Some((candidate, bucket)));
            }
        }
    }
    Ok(None)
}

/// `cmd_generate(args)`, after the Flag gate.
#[expect(
    clippy::unnecessary_map_or,
    reason = "the KV portability predicate reads the exact Phase-1 guard"
)]
fn cmd_generate(
    streams: &mut Streams,
    config_path: &Path,
    recipe_id: &str,
    force: bool,
    image: Option<&str>,
    root: &Path,
    feedback_dir: &Path,
) -> Step<()> {
    let cfg = load_config(config_path)?;
    if get(&cfg, "target_gpu").map_or(false, |v| v.is_truthy()) {
        return Err(die(
            7,
            "config.target_gpu 정의됨 — Phase-1(generate)은 gmu-only 라 절대 KV 클램프를 emit 하지 않는다(헌법 §KV 절대클램프 따름정리 · plan_26070809_47_07 §2). `recipe.sh simulate --config <config> --candidate <lockset.json>` 로 Phase-2 측정경로를 사용하세요(타겟 예산은 config.target_gpu 가 그대로 소비됨).",
        ));
    }
    let last_ranking = join(feedback_dir, ".last_ranking.json");
    if !is_file(&last_ranking) {
        return Err(die_py(
            1,
            Message::new()
                .lit("이전 estimate 산출물 없음: ")
                .path(&last_ranking)
                .lit(". 먼저 `recipe.sh estimate` 를 실행하라.")
                .done(),
        ));
    }
    let ranking = read_model_json(&last_ranking).map_err(raised)?;
    let snapshot = ranking.value();
    let Some((recipe, bucket)) = find_recipe(snapshot, recipe_id).map_err(raised)? else {
        return Err(die_py(
            1,
            Message::new()
                .lit("recipe-id 미발견: ")
                .text(recipe_id)
                .lit(" (in ")
                .path(&last_ranking)
                .lit(")")
                .done(),
        ));
    };
    if bucket != "ranked" {
        let mut warn = String::from("[recipe] 경고: ");
        warn.push_str(recipe_id);
        warn.push_str(&format!(" 는 '{}' 버킷(게이트 통과 아님).", bucket));
        streams.eprint(&warn);
    }

    let serving = &cfg["serving"];
    if json_truthy(serving) {
        json_mapping(serving).map_err(raised)?;
    }
    let (name, port, served) = validate_serving(serving)?;
    // A harmony recipe (gpt-oss parsers) needs its tiktoken host directory in the env, or compose mounts its empty default and
    // every chat answers 500 while /health is 200 (camp-26120915). Refused here, before a triplet exists.
    let parser = |key: &str| -> Step<Option<String>> {
        Ok(recipe.get(key).map_err(raised)?.text().and_then(|t| t.as_str().map(str::to_owned)))
    };
    let harmony = recipe_set::harmony_needs_tiktoken(
        parser("reasoning_parser")?.as_deref(),
        parser("tool_call_parser")?.as_deref(),
    );
    let tiktoken_host_path = cfg
        .get("tiktoken_host_path")
        .and_then(JsonValue::as_str)
        .filter(|path| !path.is_empty())
        .map(str::to_owned);
    if let Some(problem) = recipe_set::tiktoken_host_path_problem(harmony, tiktoken_host_path.as_deref()) {
        return Err(die(1, &problem));
    }

    let model_path = model_path(&cfg)?;
    let (man, _) = read_manifest(root)?;
    let nas_root = nas_root(&cfg, &man);
    let budget_raw = &cfg["vram_budget_gb"];
    if budget_raw.is_null() {
        return Err(die(1, "config.vram_budget_gb 누락"));
    }
    let budget = ModelValue::Native(budget_raw).float().map_err(raised)?;
    let margin = config_number(&cfg, "safety_margin", DEFAULT_SAFETY_MARGIN)?;
    if let Some(value) = cfg.get("kv_cache_dtype_bytes") {
        ModelValue::Native(value).int().map_err(raised)?;
    }
    let default_container_root = JsonValue::from("/app/models");
    let container_root = cfg
        .get("nas_container_root")
        .unwrap_or(&default_container_root);

    let snapshot = snapshot.mapping("get").map_err(raised)?;
    let resolved_tp;
    let tp = match snapshot.get("tp") {
        Some(value) => value,
        None => {
            resolved_tp = JsonValue::from(resolve_tp(&cfg, root)?);
            ModelValue::Native(&resolved_tp)
        }
    };
    let (container_path, parsed) = parse_serving_model(model_path, &nas_root, container_root)?;

    let recipe_warning = recipe.get("warning").map_err(raised)?;
    if recipe_warning.text().is_some_and(|warning| {
        warning
            .as_str()
            .eq(&Some("offline_quant_on_non_prequantized_checkpoint"))
    }) {
        let mut warn = String::from("[recipe] 경고: ");
        warn.push_str(recipe_id);
        warn.push_str(" 는 비prequantized 체크포인트에 사전양자화 전용 quant(");
        warn.push_str(&recipe.get("quantization").map_err(raised)?.display_text());
        warn.push_str(") — `vllm serve` 시 사전양자화 가중치 부재로 서빙 실패 가능(네트워크 무관). (fp8·bitsandbytes 는 온라인 양자화 가능.)");
        streams.eprint(&warn);
    }

    let out_root = root.join("output").join(topology_of(root));
    // The manifest selects the triplet's serving topology. The branch selected the path above.
    let multi = manifest_topology(root)? == "multi";
    let multi_recipe;
    let recipe = if multi {
        let tp = tp
            .int()
            .ok()
            .and_then(|n| i64::try_from(n).ok())
            .unwrap_or(0);
        let fields = recipe
            .object()
            .ok_or_else(|| die(1, "recipe 후보가 매핑이 아니다 — multi 노브를 더할 수 없다"))?;
        if let Some(note) = multi_tp_note(fields.field("tensor_parallel_size"), tp)? {
            streams.eprint(&note);
        }
        let needs_backend = !fields.field("distributed_executor_backend").is_truthy();
        multi_recipe = {
            let mut updated = recipe.to_owned();
            updated.set_field("tensor_parallel_size", JsonValue::from(tp));
            if needs_backend {
                updated.set_field("distributed_executor_backend", JsonValue::from("ray"));
            }
            updated
        };
        multi_recipe.value()
    } else {
        recipe
    };
    let image = image.and_then(Image::from_text);
    let port = port.to_string();
    let env = Environment {
        name: &name,
        host_port: &port,
        served_model_name: &served,
        multi,
        image: image.as_ref(),
        vllm_version: None,
        build_dockerfile: None,
        vllm_ref: None,
        tiktoken_host_path: tiktoken_host_path.as_ref(),
    };
    let mut warnings = String::new();
    let outcome = recipe_set::generate_triplet(
        ServingModel::Parsed {
            container_path: &container_path,
            id: &parsed.model_id,
        },
        recipe_set::Recipe::new(recipe),
        &env,
        &out_root,
        force,
        &mut warnings,
    );
    streams.stderr.push_str(&warnings);
    let paths = match outcome {
        Ok(paths) => paths,
        Err(failure) if failure.kind() == ErrorKind::FileExists => {
            let mut text = failure.message().into_owned();
            text.push_str(" (덮어쓰려면 --force)");
            return Err(die_py(1, text));
        }
        Err(failure) => return Err(raised(failure)),
    };
    streams.print(&String::from("[recipe] 생성된 3종 세트:"));
    for path in &paths {
        streams.print_path("  - ", path);
    }

    let feedback_number = |number| {
        // The feedback protocol rejects nonfinite config strings after the triplet has been written.
        agent_runtime_support::serde_json::Number::from_f64(number).map_or_else(
            || {
                Err(raised(Error::new(
                    ErrorKind::Value,
                    "$: a NaN or infinite float is not JSON",
                )))
            },
            |number| Ok(JsonValue::Number(number)),
        )
    };
    let now = || JsonValue::String(Clock::Local.now_iso());
    let parsed_id;
    let model_id = if parsed.model_id.is_empty() {
        snapshot.get("model_id").unwrap_or(ModelValue::NULL)
    } else {
        parsed_id = JsonValue::String(parsed.model_id.clone());
        ModelValue::Native(&parsed_id)
    };
    let recipe_field = |key| recipe.get(key).map_err(raised);
    let timestamp = now();
    let budget_fallback;
    let margin_fallback;
    let selection_timestamp;
    let fields = [
        ("timestamp", ModelValue::Native(&timestamp)),
        ("model_id", model_id),
        ("quantization", recipe_field("quantization")?),
        ("max_model_len", recipe_field("max_model_len")?),
        (
            "gpu_memory_utilization",
            recipe_field("gpu_memory_utilization")?,
        ),
        (
            "vram_budget_gb",
            match snapshot.get("vram_budget_gb") {
                Some(value) => value,
                None => {
                    budget_fallback = feedback_number(budget)?;
                    ModelValue::Native(&budget_fallback)
                }
            },
        ),
        ("estimated_vram_gb", recipe_field("estimated_total_gib")?),
        ("tensor_parallel_size", tp),
        (
            "safety_margin_threshold",
            match snapshot.get("safety_margin") {
                Some(value) => value,
                None => {
                    margin_fallback = feedback_number(margin)?;
                    ModelValue::Native(&margin_fallback)
                }
            },
        ),
        ("selection_timestamp", {
            selection_timestamp = now();
            ModelValue::Native(&selection_timestamp)
        }),
        ("actual_vram_gb", ModelValue::NULL),
        ("serve_success", ModelValue::NULL),
        ("error_type", recipe_warning),
        ("tokens_per_sec", ModelValue::NULL),
    ];
    let jsonl = join(feedback_dir, "recipe_feedback.jsonl");
    let native = fields
        .into_iter()
        .map(|(key, value)| match value {
            ModelValue::Native(value) => Ok((key.into(), value.clone())),
            ModelValue::Wire(_) => Err(()),
        })
        .collect();
    match native {
        Ok(record) => feedback::append_record(record, &jsonl, &Clock::Local),
        Err(()) => {
            let record = agent_runtime_support::json::wire::Record::Object(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.to_owned().into(), value.to_record()))
                    .collect(),
            );
            feedback::append_input(record, &jsonl, &Clock::Local)
        }
    }
    .map_err(raised)?;
    let mut note = String::from("[recipe] 되먹임 로그 기록: ");
    note.push_str(&crate::model_files::os_display(jsonl.as_os_str()));
    streams.eprint(&note);
    Ok(())
}

fn exited(outcome: Outcome) -> Result<std::collections::BTreeMap<&'static str, Value>, Run> {
    match outcome {
        Outcome::Values(values) => Ok(values),
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            let writes = if stdout.is_empty() {
                Vec::new()
            } else {
                vec![stdout.as_bytes().to_vec()]
            };
            Err(Run {
                status,
                stdout,
                stderr,
                writes,
            })
        }
    }
}

/// `_declared_axis(cfg, key, strict=False)` for the recorded-only `tp` axis: `(value, state, source sentence)`.
fn declared_axis_tp(cfg: &JsonValue) -> (Option<i64>, &'static str, String) {
    let axes = &cfg["declared_axes"];
    if axes.is_null() {
        return (None, "absent", "config.declared_axes 블록 없음".to_string());
    }
    let Some(axes) = axes.as_object() else {
        return (
            None,
            "malformed",
            "config.declared_axes 가 매핑이 아니다(비매핑)".to_string(),
        );
    };
    let Some(val) = axes.get("tp") else {
        return (
            None,
            "absent",
            "config.declared_axes.tp 키 없음".to_string(),
        );
    };
    if val.is_null() {
        return (
            None,
            "null",
            "config.declared_axes.tp=null(선언하지 않았다)".to_string(),
        );
    }
    match crate::model_dyn::json_integer(val) {
        Some(n) if n >= BigInt::from(1) => (
            i64::try_from(n).ok(),
            "declared",
            "config.declared_axes.tp".to_string(),
        ),
        _ => (
            None,
            "malformed",
            Message::new()
                .lit("config.declared_axes.tp=")
                .field(ModelValue::Native(val))
                .lit(" 는 양의 정수 또는 null 이 아니다(기재 · 차단 ✗)")
                .done(),
        ),
    }
}

const TOP_USAGE: &str = "usage: recipe.sh [-h] {estimate,generate,simulate} ...";

/// `recipe.py ...`: `main(argv)`. `skill_root` is the deployed skill (the binary's anchor).
pub fn recipe_main(args: &[std::ffi::OsString], columns: Option<&str>, skill_root: &Path) -> Run {
    let mut streams = Streams::default();
    let command = args.first().and_then(|arg| arg.to_str());
    match command {
        Some("estimate") | Some("generate") => {}
        Some("simulate") => {
            let values = match exited(parse_arguments(&simulate_spec(), &args[1..], columns)) {
                Ok(values) => values,
                Err(run) => return run,
            };
            let root = repo_root(skill_root);
            // The Flag gate runs after the command line parses, as for estimate/generate (policy:TERRAFORM_FLAG_GATE — an
            // unterraformed tree is info-only, exit 4, whatever else the command line lacks).
            if let Err(d) = require_terraform_flag(&root) {
                return stop(streams, d);
            }
            // plan_26111708 B L1: a real trial names its image (no default). The original's argparse never refused a missing
            // image (it had a default), so this is a semantic check after the Flag gate, not an argument-parser error.
            if let Err(d) = require_trial_image(&values) {
                return stop(streams, d);
            }
            return simulate_values(streams, &values, &root, skill_root, None);
        }
        Some("-h") | Some("--help") => {
            streams.print(&String::from(TOP_USAGE));
            return streams.finish(0);
        }
        _ => {
            streams.eprint(&String::from(TOP_USAGE));
            streams.eprint(&String::from(
                "recipe.sh: error: the following arguments are required: command",
            ));
            return streams.finish(2);
        }
    }
    estimate_or_generate(
        streams,
        command == Some("generate"),
        args,
        columns,
        skill_root,
    )
}

/// `simulate` without `--dry-run` and without `--mock-profile` starts a real trial, which needs `--image` (no default ·
/// [`crate::run_trial::MISSING_IMAGE`] · status 2). plan_26111708 B L1.
fn require_trial_image(
    values: &std::collections::BTreeMap<&'static str, Value>,
) -> Result<(), Die> {
    let real_trial = !matches!(values.get("dry_run"), Some(Value::Flag))
        && !matches!(values.get("mock_profile"), Some(Value::Text(_)));
    if real_trial {
        let image = match values.get("image") {
            Some(Value::Utf8(image)) => Some(std::ffi::OsStr::new(image)),
            _ => None,
        };
        crate::run_trial::require_image(image).map_err(|why| die(2, why))?;
    }
    Ok(())
}

pub use simulate_body::TrialEngine;

/// CHECK-ONLY (test plane): `simulate <args>` run in process with the trial engine replaced by `engine`, entered the way the
/// retired Python self-test entered it (`args.func(args)` — past the top-level Flag gate). Not reachable from the `recipe`
/// command line. `args` excludes the `simulate` word.
pub fn simulate_with_engine(
    args: &[std::ffi::OsString],
    skill_root: &Path,
    engine: &mut dyn TrialEngine,
) -> Run {
    let streams = Streams::default();
    let values = match exited(parse_arguments(&simulate_spec(), args, None)) {
        Ok(values) => values,
        Err(run) => return run,
    };
    let root = repo_root(skill_root);
    simulate_values(streams, &values, &root, skill_root, Some(engine))
}

fn simulate_values(
    mut streams: Streams,
    values: &std::collections::BTreeMap<&'static str, Value>,
    root: &Path,
    skill_root: &Path,
    engine: Option<&mut dyn TrialEngine>,
) -> Run {
    {
        {
            let text = |d: &str| match values.get(d) {
                Some(Value::Utf8(t)) => Some(t.clone()),
                _ => None,
            };
            let path = |dest: &str| match values.get(dest) {
                Some(Value::Text(arg)) => Some(PathBuf::from(arg)),
                _ => None,
            };
            let int = |d: &str| match values.get(d) {
                Some(Value::Int(n)) => i64::try_from(n.clone()).ok(),
                _ => None,
            };
            let args = simulate_body::Args {
                config: path("config").expect("--config is required"),
                candidate: path("candidate").expect("--candidate is required"),
                dry_run: matches!(values.get("dry_run"), Some(Value::Flag)),
                mock_profile: path("mock_profile"),
                run_id: text("run_id").filter(|t| !t.is_empty()),
                topic: text("topic").filter(|t| !t.is_empty()),
                cap: int("cap").unwrap_or(3),
                image: match values.get("image") {
                    Some(Value::Utf8(image)) if !image.is_empty() => Some(image.into()),
                    _ => None,
                },
                timeout: int("timeout").unwrap_or(900),
                overhead_mib: int("overhead_mib"),
                force: matches!(values.get("force"), Some(Value::Flag)),
                lockset_out: path("lockset_out").filter(|path| !path.as_os_str().is_empty()),
            };
            match simulate_body::cmd_simulate_engine(&mut streams, &args, root, skill_root, engine)
            {
                Ok(status) => streams.finish(status),
                Err(simulate_body::Stop::Raw(status, text)) => {
                    streams.stderr.push_str(&text);
                    streams.finish(status)
                }
                Err(simulate_body::Stop::Die(d)) if d.code == -1 => {
                    streams.stderr.push_str(&d.text);
                    streams.stderr.push('\n');
                    streams.finish(1)
                }
                Err(simulate_body::Stop::Die(d)) => stop(streams, d),
            }
        }
    }
}

fn estimate_or_generate(
    mut streams: Streams,
    is_generate: bool,
    args: &[std::ffi::OsString],
    columns: Option<&str>,
    skill_root: &Path,
) -> Run {
    let spec = if is_generate {
        generate_spec()
    } else {
        estimate_spec()
    };
    let values = match exited(parse_arguments(&spec, &args[1..], columns)) {
        Ok(values) => values,
        Err(run) => return run,
    };
    let root = repo_root(skill_root);
    // The Flag gate runs after the command line parses and before anything else is read.
    if let Err(d) = require_terraform_flag(&root) {
        return stop(streams, d);
    }
    let text = |dest: &str| match values.get(dest) {
        Some(Value::Utf8(t)) => Some(t.clone()),
        _ => None,
    };
    let path = |dest: &str| match values.get(dest) {
        Some(Value::Text(arg)) => Some(PathBuf::from(arg)),
        _ => None,
    };
    let config = path("config").expect("a required option is present");
    if is_generate {
        let recipe_id = text("recipe_id").expect("a required option is present");
        let force = matches!(values.get("force"), Some(Value::Flag));
        let image = text("image");
        let feedback_dir = skill_root.join("feedback");
        return match cmd_generate(
            &mut streams,
            &config,
            &recipe_id,
            force,
            image.as_deref(),
            &root,
            &feedback_dir,
        ) {
            Ok(()) => streams.finish(0),
            Err(d) if d.code == -1 => {
                streams.stderr.push_str(&d.text);
                streams.stderr.push('\n');
                streams.finish(1)
            }
            Err(d) => stop(streams, d),
        };
    }
    let candidates = path("candidates");
    let auto = matches!(values.get("auto"), Some(Value::Flag));
    let feedback_dir = skill_root.join("feedback");
    match cmd_estimate(
        &mut streams,
        &config,
        candidates.as_deref(),
        auto,
        &root,
        &feedback_dir,
    ) {
        Ok(()) => streams.finish(0),
        Err(d) if d.code == -1 => {
            streams.stderr.push_str(&d.text);
            streams.stderr.push('\n');
            streams.finish(1)
        }
        Err(d) => stop(streams, d),
    }
}
