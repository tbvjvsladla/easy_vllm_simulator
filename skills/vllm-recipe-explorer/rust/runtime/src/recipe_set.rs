//! `gen_recipe_set.py`: the deterministic generator of the three files of a serving set (`configs/<name>.yaml`,
//! `configs/<name>.sh`, `envs/.env.<name>`) from a parsed model and a chosen recipe, the single projection from a trial
//! candidate to a recipe, the parity check that every knob a trial reads reaches the three files, and the file handling of
//! `generate`.
//!
//! The renderer reads ordered recipe fields and preserves the original display and coercion rules. Historical calls
//! and JSON values outside the native range enter through borrowed compatibility fields.
//!
//! The file handling is real and deliberately plain: both directories are created before the guard for existing files; the
//! three texts are rendered (and the warnings written) before the first file is opened; the files are opened for writing
//! in the order yaml, sh, env, each created or truncated before its text is encoded, so a text that cannot be encoded leaves
//! the earlier files complete, its own file empty and the later ones untouched. There is no atomic write, no rollback, no
//! path check, no lock. Links are followed as `open` and `os.path.exists` follow them.

use crate::error::{Error, ErrorKind};
use crate::model_dyn::{is_os_error, Message};
use crate::model_files::{exists, is_dir, join, os_failure, ModelValue};
use crate::operation_record::{display, get, integer, truthy, Members, ObjectFields};
use crate::pyexpr::Res;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::{Map, Value};
use num_bigint::BigInt;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The port vLLM listens on inside the container of the single compose: its `vllm-serve` service publishes
/// `"${SERVING_PORT:-8080}:8000"` over the bridge network, so the container side of that mapping is the owner of this value
/// and [`compose_port_parity`] fails whenever a tracked compose source says otherwise. `SERVING_PORT` (the env file) stays the
/// host side. plan_26111708 B L4 (10-14 F1 재발: 생성기가 호스트 포트를 yaml `port:` 에 넣어 health 불가).
pub const SINGLE_COMPOSE_CONTAINER_PORT: i64 = 8000;

/// The compose sources that serve the single topology (repo-relative): the template first (required), then the files rendered
/// or kept from it (checked when present on this checkout — the other branch's channel may be absent).
pub const SINGLE_COMPOSE_SOURCES: [&str; 3] = [
    role_contract::repo_input::RepoInput::runtime("skills/upstream-version-watch/templates/docker-compose.single.template.yaml").rel,
    "docker-compose.template.yaml",
    "output/single/docker-compose.yaml",
];

/// The compose sources that serve the multi topology (repo-relative), the template first (required).
pub const MULTI_COMPOSE_SOURCES: [&str; 2] = [
    role_contract::repo_input::RepoInput::runtime("skills/upstream-version-watch/templates/docker-compose.multi.template.yaml").rel,
    "output/multi/docker-compose.yaml",
];

/// `listen_port(topology, host_port)`: the `port:` the serving yaml gives vLLM. single (and any non-`multi` text, as
/// [`build_env`] reads it): the container side of the compose port mapping, [`SINGLE_COMPOSE_CONTAINER_PORT`]. multi: the host
/// port itself — the multi compose runs `network_mode: host` and publishes no mapping, so vLLM must listen on `SERVING_PORT`
/// directly (the multi smoke polls that port). plan_26111708 B L4.
pub fn listen_port(topology: &Record, host_port: &Record) -> Record {
    if topology.text().and_then(|text| text.as_str()) == Some("multi") {
        host_port.clone()
    } else {
        integer(SINGLE_COMPOSE_CONTAINER_PORT)
    }
}

/// A compose line without its trailing `# comment` and surrounding white space.
fn compose_line(line: &str) -> &str {
    line.split(" #").next().unwrap_or("").trim()
}

/// The `ports:` items that publish `SERVING_PORT` (`- "${SERVING_PORT:-8080}:8000"`, quoted or not), as `(line number, item)`.
fn serving_port_items(text: &str) -> Vec<(usize, String)> {
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let item = compose_line(line).strip_prefix('-')?.trim();
            let item = item.trim_matches(|c| c == '"' || c == '\'');
            item.starts_with("${SERVING_PORT")
                .then(|| (index + 1, item.to_string()))
        })
        .collect()
}

/// The container side of the one `SERVING_PORT` mapping of a single compose text; an error names what is wrong (no mapping,
/// more than one, a container side that is not a number).
pub fn single_serving_container_port(text: &str) -> Result<i64, String> {
    let items = serving_port_items(text);
    let [(line, item)] = items.as_slice() else {
        return Err(format!(
            "SERVING_PORT 포트매핑이 정확히 1개여야 한다(발견 {}개: {:?})",
            items.len(),
            items
        ));
    };
    let container = item.rsplit(':').next().unwrap_or("");
    container.parse::<i64>().map_err(|_| {
        format!("{line}행 '{item}' 의 컨테이너 쪽 '{container}' 가 포트 번호가 아니다")
    })
}

/// Whether a multi compose text serves on the host network with no published `SERVING_PORT` mapping (what makes the yaml
/// `port:` equal to the host port); an error names the missing or contradicting line.
pub fn multi_serving_host_network(text: &str) -> Result<(), String> {
    if !text
        .lines()
        .any(|line| compose_line(line) == "network_mode: host")
    {
        return Err(
            "`network_mode: host` 가 없다 — multi yaml port 를 호스트 포트로 둘 근거가 사라졌다"
                .to_string(),
        );
    }
    match serving_port_items(text).first() {
        Some((line, item)) => Err(format!(
            "{line}행 '{item}' — host 네트워크인데 SERVING_PORT 를 포트매핑한다(컨테이너 포트와 호스트 포트가 갈린다)"
        )),
        None => Ok(()),
    }
}

/// The parity of [`listen_port`] with the compose sources below `repo_root`: every present single source maps `SERVING_PORT`
/// to [`SINGLE_COMPOSE_CONTAINER_PORT`] and every present multi source runs on the host network. A missing template (the first
/// entry of each list) is a failure; a missing rendered file is listed as absent. `Ok` carries one line per source looked at,
/// `Err` every disagreement (plan_26111708 B L4 — the constant has one owner, the compose mapping).
pub fn compose_port_parity(repo_root: &std::path::Path) -> Result<Vec<String>, Vec<String>> {
    let mut seen = Vec::new();
    let mut problems = Vec::new();
    let sources = SINGLE_COMPOSE_SOURCES
        .iter()
        .enumerate()
        .map(|(index, path)| (*path, index == 0, true))
        .chain(
            MULTI_COMPOSE_SOURCES
                .iter()
                .enumerate()
                .map(|(index, path)| (*path, index == 0, false)),
        );
    for (relative, required, single) in sources {
        let text = match std::fs::read_to_string(repo_root.join(relative)) {
            Ok(text) => text,
            Err(error) if required => {
                problems.push(format!(
                    "{relative}: 읽지 못했다({error}) — 포트 소유자(템플릿)가 없다"
                ));
                continue;
            }
            Err(_) => {
                seen.push(format!("{relative}: 부재(이 체크아웃에 없음)"));
                continue;
            }
        };
        let verdict = if single {
            single_serving_container_port(&text).and_then(|port| {
                if port == SINGLE_COMPOSE_CONTAINER_PORT {
                    Ok(format!("{relative}: SERVING_PORT → 컨테이너 {port}"))
                } else {
                    Err(format!(
                        "컨테이너 포트 {port} ≠ SINGLE_COMPOSE_CONTAINER_PORT {SINGLE_COMPOSE_CONTAINER_PORT}"
                    ))
                }
            })
        } else {
            multi_serving_host_network(&text)
                .map(|()| format!("{relative}: network_mode host · 포트매핑 없음"))
        };
        match verdict {
            Ok(line) => seen.push(line),
            Err(why) => problems.push(format!("{relative}: {why}")),
        }
    }
    if problems.is_empty() {
        Ok(seen)
    } else {
        Err(problems)
    }
}

/// Values of a recipe that mean "no quantization" (after `str().strip().lower()`); `None` is native as well.
pub const NATIVE_QUANT_TEXTS: [&str; 10] = [
    "", "none", "null", "native", "bf16", "fp16", "float16", "bfloat16", "float32", "fp32",
];

