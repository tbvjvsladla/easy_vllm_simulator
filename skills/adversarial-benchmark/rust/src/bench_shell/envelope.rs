//! The two records of the max-model-len envelope walk: one level's result and the index of the whole walk.

use super::document::write_pretty;
use super::{Console, Context, Done};
use crate::campaign_record::CampaignRecord as JsonRecord;
use crate::dataset_prep::dump_failure;
use crate::guidellm::Failure;
use crate::lite_engine_log::decode_log_text;
use crate::repeat_text::native_text as cat;
use crate::sweep_meta_scan as scan;
use agent_runtime_support::decimal::int_from_code_points;
use agent_runtime_support::serde_json::Value;
use num_bigint::BigInt;
use std::path::Path;

fn int_of(text: &str) -> Result<BigInt, Failure> {
    int_from_code_points(text.chars().map(u32::from)).map_err(Failure::from)
}

/// `max-level`: one level's result as a JSON line (`ML`, `SE`, `ST` from the environment).
pub(super) fn max_level(context: &Context<'_>, console: &mut Console) -> Done {
    let length = int_of(&context.required("ML")?)?;
    let exit_status = int_of(&context.required("SE")?)?;
    let status = context.required("ST")?;
    let mut result = JsonRecord::object();
    result.set_record("max_model_len", JsonRecord::from_integer(length));
    result.set_record("serve_smoke_exit", JsonRecord::from_integer(exit_status));
    result.set_record("status", JsonRecord::from_text(status));
    let shown = result.dumps_compact().map_err(dump_failure)?;
    console.print_json(shown);
    Ok(())
}

/// `open(path, encoding="utf-8", errors="replace").read()`, or nothing for any `OSError`.
fn read_text(path: &Path) -> Vec<char> {
    match crate::pyfs::read_bytes(path) {
        Ok(bytes) => decode_log_text(&bytes),
        Err(_) => Vec::new(),
    }
}

/// A declared value of the config or manifest text, `"NA"`-style fallback applied by the caller.
fn declared(text: &[char], key: &str) -> Option<String> {
    scan::grep_yaml(text, key).filter(|value| !value.is_empty())
}

fn or_text(value: Option<String>, default: &str) -> String {
    value.unwrap_or_else(|| default.to_owned())
}

/// One level's recorded result, or the `safe` default when the level directory has no readable result.
fn level_result(max_dir: &Path, level: &BigInt) -> Result<JsonRecord, Failure> {
    let path = max_dir.join(format!("level_{level}")).join("result.json");
    match JsonRecord::load_path(&path)? {
        Some(result) => Ok(result),
        None => {
            let mut standard = JsonRecord::object();
            standard.set_record("max_model_len", JsonRecord::from_integer(level.clone()));
            standard.set("status", "safe".into());
            Ok(standard)
        }
    }
}

/// `int(os.environ[name]) if os.environ.get(name) else None`.
fn optional_count(context: &Context<'_>, name: &str) -> Result<JsonRecord, Failure> {
    match context.non_empty(name)? {
        Some(text) => Ok(JsonRecord::from_integer(int_of(&text)?)),
        None => Ok(JsonRecord::NULL),
    }
}

