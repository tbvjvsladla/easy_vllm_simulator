//! Tag names: `hint/<vllm>/<model>/<arch>/q<quant>-len<n>-kv<dtype>[-t<time>]`.

use std::sync::LazyLock;

use fancy_regex::Regex;
use role_contract::repo_input::RepoInput;

use crate::record::{Cell, Record};
use crate::{fail, read_json, Result, Value};

const VOCAB_REL: &str = RepoInput::runtime("hints/vocab.json").rel;
const RELEASE: &str = r"\d+\.\d+\.\d+(?:\.\d+)?(?:[a-z]+\d+)?(?:\.post\d+)?";

fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the patterns in this module are constants")
}

static VLLM_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    compile(r"^v?(\d+\.\d+\.\d+(?:rc\d+|\.post\d+)?)(?:.*?[-+]?g([0-9a-f]{4,40}))?")
});
static VLLM_SEGMENT: LazyLock<Regex> =
    LazyLock::new(|| compile(&format!("^{RELEASE}(?:-g[0-9a-f]{{12}})?$")));
static MODEL: LazyLock<Regex> = LazyLock::new(|| compile(r"^[a-z0-9][a-z0-9._-]*$"));
static ARCH_LIKE: LazyLock<Regex> = LazyLock::new(|| compile(r"^[^-]+-\d+g\d+n(?:-|$)"));
static ARCH: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"^[a-z0-9]+-[1-9]\d*g([1-9]\d*)n-(main|sub|cluster)-(?:native|sim-[a-z0-9]+)(?:-[a-z0-9]+)?$",
    )
});
static LEGACY_NODE: LazyLock<Regex> =
    LazyLock::new(|| compile(r"^[a-z0-9]+-(?:main|sub|cluster)-[a-z0-9][a-z0-9-]*$"));
static LEGACY: LazyLock<Regex> =
    LazyLock::new(|| compile(r"^[a-z0-9]+-(?!main-|sub-|cluster-)[a-z0-9][a-z0-9-]*$"));
static RECIPE: LazyLock<Regex> =
    LazyLock::new(|| compile(r"^q[a-z0-9]+-len[1-9]\d*-kv[a-z0-9]+(?:-[a-z0-9]{1,24})*$"));
static RECIPE_V6: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"^q[a-z0-9]+-len[1-9]\d*-kv[a-z0-9]+-ple[a-z0-9]+-spec(?:[1-9]\d*|off)-(?:graph|eager)$",
    )
});

fn is(pattern: &Regex, text: &str) -> bool {
    pattern.is_match(text).unwrap_or(false)
}

/// The grammar generation of a published tag name.
pub fn grammar(tag: &str) -> &'static str {
    let parts: Vec<&str> = tag.split('/').collect();
    if parts.first() != Some(&"hint") || parts.iter().any(|p| p.is_empty()) {
        return "unknown";
    }
    let [_, vllm, model, arch, recipe] = parts[..] else {
        return if parts.len() == 4 {
            "legacy-4seg"
        } else {
            "unknown"
        };
    };
    let arch_ok = ARCH.captures(arch).ok().flatten().is_some_and(|c| {
        let nodes: u32 = c.get(1).and_then(|n| n.as_str().parse().ok()).unwrap_or(0);
        (c.get(2).map(|r| r.as_str()) == Some("cluster")) == (nodes >= 2)
    });
    if is(&VLLM_SEGMENT, vllm) && is(&MODEL, model) && arch_ok && is(&RECIPE, recipe) {
        if is(&RECIPE_V6, recipe) {
            "v6"
        } else {
            "v7"
        }
    } else if is(&ARCH_LIKE, arch) {
        "unknown"
    } else if is(&LEGACY_NODE, arch) {
        "legacy-5seg-node"
    } else if is(&LEGACY, arch) {
        "legacy-5seg"
    } else {
        "unknown"
    }
}