/// The fields a candidate hands to the recipe, in the order of the projection (`SERVE_KNOB_KEYS`).
pub const SERVE_KNOB_KEYS: [&str; 17] = [
    "quantization",
    "max_model_len",
    "batch",
    "kv_cache_memory_bytes",
    "kv_cache_quant",
    "attention_backend",
    "tool_call_parser",
    "reasoning_parser",
    "moe_backend",
    "gdn_prefill_backend",
    "max_num_batched_tokens",
    "enforce_eager",
    "language_model_only",
    "serve_env",
    "serve_flags",
    "tensor_parallel_size",
    "distributed_executor_backend",
];

/// Fields a trial reads that the generator deliberately does not carry (`_PARITY_EXEMPT`), in declaration order.
pub const PARITY_EXEMPT: [&str; 11] = [
    "model_path",
    "model_path_container",
    "model_capabilities",
    "id",
    "attention_backend",
    "tool_call_parser",
    "reasoning_parser",
    "served_model_name",
    "model_id",
    "extra_env",
    "gpu_memory_utilization",
];

/// The representative values the parity check gives a field (`_PROBE`); any other field gets `PROBE<FIELD>VALUE`.
pub fn probe_value(field: &str) -> Record {
    Record::from(parity_probe(field))
}

fn parity_probe(field: &str) -> Value {
    match field {
        "enforce_eager" | "language_model_only" => Value::Bool(true),
        "max_num_batched_tokens" | "batch" | "max_model_len" | "kv_cache_memory_bytes" => {
            Value::from(4242)
        }
        "gpu_memory_utilization" => Value::from(0.77),
        "serve_flags" => agent_runtime_support::serde_json::json!({"probe-flag": "PROBESERVEFLAGSVALUE"}),
        other => Value::String(format!(
            "PROBE{}VALUE",
            other.to_uppercase().replace('_', "")
        )),
    }
}

/// The names of `_PROBE`, in declaration order.
pub const PROBE_NAMES: [&str; 8] = [
    "enforce_eager",
    "language_model_only",
    "max_num_batched_tokens",
    "batch",
    "max_model_len",
    "kv_cache_memory_bytes",
    "gpu_memory_utilization",
    "serve_flags",
];

fn stripped_lower_text(value: ModelValue<'_>) -> String {
    value.display_text().trim().to_lowercase()
}

/// `_is_native_or_none(quant)`.
pub fn is_native_or_none(quant: &Record) -> Res<bool> {
    Ok(native_quant(ModelValue::Wire(quant)))
}

fn native_quant(quant: ModelValue<'_>) -> bool {
    quant.is_null() || {
        let text = stripped_lower_text(quant);
        NATIVE_QUANT_TEXTS.iter().any(|native| text == *native)
    }
}

/// `_build_vram_breakdown_block(breakdown)`: the comment lines of the VRAM breakdown; empty for an absent or empty one.
pub fn build_vram_breakdown_block(breakdown: &Record) -> Res<Vec<String>> {
    vram_breakdown_block(ModelValue::Wire(breakdown))
}

fn vram_breakdown_block(breakdown: ModelValue<'_>) -> Res<Vec<String>> {
    if !breakdown.is_truthy() {
        return Ok(Vec::new());
    }
    let values = VRAM_BREAKDOWN_KEYS
        .into_iter()
        .map(|key| breakdown.get(key))
        .collect::<Res<Vec<_>>>()?;
    Ok(vram_breakdown_lines(values))
}

pub(crate) const VRAM_BREAKDOWN_KEYS: [&str; 6] = [
    "weights_gib",
    "kv_gib",
    "overhead_gib",
    "total_gib",
    "budget_gib",
    "headroom_gib",
];

fn vram_breakdown_lines<'a>(values: impl IntoIterator<Item = ModelValue<'a>>) -> Vec<String> {
    let mut lines = vec![String::from(
        "# ── VRAM 분해 (Phase 2 절대 KV 클램프 기준) ──",
    )];
    for (label, value) in [
        "weights", "kv_cache", "overhead", "total", "budget", "headroom",
    ]
    .into_iter()
    .zip(values)
    {
        if !value.is_null() {
            lines.push(
                Message::new()
                    .lit("#   ")
                    .lit(label)
                    .lit(": ")
                    .field(value)
                    .lit(" GiB")
                    .done(),
            );
        }
    }
    lines
}

/// `"\n".join(lines) + "\n"`.
fn joined(lines: &[String]) -> String {
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        text.push_str(line);
    }
    text.push('\n');
    text
}

fn line(text: &str) -> String {
    text.to_string()
}

/// `_build_yaml(parsed, recipe, served_model_name, port=8000)`: the text of `configs/<name>.yaml` (the served model name is
/// accepted and not used).
pub fn build_yaml(parsed: &Record, recipe: &Record, port: &Record) -> Res<String> {
    render_yaml(
        ServingModel::Report(ModelValue::Wire(parsed)),
        Recipe::new(ModelValue::Wire(recipe)),
        &display(port),
    )
}

/// Render the serving configuration for a parsed model and native recipe knobs.
pub fn build_yaml_value(
    container_path: &str,
    model_id: &str,
    recipe: &Value,
    port: u16,
) -> Res<String> {
    render_yaml(
        ServingModel::Parsed {
            container_path: Path::new(container_path),
            id: &model_id.to_string(),
        },
        Recipe::new(ModelValue::Native(recipe)),
        &port.to_string(),
    )
}

#[derive(Clone, Copy)]
pub(crate) enum ServingModel<'a> {
    Report(ModelValue<'a>),
    Parsed {
        container_path: &'a Path,
        id: &'a String,
    },
}

pub(crate) struct Recipe<'a> {
    pub knobs: ModelValue<'a>,
    pub breakdown: Option<[ModelValue<'a>; 6]>,
}

impl<'a> Recipe<'a> {
    pub(crate) fn new(knobs: ModelValue<'a>) -> Self {
        Self {
            knobs,
            breakdown: None,
        }
    }
}