/// `max-index`: the index of the walk (`max_index.json` in `MAXDIR`) and one summary line.
pub(super) fn max_index(context: &Context<'_>, console: &mut Console) -> Done {
    // The original put the scripts directory on its import path first; the variable stays required.
    context.required_path("SDIR")?;
    let config = context.required("CONFIG")?;
    let topology = context.required("TOPO")?;
    let max_dir = context.required_path("MAXDIR")?;
    let manifest = read_text(&context.required_path("MANIFEST")?);
    let serve_config = read_text(&context.required_path("CFGYAML")?);
    let gpu = or_text(declared(&manifest, "gpu_model"), "NA");
    let gpu_key = crate::bench_naming::gpu_key_text(&gpu);
    // No engine log exists for the walk itself: a declaration, then the image tag of the envfile. A config yaml comment
    // is prose and not a source (plan_26120817 D5). The origin is recorded beside the value.
    let image_tag = context
        .non_empty("EF")?
        .map(|path| read_text(Path::new(&path)))
        .and_then(|env_text| scan::grep_env(&env_text, "IMAGE_TAG"))
        .and_then(|tag| scan::image_line_version(&tag.chars().collect::<Vec<_>>()));
    let (vllm, vllm_source) = match (context.non_empty("EASY_VLLM_VERSION")?, image_tag) {
        (Some(version), _) => (version, "declared(env EASY_VLLM_VERSION)"),
        (None, Some(version)) => (version, "derived(envfile IMAGE_TAG easy-vllm:<version>)"),
        (None, None) => ("NA".to_owned(), "absent(env·envfile 모두)"),
    };
    // An undeclared size is vLLM's own default (1); the record says which it is (plan_26120817 D5).
    let (tensor_parallel, tensor_parallel_source) = match declared(&serve_config, "tensor-parallel-size") {
        Some(size) => (size, "declared(config yaml)"),
        None => ("1".to_owned(), "defaulted(config yaml 미선언 → vLLM 기본 1)"),
    };
    let mut levels: Vec<BigInt> = Vec::new();
    for word in context
        .variable("SAFE_LEVELS")?
        .unwrap_or_default()
        .split_whitespace()
    {
        levels.push(int_of(word)?);
    }
    levels.sort();
    let mut safe_levels = Vec::new();
    for level in &levels {
        safe_levels.push(level_result(&max_dir, level)?);
    }
    let truncation = read_text(&max_dir.join("truncation.log"));
    let truncated: Vec<_> = scan::split_lines(&truncation)
        .iter()
        .map(|line| scan::to_string(line))
        .map(|line| line.trim_matches(|c: char| c.is_whitespace()).to_string())
        .filter(|line| line.contains("unsafe") || line.contains("skip") || line.contains("미구현"))
        .map(Value::String)
        .collect();
    let generated = (context.clock)();
    let mut meta = JsonRecord::object();
    for (key, text) in [
        ("model", config.clone()),
        ("gpu_model", gpu),
        ("gpu_key", gpu_key),
        ("vllm_version", vllm),
        ("vllm_version_source", vllm_source.to_owned()),
        ("topology", topology.clone()),
        ("tensor_parallel_size", tensor_parallel),
        ("tensor_parallel_size_source", tensor_parallel_source.to_owned()),
        (
            "driver_version",
            or_text(declared(&manifest, "driver_version"), "NA"),
        ),
        (
            "quantization",
            or_text(declared(&serve_config, "quantization"), "NA"),
        ),
        (
            "moe_backend",
            or_text(declared(&serve_config, "moe-backend"), "NA"),
        ),
    ] {
        meta.set_record(key, JsonRecord::from_text(text));
    }
    meta.set("image_tag", "NA".into());
    let ceiling = optional_count(context, "SAFE_CEIL")?;
    let original = optional_count(context, "ORIG_LEN")?;
    let (level_count, truncated_count) = (safe_levels.len(), truncated.len());
    let ceiling_text = ceiling.value().display_text();
    let mut index = JsonRecord::object();
    index.set_record("config", JsonRecord::from_text(config));
    index.set_record("topology", JsonRecord::from_text(topology));
    index.set("axis", "max-model-len".into());
    index.set("generated_utc", generated.into());
    index.set_record("safe_ceiling_max_model_len", ceiling);
    index.set_record("original_max_model_len", original);
    index.set_record("meta", meta);
    index.set_record("safe_levels", JsonRecord::array(safe_levels));
    index.set("truncated", Value::Array(truncated));
    let output = max_dir.join("max_index.json");
    write_pretty(&output, &index, false)?;
    console.print_path(
        "[max_envelope] max_index.json → ",
        &output,
        &cat!(
            " (안전상한 max-model-len=",
            ceiling_text,
            " · 안전레벨 ",
            level_count.to_string(),
            " · 절삭 ",
            truncated_count.to_string(),
            ")"
        ),
    );
    Ok(())
}