/// A derived tag name and what was read to build it.
pub struct Name {
    pub tag: String,
    pub vllm: String,
    pub model: String,
    pub hw: String,
    /// Words that are not in `hints/vocab.json`.
    pub new_words: Vec<String>,
}

struct Vocab {
    table: Value,
    new_words: Vec<String>,
}

impl Vocab {
    fn word(&mut self, axis: &str, raw: &str) -> String {
        let norm = |s: &str| {
            s.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        };
        let wanted = norm(raw);
        let known = self.table[axis].as_object().and_then(|words| {
            words.iter().find_map(|(word, texts)| {
                let listed = texts.as_array()?.iter().filter_map(Value::as_str);
                listed
                    .into_iter()
                    .any(|t| norm(t) == wanted)
                    .then(|| word.clone())
            })
        });
        known.unwrap_or_else(|| {
            let word: String = wanted.chars().filter(char::is_ascii_alphanumeric).collect();
            let word = if word.is_empty() {
                "unknown".to_owned()
            } else {
                word
            };
            self.new_words.push(format!("{axis}={word}"));
            word
        })
    }
}

/// `key=value` of the engine start line.
fn engine_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line.split(&format!(" {key}=")).nth(1)?;
    let value = rest.split(',').next()?.trim_matches('\'');
    (value != "None").then_some(value)
}

/// The checkpoint folder on this host for a serving yaml `model` path.
pub fn checkpoint(cell: &Cell, model: &str) -> std::path::PathBuf {
    let vars = cell.vars();
    let host = |key: &str| vars.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    for (mount, key) in [
        ("/app/models/", "NAS_MODEL_PATH"),
        ("/app/quant_models/", "QUANT_MODEL_PATH"),
    ] {
        if let (Some(rest), Some(root)) = (model.strip_prefix(mount), host(key)) {
            return std::path::Path::new(&root).join(rest);
        }
    }
    model.into()
}

fn checkpoint_quant(folder: &std::path::Path) -> Option<String> {
    let config = read_json(&folder.join("config.json")).ok();
    let hf = read_json(&folder.join("hf_quant_config.json")).ok();
    if let Some(algo) = hf
        .as_ref()
        .and_then(|v| v["quantization"]["quant_algo"].as_str())
    {
        return Some(algo.to_owned());
    }
    let config = config?;
    let quant = &config["quantization_config"];
    if quant.is_null() {
        return Some("none".to_owned());
    }
    match (quant["quant_method"].as_str(), quant["format"].as_str()) {
        (Some("compressed-tensors"), Some(format)) => Some(format!("compressed-tensors:{format}")),
        (method, _) => method.map(str::to_owned),
    }
}

/// The vLLM version of the cell: resolved values, then the env, then the engine log.
pub fn vllm_version(cell: &Cell, engine: Option<&str>) -> Option<String> {
    let resolved = read_json(&cell.dir.join("resolved.json")).ok();
    let vars = cell.vars();
    let var = |key: &str| vars.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let logged = engine.and_then(|l| {
        l.split("LLM engine (")
            .nth(1)?
            .split(')')
            .next()
            .map(str::to_owned)
    });
    resolved
        .and_then(|r| r["vllm_version"].as_str().map(str::to_owned))
        .or_else(|| var("VLLM_VERSION"))
        .or_else(|| var("VLLM_REF"))
        .or(logged)
}

fn segment(version: &str) -> Result<String> {
    let found = VLLM_VERSION.captures(version).ok().flatten();
    let Some(release) = found.as_ref().and_then(|c| c.get(1)) else {
        return fail(format!("vLLM 버전을 읽지 못했습니다: {version}"));
    };
    let commit = found.as_ref().and_then(|c| c.get(2)).map(|g| g.as_str());
    Ok(match commit {
        Some(sha) => format!("{}-g{}", release.as_str(), &sha[..sha.len().min(12)]),
        None => release.as_str().to_owned(),
    })
}