fn render_yaml(model: ServingModel<'_>, recipe: Recipe<'_>, port: &str) -> Res<String> {
    let (container_path, model_id) = match model {
        ServingModel::Report(report) => {
            let fields = report.mapping("get")?;
            let path = fields
                .get("model_path_container")
                .unwrap_or(ModelValue::NULL);
            let id = fields
                .get("model_id")
                .map_or_else(String::new, ModelValue::display_text);
            (path.display_text(), id)
        }
        ServingModel::Parsed { container_path, id } => (
            container_path
                .to_str()
                .ok_or_else(|| Error::new(ErrorKind::TextDecode, "expected UTF-8 model path"))?
                .to_owned(),
            id.clone(),
        ),
    };
    let breakdown_override = recipe.breakdown;
    let recipe = recipe.knobs;
    let quant = recipe.get("quantization")?;
    let gmu = recipe.get("gpu_memory_utilization")?;
    let max_model_len = recipe.get("max_model_len")?;
    let batch = recipe.get("batch")?;
    let kv_bytes = recipe.get("kv_cache_memory_bytes")?;
    let kv_quant = recipe.get("kv_cache_quant")?;

    let mut lines: Vec<String> = Vec::new();
    lines.push(
        Message::new()
            .lit("# ")
            .text(&model_id)
            .lit(" 서빙 설정 (vllm-recipe-explorer 생성)")
            .done(),
    );
    lines.push(
        Message::new()
            .lit("# 레시피: quant=")
            .field(quant)
            .lit(" max_model_len=")
            .field(max_model_len)
            .lit(" gpu_mem_util=")
            .field(gmu)
            .done(),
    );
    let mut provenance: Vec<String> = Vec::new();
    let batch_source = recipe.get("batch_source")?;
    if batch_source.is_truthy() {
        provenance.push(
            Message::new()
                .lit("max-num-seqs ← batch_source=")
                .field(batch_source)
                .done(),
        );
    }
    let gmu_source = recipe.get("gmu_source")?;
    if gmu_source.is_truthy() {
        provenance.push(
            Message::new()
                .lit("gpu-memory-utilization ← gmu_source=")
                .field(gmu_source)
                .done(),
        );
    }
    if !provenance.is_empty() {
        let mut text = String::from("# 출처(explorer 각인): ");
        for (index, bit) in provenance.iter().enumerate() {
            if index > 0 {
                text.push_str(" · ");
            }
            text.push_str(bit);
        }
        lines.push(text);
    }
    lines.extend(match breakdown_override {
        Some(values) => vram_breakdown_lines(values),
        None => vram_breakdown_block(recipe.get("vram_breakdown")?)?,
    });
    let target_gpu = recipe.get("target_gpu")?;
    if target_gpu.is_truthy() {
        let gpu_model = target_gpu.get("gpu_model")?;
        lines.push(
            Message::new()
                .lit("# ── 타겟-GPU 이식 클램프 (host≠target, gpu_model=")
                .field(gpu_model)
                .lit(") ──")
                .done(),
        );
        lines.push(line("# host-측정 weights/overhead 이전값. target≠host arch 면 target-margin 이 쿠션(정량보증 아님)."));
        lines.push(line("# 가능하면 타겟에서 재측정(Phase-2)을 권장. per-token-KV·weights 는 GPU-불변, overhead 는 런타임 성질 일부 포함."));
    }
    lines.push(Message::new().lit("model: ").text(&container_path).done());
    lines.push(line("host: 0.0.0.0"));
    lines.push(Message::new().lit("port: ").text(port).done());
    if !kv_bytes.is_null() {
        lines.push(line("# gpu-memory-utilization = startup free-memory 게이트(기동 전 free ≥ ceil(total×gmu) · 통합메모리 ≤0.90) + 총량 cap 은 관측된 작용(한 셀 관측 · 유효맥락 kv-clamp.md §1 · vLLM 소스에서 기전 미확정); 실제 KV·이식성은 kv-cache-memory-bytes 절대 클램프가 제어"));
    }
    // A null gmu is "leave it to the target vLLM" (discrete node, plan_26120817 D6): no line, so vLLM applies its own default.
    if !gmu.is_null() {
        lines.push(
            Message::new()
                .lit("gpu-memory-utilization: ")
                .field(gmu)
                .done(),
        );
    }
    lines.push(
        Message::new()
            .lit("max-model-len: ")
            .field(max_model_len)
            .done(),
    );
    if !batch.is_null() {
        lines.push(Message::new().lit("max-num-seqs: ").field(batch).done());
    }
    if !kv_bytes.is_null() {
        lines.push(
            Message::new()
                .lit("kv-cache-memory-bytes: ")
                .field(kv_bytes)
                .done(),
        );
    }
    if !kv_quant.is_null() && !native_quant(kv_quant) {
        lines.push(
            Message::new()
                .lit("kv-cache-dtype: ")
                .text(&stripped_lower_text(kv_quant))
                .done(),
        );
    }
    if !native_quant(quant) {
        lines.push(
            Message::new()
                .lit("quantization: ")
                .text(&stripped_lower_text(quant))
                .done(),
        );
    }
    let tp = recipe.get("tensor_parallel_size")?;
    let integer_tp = match tp {
        value if value.is_null() => None,
        value => Some(value.int()?),
    };
    if let Some(tp) = integer_tp.filter(|tp| *tp > BigInt::from(1)) {
        lines.push(Message::new().lit("tensor-parallel-size: ").int(&tp).done());
        let backend = recipe.get("distributed_executor_backend")?;
        if backend.is_truthy() {
            lines.push(
                Message::new()
                    .lit("distributed-executor-backend: ")
                    .text(&stripped_lower_text(backend))
                    .done(),
            );
        }
    }
    // attention-backend is the engine flag: vLLM v0.13.0 added `--attention-backend` and v0.15.0 dropped the
    // `VLLM_ATTENTION_BACKEND` env (v0.34.0 `vllm/envs.py` no longer reads it — an unread env is only a warning there).
    for (key, flag, is_bool) in [
        ("attention_backend", "attention-backend", false),
        ("moe_backend", "moe-backend", false),
        ("gdn_prefill_backend", "gdn-prefill-backend", false),
        ("max_num_batched_tokens", "max-num-batched-tokens", false),
        ("enforce_eager", "enforce-eager", true),
        ("language_model_only", "language-model-only", true),
    ] {
        let value = recipe.get(key)?;
        if is_bool {
            if value.is_truthy() {
                lines.push(Message::new().lit(flag).lit(": true").done());
            }
        } else if !value.is_null() {
            let text = stripped_lower_text(value);
            if !["", "auto", "none"].iter().any(|plain| text == *plain) {
                lines.push(Message::new().lit(flag).lit(": ").field(value).done());
            }
        }
    }
    let flags = serve_flag_items(recipe.get("serve_flags")?)?;
    if !flags.is_empty() {
        lines.push(line("# 선언된 serve 플래그 (recipe.serve_flags · 트라이얼과 같은 값)"));
        for (flag, value) in &flags {
            lines.push(serve_flag_yaml_line(flag, value));
        }
    }
    Ok(joined(&lines))
}

/// `recipe_from_candidate(candidate, **extra)`: the one projection from a trial candidate to the recipe the generator reads;
/// the extra keywords replace or add keys after it.
pub fn recipe_from_candidate(candidate: &Record, extra: &[(&str, &Record)]) -> Res<Members> {
    let mut recipe = Members::new();
    for key in SERVE_KNOB_KEYS.into_iter().chain(["id"]) {
        recipe.set(key, get(candidate, key)?.clone());
    }
    for (key, value) in extra {
        if let Some((_, held)) = recipe
            .iter_mut()
            .find(|(held, _)| held.as_str() == Some(*key))
        {
            *held = (*value).clone();
        } else {
            recipe.push(((*key).to_owned().into(), (*value).clone()));
        }
    }
    Ok(recipe)
}

/// Project only the generator's serve knobs from the open lockset.
pub(crate) fn project_candidate(candidate: &Map<String, Value>) -> Map<String, Value> {
    SERVE_KNOB_KEYS
        .into_iter()
        .chain(["id"])
        .map(|key| {
            (
                key.to_owned(),
                candidate.get(key).cloned().unwrap_or(Value::Null),
            )
        })
        .collect()
}

/// `serve_env_pairs(value)`: the declared serve environment as `(name, value)` pairs of text. A dict is sorted by name; a
/// list or tuple (or one scalar) is read as `NAME=VALUE` items; an empty or absent value is no pairs.
pub fn serve_env_pairs(value: &Record) -> Res<Vec<(String, String)>> {
    Ok(serve_env_field_pairs(ModelValue::Wire(value)))
}

fn split_env_pair(text: String) -> (String, String) {
    match text.split_once('=') {
        Some((name, value)) => (name.trim().to_owned(), value.to_owned()),
        None => (text.trim().to_owned(), String::new()),
    }
}

pub(crate) fn serve_env_field_pairs(value: ModelValue<'_>) -> Vec<(String, String)> {
    if !value.is_truthy() {
        return Vec::new();
    }
    if let Some(map) = value.object() {
        let mut pairs: Vec<_> = map
            .iter()
            .map(|(key, value)| (String::from(key), value.display_text()))
            .collect();
        pairs.sort_by(|a, b| crate::model_dyn::compare_text(&a.0, &b.0));
        return pairs;
    }
    let pair = |item: ModelValue<'_>| split_env_pair(item.display_text());
    if let Some(items) = value.array() {
        return items.map(pair).collect();
    }
    vec![pair(value)]
}
/// Engine flags that have their own serve knob (or are set by the trial/compose plane itself). `serve_flags` refuses them:
/// one flag, one source — a second spelling in the passthrough would let the trial and the triplet disagree silently.
pub const SERVE_FLAGS_RESERVED: [&str; 22] = [
    "model",
    "config",
    "host",
    "port",
    "served-model-name",
    "max-model-len",
    "max-num-seqs",
    "max-num-batched-tokens",
    "gpu-memory-utilization",
    "kv-cache-memory-bytes",
    "kv-cache-dtype",
    "quantization",
    "attention-backend",
    "gdn-prefill-backend",
    "moe-backend",
    "enforce-eager",
    "language-model-only",
    "enable-auto-tool-choice",
    "tool-call-parser",
    "reasoning-parser",
    "tensor-parallel-size",
    "distributed-executor-backend",
];

/// The declared `serve_flags` passthrough as `(flag, value)` sorted by flag: engine flags with no first-class knob that a
/// model still needs at serve time (`trust-remote-code`, `limit-mm-per-prompt`, `default-chat-template-kwargs`,
/// `enable-prefix-caching` …). A flag is the vLLM long option without `--` in kebab case; its value is the value the engine
/// `--config` yaml would hold (bool → `--flag`/`--no-flag`, object → JSON, list → repeated items, scalar → text — the same
/// mapping as vLLM `FlexibleArgumentParser.load_config_file`), so the trial command and the triplet yaml say the same thing.
/// Absent / `null` / `{}` is no flags; a non-object, a malformed or reserved flag, or a `null` value is a `ValueError`.
pub(crate) fn serve_flag_items(value: ModelValue<'_>) -> Res<Vec<(String, Value)>> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let json = match value {
        ModelValue::Native(native) => Some(native.clone()),
        ModelValue::Wire(record) => record.project(),
    };
    let Some(Value::Object(map)) = json else {
        return Err(Error::new(
            ErrorKind::Value,
            format!(
                "serve_flags 는 {{\"<vllm 플래그>\": 값}} 객체여야 한다 — 받은 형: {}",
                value.type_name()
            ),
        ));
    };
    let mut items: Vec<(String, Value)> = Vec::new();
    for (flag, item) in map {
        let well_formed = !flag.is_empty()
            && flag.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !flag.starts_with('-');
        if !well_formed {
            return Err(Error::new(
                ErrorKind::Value,
                format!("serve_flags 키 {flag:?} — `--` 없는 kebab-case vLLM 플래그만 받는다(예: trust-remote-code)"),
            ));
        }
        let base = flag.strip_prefix("no-").unwrap_or(&flag);
        if SERVE_FLAGS_RESERVED.contains(&base) {
            return Err(Error::new(
                ErrorKind::Value,
                format!("serve_flags 키 {flag:?} 는 전용 serve 노브가 있다 — 그 노브로 적는다(한 플래그 한 출처)"),
            ));
        }
        if item.is_null() {
            return Err(Error::new(
                ErrorKind::Value,
                format!("serve_flags[{flag:?}] = null — 값이 없으면 키를 빼라(무엇을 뜻하는지 추측하지 않는다)"),
            ));
        }
        items.push((flag, item));
    }
    items.sort_by(|a, b| crate::model_dyn::compare_text(&a.0, &b.0));
    Ok(items)
}

fn serve_flag_scalar_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The CLI words of one `serve_flags` item (the `load_config_file` mapping).
pub(crate) fn serve_flag_cli(flag: &str, value: &Value) -> Vec<String> {
    match value {
        Value::Bool(true) => vec![format!("--{flag}")],
        Value::Bool(false) => vec![format!("--no-{flag}")],
        Value::Array(items) => std::iter::once(format!("--{flag}"))
            .chain(items.iter().map(serve_flag_scalar_text))
            .collect(),
        Value::Object(_) => vec![format!("--{flag}"), value.to_string()],
        other => vec![format!("--{flag}"), serve_flag_scalar_text(other)],
    }
}

/// The word the emit audit looks for in the trial command for one item.
pub(crate) fn serve_flag_audit_word(flag: &str, value: &Value) -> String {
    match value {
        Value::Bool(false) => format!("--no-{flag}"),
        _ => format!("--{flag}"),
    }
}

/// The yaml line of one item: JSON is a YAML flow value, so the engine reads back exactly this value.
/// A `false` boolean is written as `no-<flag>: true`. `vllm serve --config` expands the file with the
/// top-level parser, whose option table lacks the serve subcommand's `--no-<flag>` strings, so
/// `<flag>: false` is dropped without a word and the engine default wins (measured 2027-01-01 on
/// vLLM 0.36.0: `enable-prefix-caching: false` parsed to None and the engine ran with prefix caching
/// on; `no-enable-prefix-caching: true` parsed to False). The trial argv already says `--no-<flag>`.
fn serve_flag_yaml_line(flag: &str, value: &Value) -> String {
    if value == &Value::Bool(false) {
        return format!("no-{flag}: true");
    }
    format!("{flag}: {value}")
}

/// `_build_sh(name, served_model_name, recipe=None)`: the text of `configs/<name>.sh`.
pub fn build_sh(name: &Record, recipe: &Record) -> Res<String> {
    render_sh(&display(name), ModelValue::Wire(recipe))
}

fn render_sh(name: &str, recipe: ModelValue<'_>) -> Res<String> {
    let field = |key| {
        if recipe.is_null() {
            Ok(ModelValue::NULL)
        } else {
            recipe.get(key)
        }
    };
    let tool_parser = field("tool_call_parser")?;
    let reasoning_parser = field("reasoning_parser")?;
    let mut lines: Vec<String> = vec![line("#!/bin/bash")];
    lines.push(
        Message::new()
            .lit("# ")
            .text(name)
            .lit(" 서빙 스크립트 (vllm-recipe-explorer 생성, gpt-oss-20b-normal.sh 구조 동일)")
            .done(),
    );
    lines.push(line(
        "# env 파일에서 주입된 변수: CONFIG_FILE, SERVING_MODEL_NAME, TIKTOKEN_ENABLED",
    ));
    lines.push(line(""));
    lines.push(line("# TIKTOKEN 환경변수 설정"));
    lines.push(line("if [ \"$TIKTOKEN_ENABLED\" = \"true\" ]; then"));
    lines.push(line("    export TIKTOKEN_ENCODINGS_BASE=/encodings"));
    lines.push(line("    export TIKTOKEN_RS_CACHE_DIR=/encodings"));
    lines.push(line("fi"));
    lines.push(line(""));
    lines.push(line("# 모델구동 런타임 패치 arming (configs/${CONFIG_FILE}_patch.py 존재 시; 메인 저작 arm_patch.sh)"));
    lines.push(line(
        "if [ -f /app/configs/arm_patch.sh ]; then source /app/configs/arm_patch.sh; fi",
    ));
    lines.push(line(""));
    let env_pairs = serve_env_field_pairs(field("serve_env")?);
    if !env_pairs.is_empty() {
        lines.push(line("# 선언된 서빙 env (recipe.serve_env)"));
        for (key, value) in &env_pairs {
            lines.push(
                Message::new()
                    .lit("export ")
                    .text(key)
                    .lit("=")
                    .text(value)
                    .done(),
            );
        }
        lines.push(line(""));
    }
    lines.push(line("# vllm serve 실행"));
    let mut serve: Vec<String> = vec![
        line("vllm serve --config \"/app/configs/${CONFIG_FILE}.yaml\" \\"),
        line("    --served-model-name \"$SERVING_MODEL_NAME\""),
    ];
    let continued = |serve: &mut Vec<String>| {
        if let Some(last) = serve.last_mut() {
            last.push_str(" \\");
        }
    };
    if !tool_parser.is_null() {
        continued(&mut serve);
        serve.push(line("    --enable-auto-tool-choice \\"));
        serve.push(
            Message::new()
                .lit("    --tool-call-parser ")
                .field(tool_parser)
                .done(),
        );
    }
    if !reasoning_parser.is_null() {
        continued(&mut serve);
        serve.push(
            Message::new()
                .lit("    --reasoning-parser ")
                .field(reasoning_parser)
                .done(),
        );
    }
    lines.extend(serve);
    Ok(joined(&lines))
}

/// Collect names that follow a prefix and end at one of the requested delimiters.
fn names_between(source: &str, prefix: &str, after: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    let mut start = 0;
    while let Some(offset) = source[start..].find(prefix) {
        let position = start + offset;
        let body = position + prefix.len();
        let len = source[body..]
            .bytes()
            .take_while(|byte| byte.is_ascii_lowercase() || *byte == b'_')
            .count();
        let end = body + len;
        let delimiter = after
            .iter()
            .find(|suffix| len > 0 && source[end..].starts_with(**suffix));
        if let Some(delimiter) = delimiter {
            found.push(source[body..end].to_owned());
            start = end + delimiter.len();
        } else {
            // The prefix starts with ASCII, so this advances one character.
            start = position + 1;
        }
    }
    found
}

/// The `field` names `candidate.get("<field>")` of a text (`re.findall(r'candidate\.get\("([a-z_]+)"\)', text)`), in order of
/// appearance, repeats included.
pub fn consumed_fields(source: &str) -> Vec<String> {
    names_between(source, "candidate.get(\"", &["\")"])
}

/// The candidate fields the Rust trial owner reads, in order of appearance, repeats included: the accessor calls
/// `get(candidate, "<field>")` / `truthy(&candidate, "<field>")` (any call whose arguments start `candidate, "<field>"`) and the
/// field-to-flag tables `("<field>", "--<flag>")` / `("<field>", "VLLM_<NAME>=")` the trial iterates over with `get(candidate, key)`,
/// and the dictionary form `candidate.get("<field>")`.
pub fn rust_trial_consumed_fields(source: &str) -> Vec<String> {
    let mut found = names_between(source, "candidate, \"", &["\""]);
    found.extend(names_between(source, "(\"", &["\", \"--", "\", \"VLLM_"]));
    found.extend(names_between(source, "candidate.get(\"", &["\")"]));
    found
}