/// Derives the name of a cell from its files and the record it is based on.
///
/// # Errors
/// When the vocabulary, the manifest, the model or the vLLM version cannot be read.
pub fn derive(cell: &Cell, record: &Record, serving: &Value, manifest: &Value) -> Result<Name> {
    let mut vocab = Vocab {
        table: read_json(&cell.repo.join(VOCAB_REL))?,
        new_words: Vec::new(),
    };
    let engine = cell.engine_line(record);
    let engine = engine.as_deref();
    let version = vllm_version(cell, engine);
    let Some(version) = version else {
        return fail("vLLM 버전을 어디서도 읽지 못했습니다(resolved.json, env, 엔진 로그).");
    };
    let vllm = segment(&version)?;
    let Some(model_path) = serving["model"].as_str() else {
        return fail(format!(
            "configs/{}.yaml 에 model 이 없습니다.",
            cell.config
        ));
    };
    let last = model_path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    let model: String = last
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
        .collect();
    let Some(gpu) = manifest["gpu_model"].as_str() else {
        return fail("manifest.yaml 에 gpu_model 이 없습니다.");
    };
    let hw = vocab.word("hw", gpu);
    let gpus = manifest["gpus_per_node"].as_u64().unwrap_or(1);
    let (nodes, role) = if cell.topology == "multi" {
        (2, "cluster")
    } else {
        (1, manifest["self_role"].as_str().unwrap_or("main"))
    };
    let target = match manifest["target_gpu"]["gpu_model"].as_str() {
        Some(other) if other != gpu => format!("sim-{}", vocab.word("hw", other)),
        _ => "native".to_owned(),
    };
    let bare = if cell.plane == "venv" { "-bare" } else { "" };

    // The weights as served: a quantized checkpoint names its own format; an unquantized one ("none") names the
    // quantization the engine applied while loading (`quantization: fp8` in the yaml, or the start line), and only
    // then the stored precision. Letting a bare "none" win named an online-FP8 serving `qbf16`
    // (camp-26123121 MiniCPM-o-5_5 · the receiver would have read a BF16 recipe).
    let engine_quant = engine.and_then(|line| {
        engine_value(line, "quantization").map(|q| q.trim_start_matches("gpt_oss_").to_owned())
    });
    let engine_dtype = engine.and_then(|line| {
        let dtype = engine_value(line, "dtype")?;
        (dtype == "torch.bfloat16").then(|| "none".to_owned())
    });
    let online_quant = serving["quantization"]
        .as_str()
        .filter(|q| !q.is_empty() && *q != "none")
        .map(str::to_owned)
        .or(engine_quant);
    let stored_quant = checkpoint_quant(&checkpoint(cell, model_path));
    let served_quant = match stored_quant {
        Some(stored) if stored != "none" => Some(stored),
        stored => online_quant.or(stored).or(engine_dtype),
    };
    let quant = match served_quant {
        Some(raw) => vocab.word("quant", &raw),
        None => vocab.word("quant", "unknown"),
    };
    let length = serving["max-model-len"]
        .as_u64()
        .or_else(|| engine.and_then(|l| engine_value(l, "max_seq_len")?.parse().ok()));
    let Some(length) = length else {
        return fail("max-model-len 을 읽지 못했습니다.");
    };
    let kv = vocab.word("kv", serving["kv-cache-dtype"].as_str().unwrap_or("auto"));

    let tag = format!("hint/{vllm}/{model}/{hw}-{gpus}g{nodes}n-{role}-{target}{bare}/q{quant}-len{length}-kv{kv}");
    if grammar(&tag) != "v7" {
        return fail(format!("만든 이름이 문법에 맞지 않습니다: {tag}"));
    }
    Ok(Name {
        tag,
        vllm,
        model,
        hw: gpu.to_owned(),
        new_words: vocab.new_words,
    })
}