/// The parity check over the Rust trial owner's sources (`gen_recipe_set --check-parity`): the gaps of
/// [`rust_trial_consumed_fields`] of the joined text, sorted, never raised.
pub fn rust_trial_serve_knob_gaps(source: &str) -> Res<Vec<String>> {
    serve_knob_gaps(rust_trial_consumed_fields(source), false)
}

/// `assert_serve_knob_parity(run_trial_source, raise_on_gap=True)`: the fields the trial source reads from a candidate
/// (`candidate.get("<field>")`) that do not appear in the generated files when a probe value is given to them, sorted. With a
/// gap and `raise_on_gap` truthy, the `AssertionError` of the original; otherwise the gaps.
pub fn assert_serve_knob_parity(source: &Record, raise_on_gap: &Record) -> Res<Vec<String>> {
    let Record::String(source) = source else {
        return Err(Error::new(
            ErrorKind::Type,
            format!(
                "expected string or bytes-like object, got '{}'",
                source.type_name()
            ),
        ));
    };
    serve_knob_gaps(consumed_fields(&source.to_string()), truthy(raise_on_gap))
}

/// The fields of `consumed` that do not reach the generated files when a probe value is given to them, sorted (exempt fields
/// skipped). With a gap and `raise_on_gap` truthy, the original's `AssertionError`; otherwise the gaps.
fn serve_knob_gaps(mut consumed: Vec<String>, raise_on_gap: bool) -> Res<Vec<String>> {
    consumed.sort();
    consumed.dedup();
    let parsed = agent_runtime_support::serde_json::json!({"model_id": "probe/model"});
    let model = ServingModel::Report(ModelValue::Native(&parsed));
    let port = SINGLE_COMPOSE_CONTAINER_PORT.to_string();
    let name = String::from("probe");
    let mut gaps: Vec<String> = Vec::new();
    for field in consumed
        .iter()
        .filter(|field| !PARITY_EXEMPT.contains(&field.as_str()))
    {
        let probe = parity_probe(field);
        let mut candidate = Map::new();
        candidate.insert("id".into(), Value::from("probe"));
        candidate.insert(field.clone(), probe.clone());
        let mut recipe = project_candidate(&candidate);
        if field != "gpu_memory_utilization" {
            recipe.insert("gpu_memory_utilization".into(), Value::from(0.9));
        }
        let recipe = Value::Object(recipe);
        let knobs = ModelValue::Native(&recipe);
        let mut blob = render_yaml(model, Recipe::new(knobs), &port)?;
        blob.push_str(&render_sh(&name, knobs)?);
        // An object probe (`serve_flags`) reaches the files when every key and every value does.
        let needles: Vec<String> = match probe.as_object() {
            Some(map) => map
                .iter()
                .flat_map(|(k, v)| [k.clone(), ModelValue::Native(v).display_text()])
                .map(|text| text.to_lowercase())
                .collect(),
            None => vec![ModelValue::Native(&probe).display_text().to_lowercase()],
        };
        let haystack = blob.to_lowercase();
        if !needles.iter().all(|needle_text| haystack.contains(needle_text)) {
            gaps.push(field.to_string());
        }
    }
    if !gaps.is_empty() && raise_on_gap {
        let names: Vec<String> = gaps.iter().map(|text| text.to_owned()).collect();
        return Err(Error::new(
            ErrorKind::Assertion,
            format!(
                "serve 노브 파리티 위반 — run_trial 이 쓰는데 3종 세트에 도달하지 않는 필드: {}. 검증된 레시피와 배포된 레시피가 갈린다. SERVE_KNOB_KEYS/_build_yaml 에 추가하거나 _PARITY_EXEMPT 에 근거와 함께 등록하라.",
                names.join(", ")
            ),
        ));
    }
    Ok(gaps)
}

/// The build coordinates a stock image tag implies (see [`stock_build_coordinates`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildCoordinates {
    /// `BUILD_DOCKERFILE` (`Dockerfile` for the wheel track, `Dockerfile.source-build` for the source track).
    pub dockerfile: &'static str,
    /// The version identity key of the track: `VLLM_VERSION` (wheel) or `VLLM_REF` (source).
    pub version_key: &'static str,
    /// Its value: the tag's version (wheel) or `v<version>` (source).
    pub version_value: String,
}

/// The build coordinates a **stock** image tag implies under the image naming invariant `easy-vllm:{vllm}-cu{cuda}-{arch}-{track}`
/// (CLAUDE.md §이미지 네이밍): exactly the pair the multi smoke's track and version gates demand before a build
/// (`upstream-version-watch/scripts/multinode_serve_smoke.sh` §빌드 트랙 ↔ 이미지 태그 정합 · §버전 정합: wheel →
/// `BUILD_DOCKERFILE=Dockerfile` + `VLLM_VERSION=<ver>`; source → `BUILD_DOCKERFILE=Dockerfile.source-build` + `VLLM_REF=v<ver>`;
/// the version is the `[0-9][0-9.]*` piece the gate reads). Any other tag — a variant or fork suffix (`-source-sm12x`,
/// `-source-deps2`, `-source-fork<PR>`), a pre-release version, a foreign name — gives `None`: those coordinates live in
/// `policies/arch_variant_ledger.json` or with the person, not in the tag (plan_26111708 B L10).
pub fn stock_build_coordinates(image: &str) -> Option<BuildCoordinates> {
    let rest = image.strip_prefix("easy-vllm:")?;
    let parts: Vec<&str> = rest.split('-').collect();
    let [version, cuda, arch, track] = parts.as_slice() else {
        return None;
    };
    let version_ok = version.starts_with(|c: char| c.is_ascii_digit())
        && version.chars().all(|c| c.is_ascii_digit() || c == '.');
    let cuda_ok = cuda
        .strip_prefix("cu")
        .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()));
    let arch_ok = !arch.is_empty() && arch.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !(version_ok && cuda_ok && arch_ok) {
        return None;
    }
    match *track {
        "wheel" => Some(BuildCoordinates {
            dockerfile: "Dockerfile",
            version_key: "VLLM_VERSION",
            version_value: version.to_string(),
        }),
        "source" => Some(BuildCoordinates {
            dockerfile: "Dockerfile.source-build",
            version_key: "VLLM_REF",
            version_value: format!("v{version}"),
        }),
        _ => None,
    }
}

/// The arguments of `_build_env`.
pub struct EnvSettings<'a> {
    pub name: &'a Record,
    pub served_model_name: &'a Record,
    pub port: &'a Record,
    pub image: &'a Record,
    pub topology: &'a Record,
    pub vllm_version: &'a Record,
    pub build_dockerfile: &'a Record,
    /// The source track's version identity (`VLLM_REF` of the multi compose build args); `None` when not given
    /// (plan_26111708 B L10).
    pub vllm_ref: &'a Record,
}

pub(crate) struct Image {
    display: String,
    tag: Option<String>,
}

impl Image {
    pub(crate) fn from_text(text: &str) -> Option<Self> {
        (!text.is_empty()).then(|| Self {
            display: text.to_owned(),
            tag: Some(text.to_owned()),
        })
    }

    pub(crate) fn from_field(value: ModelValue<'_>) -> Option<Self> {
        value.is_truthy().then(|| Self {
            display: value.display_text(),
            tag: value
                .text()
                .and_then(|text| text.as_str().map(str::to_owned)),
        })
    }
}

pub(crate) struct Environment<'a> {
    pub name: &'a String,
    pub served_model_name: &'a String,
    pub host_port: &'a String,
    pub multi: bool,
    pub image: Option<&'a Image>,
    pub vllm_version: Option<&'a String>,
    pub build_dockerfile: Option<&'a String>,
    pub vllm_ref: Option<&'a String>,
    /// The host directory of the tiktoken encodings (`TIKTOKEN_HOST_PATH`, mounted at `/encodings`); `None` writes no line.
    pub tiktoken_host_path: Option<&'a String>,
}

/// The encoding file vLLM's gpt-oss harmony path reads from `TIKTOKEN_ENCODINGS_BASE`.
pub const HARMONY_ENCODING_FILE: &str = "o200k_base.tiktoken";

/// Whether a recipe serves through vLLM's gpt-oss harmony path: its parsers say so (`--reasoning-parser openai_gptoss`,
/// `--tool-call-parser openai`). That path reads the tiktoken encodings from `TIKTOKEN_ENCODINGS_BASE`; both compose
/// templates point it at `/encodings`, mounted from `TIKTOKEN_HOST_PATH`. The image does not bundle the encodings and a
/// runtime fetch is forbidden (references/kv-clamp.md §4), so such a recipe needs the host directory declared.
pub fn harmony_needs_tiktoken(reasoning_parser: Option<&str>, tool_call_parser: Option<&str>) -> bool {
    reasoning_parser == Some("openai_gptoss") || tool_call_parser == Some("openai")
}

/// What is wrong with the tiktoken host directory of a recipe (`None` = nothing). A harmony recipe without
/// `config.tiktoken_host_path`, or with one that does not hold [`HARMONY_ENCODING_FILE`], is refused before a trial or a
/// triplet exists: camp-26120915 served gpt-oss-20b with /health 200 while every chat answered 500 "invalid tiktoken vocab
/// file", because the env carried no host path and compose mounted its empty default.
pub fn tiktoken_host_path_problem(harmony: bool, host_path: Option<&str>) -> Option<String> {
    if !harmony {
        return None;
    }
    let Some(path) = host_path.filter(|p| !p.is_empty()) else {
        return Some(format!(
            "gpt-oss harmony 경로(reasoning_parser=openai_gptoss · tool_call_parser=openai)는 tiktoken 인코딩을 /encodings 에서 읽는데 config.tiktoken_host_path 가 없다 — 이미지에 번들되지 않고 런타임 fetch 는 금지다(references/kv-clamp.md §4). {HARMONY_ENCODING_FILE} 가 든 호스트 디렉터리를 config.tiktoken_host_path 로 선언하라"
        ));
    };
    let file = std::path::Path::new(path).join(HARMONY_ENCODING_FILE);
    (!file.is_file()).then(|| {
        format!(
            "config.tiktoken_host_path={path} 에 {HARMONY_ENCODING_FILE} 가 없다 — gpt-oss harmony 경로는 그 파일을 /encodings 에서 읽는다(references/kv-clamp.md §4)"
        )
    })
}

/// `_build_env(name, served_model_name, port, image=None, topology="single", vllm_version=None, build_dockerfile=None)`: the
/// text of `envs/.env.<name>`. The warnings the original writes to standard error while building are appended to `stderr`.
///
/// plan_26111708 B L10: the original's unconditional `TIKTOKEN_ENABLED=true` is no longer written — no model-specific ground
/// was found for it (vLLM 0.32.0 reads no `TIKTOKEN_*` variable itself), and both compose templates already set
/// `TIKTOKEN_ENCODINGS_BASE=/encodings` for the serving services (`docker-compose.single.template.yaml` `vllm-serve.environment`,
/// `docker-compose.multi.template.yaml` `vllm-master-serve.environment`). The generated `.sh` still honours the variable when a
/// person sets it. For multi, the build coordinates a stock `image` tag implies fill the keys that were not given explicitly
/// ([`stock_build_coordinates`], marked by a provenance comment line).
pub fn build_env(settings: &EnvSettings<'_>, stderr: &mut String) -> Res<String> {
    let optional_text = |value: &Record| truthy(value).then(|| display(value));
    Ok(render_env(
        &Environment {
            name: &display(settings.name),
            served_model_name: &display(settings.served_model_name),
            host_port: &display(settings.port),
            multi: settings.topology.text().and_then(|text| text.as_str()) == Some("multi"),
            image: Image::from_field(ModelValue::Wire(settings.image)).as_ref(),
            vllm_version: optional_text(settings.vllm_version).as_ref(),
            build_dockerfile: optional_text(settings.build_dockerfile).as_ref(),
            vllm_ref: optional_text(settings.vllm_ref).as_ref(),
            tiktoken_host_path: None,
        },
        stderr,
    ))
}

fn render_env(settings: &Environment<'_>, stderr: &mut String) -> String {
    let Environment {
        name,
        served_model_name,
        host_port,
        multi,
        image,
        vllm_version,
        build_dockerfile,
        vllm_ref,
        tiktoken_host_path,
    } = *settings;
    let mut lines: Vec<String> = Vec::new();
    let separator: String = format!("# {}", "═".repeat(69));
    lines.push(line(&separator));
    lines.push(
        Message::new()
            .lit("# vLLM 서버 환경 설정 — ")
            .text(name)
            .lit(" (vllm-recipe-explorer 생성)")
            .done(),
    );
    lines.push(line(&separator));
    lines.push(line(""));
    lines.push(line(
        "# ─────────────── 0) 프로젝트, 컨테이너, env파일 이름 ─────────────────────",
    ));
    lines.push(
        Message::new()
            .lit("COMPOSE_PROJECT_NAME=vllm_")
            .text(name)
            .lit("_project")
            .done(),
    );
    if multi {
        lines.push(
            Message::new()
                .lit("MASTER_CONTAINER_NAME=")
                .text(name)
                .lit("-master-container")
                .done(),
        );
        lines.push(
            Message::new()
                .lit("SLAVE_CONTAINER_NAME=")
                .text(name)
                .lit("-slave-container")
                .done(),
        );
    } else {
        lines.push(
            Message::new()
                .lit("CONTAINER_NAME=")
                .text(name)
                .lit("-serving-container")
                .done(),
        );
    }
    lines.push(line("VERSION=1.0.0"));
    lines.push(line("NVIDIA_VISIBLE_DEVICES=all"));
    lines.push(line(""));
    lines.push(line(
        "# ─────────────── 1) 외부 노출 설정 (docker-compose 포트매핑) ─────────────",
    ));
    lines.push(line("SERVING_IP=0.0.0.0"));
    lines.push(Message::new().lit("SERVING_PORT=").text(host_port).done());
    lines.push(line(""));
    lines.push(line(
        "# ─────────────── 2) LLM 서빙 설정 ─────────────────────────────────────",
    ));
    lines.push(
        Message::new()
            .lit("SERVING_MODEL_NAME=")
            .text(served_model_name)
            .done(),
    );
    lines.push(Message::new().lit("CONFIG_FILE=").text(name).done());
    if let Some(path) = tiktoken_host_path {
        lines.push(line("# gpt-oss harmony 경로의 tiktoken 인코딩 호스트 디렉터리(compose 가 /encodings 로 마운트 · config.tiktoken_host_path)"));
        lines.push(Message::new().lit("TIKTOKEN_HOST_PATH=").text(path).done());
    }
    lines.push(line(""));
    lines.push(line(
        "# ─────────────── 3) 컨테이너 이미지 (필수) ───────────────────────────",
    ));
    lines.push(line(
        "# 비우면 compose 가 낡은 기본값으로 조용히 폴백해 **다른 vLLM 버전을 측정**한다.",
    ));
    if let Some(image) = image {
        lines.push(Message::new().lit("IMAGE_TAG=").text(&image.display).done());
    } else {
        lines.push(line("# IMAGE_TAG=<미지정 — 반드시 채울 것>"));
        stderr.push_str("[gen_recipe_set] WARN: image 미지정 → env 에 IMAGE_TAG 를 쓰지 못했다. compose 가 낡은 기본 이미지로 폴백하므로 서빙 전에 직접 채워라.\n");
    }
    if multi {
        lines.push(line(""));
        lines.push(line(
            "# ─────────────── 4) 분산(멀티노드) 전용 ──────────────────────────────",
        ));
        let derived = image
            .and_then(|image| image.tag.as_deref())
            .and_then(stock_build_coordinates);
        let version_given = vllm_version.is_some() || vllm_ref.is_some();
        let mut derived_keys: Vec<&str> = Vec::new();
        if let Some(coords) = &derived {
            if build_dockerfile.is_none() {
                derived_keys.push("BUILD_DOCKERFILE");
            }
            if !version_given {
                derived_keys.push(coords.version_key);
            }
        }
        if !derived_keys.is_empty() {
            lines.push(line(&format!(
                "# 빌드 좌표 출처(IMAGE_TAG 파생 · 이미지 네이밍 불변식 easy-vllm:{{vllm}}-cu{{cuda}}-{{arch}}-{{track}} · multinode_serve_smoke 트랙/버전 게이트가 요구하는 짝 · plan_26111708 B L10): {}",
                derived_keys.join(", ")
            )));
        }
        if let Some(build_dockerfile) = build_dockerfile {
            lines.push(
                Message::new()
                    .lit("BUILD_DOCKERFILE=")
                    .text(build_dockerfile)
                    .done(),
            );
        } else if let Some(coords) = &derived {
            lines.push(line(&format!("BUILD_DOCKERFILE={}", coords.dockerfile)));
        } else {
            lines.push(line("# BUILD_DOCKERFILE=<미지정 — 반드시 채울 것>"));
            stderr
                .push_str("[gen_recipe_set] WARN: topology=multi 인데 build_dockerfile 미지정.\n");
        }
        if let Some(vllm_version) = vllm_version {
            lines.push(
                Message::new()
                    .lit("VLLM_VERSION=")
                    .text(vllm_version)
                    .done(),
            );
        }
        if let Some(vllm_ref) = vllm_ref {
            lines.push(Message::new().lit("VLLM_REF=").text(vllm_ref).done());
        }
        if !version_given {
            if let Some(coords) = &derived {
                lines.push(line(&format!(
                    "{}={}",
                    coords.version_key, coords.version_value
                )));
            } else {
                lines.push(line("# VLLM_VERSION=<미지정 — 반드시 채울 것>"));
                lines.push(line("# VLLM_REF=<미지정 — source 트랙이면 VLLM_VERSION 대신 이것이 이미지 정체성이다(compose multi 빌드 args)>"));
                stderr.push_str("[gen_recipe_set] WARN: topology=multi 인데 vllm_version 미지정 — 이미지 정체성 변수다(틀리면 다른 버전을 측정하고도 모른다).\n");
            }
        }
    }
    joined(&lines)
}

// ── the file system, as Python's `os` and `open` see it ──────────────────────────────────────────

/// Validate a path before filesystem operations.
pub fn native_path(path: &Path) -> Res<&Path> {
    crate::model_files::checked_path(path)
}

/// `posixpath.split(path)` over bytes, without collapsing separator spellings.
pub fn split_path(path: &Path) -> (&Path, &std::ffi::OsStr) {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    let cut = bytes.iter().rposition(|&b| b == b'/').map_or(0, |i| i + 1);
    let mut head = &bytes[..cut];
    if let Some(last) = head.iter().rposition(|&b| b != b'/') {
        head = &head[..=last];
    }
    (
        Path::new(std::ffi::OsStr::from_bytes(head)),
        std::ffi::OsStr::from_bytes(&bytes[cut..]),
    )
}

/// `os.makedirs(name, exist_ok=True)` with the default mode: the missing parents are created, a directory that is already
/// there is fine, anything else is the `OSError` of the failing `mkdir` (the path in the message is the one that failed).
pub fn makedirs(name: &Path) -> Res<()> {
    let (mut head, mut tail) = split_path(name);
    if tail.is_empty() {
        (head, tail) = split_path(head);
    }
    if !head.as_os_str().is_empty() && !tail.is_empty() && !exists(head) {
        match makedirs(head) {
            Ok(()) => {}
            Err(failure) if failure.kind() == ErrorKind::FileExists => {}
            Err(failure) => return Err(failure),
        }
        if tail == "." {
            return Ok(());
        }
    }
    let native = native_path(name)?;
    match std::fs::DirBuilder::new().mode(0o777).create(native) {
        Ok(()) => Ok(()),
        Err(error) => {
            if is_dir(name) {
                Ok(())
            } else {
                Err(os_failure(&error, Some(name)))
            }
        }
    }
}

/// `with open(path, mode, encoding="utf-8") as f: f.write(text)` for the modes `"w"` (create or truncate) and `"a"`
/// (create or append): the file is opened (and so created or truncated) first, then the text is encoded; an encoding
/// failure leaves the file as the open left it.
pub fn write_text(path: &Path, text: &str, append: bool) -> Res<()> {
    let native = native_path(path)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).mode(0o666);
    if append {
        options.append(true);
    } else {
        options.truncate(true);
    }
    let mut file = options
        .open(native)
        .map_err(|error| os_failure(&error, Some(path)))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.flush())
        .map_err(|error| os_failure(&error, None))
}

/// `generate(parsed, recipe, name, repo_root, port, served_model_name, force=False, topology="single", vllm_version=None,
/// build_dockerfile=None, image=None)`: the three files of a serving set; the paths of `[yaml, sh, env]`.
///
/// `port` is the host port (`SERVING_PORT` of the env); the yaml gets [`listen_port`] of it (plan_26111708 B L4).
pub struct Request<'a> {
    pub parsed: &'a Record,
    pub recipe: &'a Record,
    pub name: &'a Record,
    pub repo_root: &'a Record,
    pub port: &'a Record,
    pub served_model_name: &'a Record,
    pub force: &'a Record,
    pub topology: &'a Record,
    pub vllm_version: &'a Record,
    pub build_dockerfile: &'a Record,
    pub image: &'a Record,
    /// See [`EnvSettings::vllm_ref`].
    pub vllm_ref: &'a Record,
}

pub fn generate(request: &Request<'_>, stderr: &mut String) -> Res<Vec<PathBuf>> {
    let root = crate::model_files::model_path(ModelValue::Wire(request.repo_root), true)?;
    let name = display(request.name);
    write_triplet(&root, &name, truthy(request.force), || {
        Ok([
            build_yaml(
                request.parsed,
                request.recipe,
                &listen_port(request.topology, request.port),
            )?,
            build_sh(request.name, request.recipe)?,
            build_env(
                &EnvSettings {
                    name: request.name,
                    served_model_name: request.served_model_name,
                    port: request.port,
                    image: request.image,
                    topology: request.topology,
                    vllm_version: request.vllm_version,
                    build_dockerfile: request.build_dockerfile,
                    vllm_ref: request.vllm_ref,
                },
                stderr,
            )?,
        ])
    })
}

pub(crate) fn generate_triplet(
    model: ServingModel<'_>,
    recipe: Recipe<'_>,
    env: &Environment<'_>,
    root: &Path,
    force: bool,
    stderr: &mut String,
) -> Res<Vec<PathBuf>> {
    write_triplet(root, env.name, force, || {
        // Single compose maps the host port to a fixed container port. Multi uses host networking.
        let single_port = SINGLE_COMPOSE_CONTAINER_PORT.to_string();
        let listen_port = if env.multi {
            env.host_port
        } else {
            &single_port
        };
        let knobs = recipe.knobs;
        Ok([
            render_yaml(model, recipe, listen_port)?,
            render_sh(env.name, knobs)?,
            render_env(env, stderr),
        ])
    })
}

fn write_triplet(
    root: &Path,
    name: &str,
    force: bool,
    render: impl FnOnce() -> Res<[String; 3]>,
) -> Res<Vec<PathBuf>> {
    let configs_dir = join(root, line("configs"));
    let envs_dir = join(root, line("envs"));
    makedirs(&configs_dir)?;
    makedirs(&envs_dir)?;
    let mut yaml_name = name.to_owned();
    yaml_name.push_str(".yaml");
    let mut sh_name = name.to_owned();
    sh_name.push_str(".sh");
    let mut env_name = String::from(".env.");
    env_name.push_str(name);
    let yaml_path = join(&configs_dir, &yaml_name);
    let sh_path = join(&configs_dir, &sh_name);
    let env_path = join(&envs_dir, &env_name);
    let targets = [yaml_path, sh_path, env_path];
    if !force {
        let existing: Vec<_> = targets.iter().filter(|path| exists(path)).collect();
        if !existing.is_empty() {
            let mut message = String::from("이미 존재하는 파일(덮어쓰려면 --force): ");
            for (index, path) in existing.iter().enumerate() {
                if index > 0 {
                    message.push_str(", ");
                }
                message.push_str(&crate::model_files::os_display(path.as_os_str()));
            }
            return Err(Error::new(ErrorKind::FileExists, message));
        }
    }
    for (path, text) in targets.iter().zip(render()?) {
        write_text(path, &text, false)?;
    }
    if let Ok(native) = native_path(&targets[1]) {
        // `os.chmod` failures (an `OSError`) are the one error the original swallows.
        let _ = std::fs::set_permissions(native, std::fs::Permissions::from_mode(0o755));
    }
    Ok(Vec::from(targets))
}

/// `_load_json(path)`: `json.load(open(path, "r", encoding="utf-8"))`. (A path given as an integer would be a file descriptor
/// for `open`; that transport is not supported and is the `TypeError` of any non-path.)
pub fn load_json(path: &Record) -> Res<Record> {
    let path = crate::model_files::model_path(ModelValue::Wire(path), false)?;
    crate::model_files::read_model_json(&path).map(crate::model_files::ModelJson::into_record)
}

/// Whether the failure is an `OSError` of any class (what an `except OSError` catches).
pub fn is_os_failure(failure: &Error) -> bool {
    is_os_error(failure.kind())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation_record::string;

    fn repo_root() -> std::path::PathBuf {
        // `skills/vllm-recipe-explorer/rust/runtime` → the repository root.
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(4)
            .expect("repo root")
            .to_path_buf()
    }

    fn env_text(
        topology: &str,
        image: Record,
        version: Record,
        dockerfile: Record,
        vllm_ref: Record,
    ) -> (String, String) {
        let mut stderr = String::new();
        let text = build_env(
            &EnvSettings {
                name: &string("cell"),
                served_model_name: &string("served"),
                port: &integer(18080),
                image: &image,
                topology: &string(topology),
                vllm_version: &version,
                build_dockerfile: &dockerfile,
                vllm_ref: &vllm_ref,
            },
            &mut stderr,
        )
        .expect("env");
        (text, stderr)
    }

    /// plan_26111708 B L4: single listens on the compose container side, multi (host network) on the host port.
    #[test]
    fn the_yaml_port_is_the_listen_port_of_the_topology() {
        let host = integer(18080);
        assert_eq!(
            listen_port(&string("single"), &host),
            integer(SINGLE_COMPOSE_CONTAINER_PORT)
        );
        assert_eq!(
            listen_port(&string("other"), &host),
            integer(SINGLE_COMPOSE_CONTAINER_PORT)
        );
        assert_eq!(listen_port(&string("multi"), &host), host);
    }

    /// plan_26111708 B L4: the constant agrees with every tracked compose source of this checkout (one owner: the mapping).
    #[test]
    fn the_container_port_constant_matches_the_compose_mapping() {
        match compose_port_parity(&repo_root()) {
            Ok(seen) => assert!(
                seen.iter()
                    .any(|line| line.contains("docker-compose.single.template.yaml")),
                "{seen:?}"
            ),
            Err(problems) => panic!("compose 포트 파리티 위반: {problems:?}"),
        }
    }

    #[test]
    fn a_compose_that_disagrees_with_the_constant_is_named() {
        let mapped = "    ports:\n      - \"${SERVING_PORT:-8080}:9000\"\n";
        assert_eq!(single_serving_container_port(mapped), Ok(9000));
        assert!(
            single_serving_container_port("    ports:\n      - \"8081:8000\" # debug\n").is_err()
        );
        let two = format!("{mapped}{mapped}");
        assert!(single_serving_container_port(&two).is_err());
        assert!(single_serving_container_port("      - \"${SERVING_PORT:-8080}:abc\"\n").is_err());
        assert_eq!(multi_serving_host_network("  network_mode: host\n    environment:\n      SERVING_PORT: ${SERVING_PORT:-8080}\n"), Ok(()));
        assert!(multi_serving_host_network("  ipc: host\n").is_err());
        assert!(multi_serving_host_network(
            "  network_mode: host\n    ports:\n      - \"${SERVING_PORT:-8080}:8000\"\n"
        )
        .is_err());
    }

    /// plan_26111708 B L10: only a stock tag implies build coordinates (the multi smoke's gate pair).
    #[test]
    fn stock_tags_imply_the_gate_pair_and_variants_do_not() {
        let source =
            stock_build_coordinates("easy-vllm:0.32.0-cu133-aarch64-source").expect("stock source");
        assert_eq!(
            (
                source.dockerfile,
                source.version_key,
                source.version_value.as_str()
            ),
            ("Dockerfile.source-build", "VLLM_REF", "v0.32.0")
        );
        let wheel =
            stock_build_coordinates("easy-vllm:0.18.0-cu132-x86_64-wheel").expect("stock wheel");
        assert_eq!(
            (
                wheel.dockerfile,
                wheel.version_key,
                wheel.version_value.as_str()
            ),
            ("Dockerfile", "VLLM_VERSION", "0.18.0")
        );
        for tag in [
            "easy-vllm:0.32.0-cu133-aarch64-source-deps2",
            "easy-vllm:0.23.0-cu132-aarch64-source-sm12x",
            "easy-vllm:0.29.0rc6-cu133-aarch64-source",
            "easy-vllm:0.32.0-cu133-aarch64-nightly",
            "vllm-src-022:clean",
            "image:tag",
        ] {
            assert_eq!(stock_build_coordinates(tag), None, "{tag}");
        }
    }

    #[test]
    fn a_harmony_recipe_carries_its_tiktoken_host_directory_into_the_env() {
        let (name, served, port) = ("cell".to_owned(), "served".to_owned(), "18080".to_owned());
        let dir = std::env::temp_dir().join(format!("tiktoken-host-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.to_str().unwrap().to_owned();
        let env = |tiktoken_host_path| {
            render_env(
                &Environment {
                    name: &name,
                    served_model_name: &served,
                    host_port: &port,
                    multi: false,
                    image: None,
                    vllm_version: None,
                    build_dockerfile: None,
                    vllm_ref: None,
                    tiktoken_host_path,
                },
                &mut String::new(),
            )
        };
        assert!(env(Some(&path)).contains(&format!("\nTIKTOKEN_HOST_PATH={path}\n")));
        assert!(!env(None).contains("TIKTOKEN_HOST_PATH"));
        // the gate: harmony parsers need the directory and its o200k file; other parsers need nothing
        assert!(harmony_needs_tiktoken(Some("openai_gptoss"), None) && harmony_needs_tiktoken(None, Some("openai")));
        assert!(!harmony_needs_tiktoken(Some("qwen3"), Some("hermes")));
        assert!(tiktoken_host_path_problem(false, None).is_none());
        assert!(tiktoken_host_path_problem(true, None).unwrap().contains("config.tiktoken_host_path 가 없다"));
        assert!(tiktoken_host_path_problem(true, Some(&path)).unwrap().contains("o200k_base.tiktoken 가 없다"));
        std::fs::write(dir.join(HARMONY_ENCODING_FILE), b"x").unwrap();
        assert!(tiktoken_host_path_problem(true, Some(&path)).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_env_drops_the_unconditional_tiktoken_flag_and_keeps_the_host_port() {
        let (single, _) = env_text(
            "single",
            string("img:tag"),
            Record::Null,
            Record::Null,
            Record::Null,
        );
        assert!(!single.contains("TIKTOKEN_ENABLED"), "{single}");
        assert!(
            single.contains("\nSERVING_PORT=18080\n")
                && single.contains("\nCONTAINER_NAME=cell-serving-container\n")
        );
        assert!(!single.contains("MASTER_CONTAINER_NAME"));
    }

    #[test]
    fn a_multi_env_carries_the_master_slave_names_and_the_build_coordinates() {
        let (derived, warnings) = env_text(
            "multi",
            string("easy-vllm:0.32.0-cu133-aarch64-source"),
            Record::Null,
            Record::Null,
            Record::Null,
        );
        for line in [
            "MASTER_CONTAINER_NAME=cell-master-container",
            "SLAVE_CONTAINER_NAME=cell-slave-container",
            "BUILD_DOCKERFILE=Dockerfile.source-build",
            "VLLM_REF=v0.32.0",
            "SERVING_PORT=18080",
        ] {
            assert!(derived.lines().any(|l| l == line), "{line}\n{derived}");
        }
        assert!(
            derived.contains("빌드 좌표 출처(IMAGE_TAG 파생")
                && derived.contains("): BUILD_DOCKERFILE, VLLM_REF\n"),
            "{derived}"
        );
        assert!(
            !derived.contains("VLLM_VERSION=") && warnings.is_empty(),
            "{warnings}"
        );
        // explicit values win and are not marked as derived
        let (explicit, _) = env_text(
            "multi",
            string("easy-vllm:0.32.0-cu133-aarch64-source"),
            Record::Null,
            string("Dockerfile.source-build-deps2"),
            string("5df63a7203cdb9328d824a27b682e77c7b9928be"),
        );
        assert!(
            explicit.contains("\nBUILD_DOCKERFILE=Dockerfile.source-build-deps2\n")
                && explicit.contains("\nVLLM_REF=5df63a7203cdb9328d824a27b682e77c7b9928be\n")
        );
        assert!(!explicit.contains("빌드 좌표 출처"), "{explicit}");
        // a variant tag implies nothing: explicit placeholders and the warnings, never a guessed stock coordinate
        let (variant, warnings) = env_text(
            "multi",
            string("easy-vllm:0.32.0-cu133-aarch64-source-deps2"),
            Record::Null,
            Record::Null,
            Record::Null,
        );
        assert!(
            variant.contains("# BUILD_DOCKERFILE=<미지정")
                && variant.contains("# VLLM_REF=<미지정")
                && !variant.contains("\nVLLM_REF="),
            "{variant}"
        );
        assert!(
            warnings.contains("build_dockerfile 미지정")
                && warnings.contains("vllm_version 미지정"),
            "{warnings}"
        );
    }
}
