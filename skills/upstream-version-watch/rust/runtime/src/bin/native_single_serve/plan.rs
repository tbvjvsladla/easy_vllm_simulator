use super::*;
use agent_runtime_support::yaml;
use role_contract::build_method::{BuildMethod, ManifestPolicy};
use std::collections::BTreeMap;
use upstream_runtime::native_multinode::{CACHE_DIRS, WHEEL_ACCEPT_REL};

type Env = BTreeMap<String, String>;

pub(super) struct Input {
    pub repo: PathBuf,
    pub campaign: String,
    pub cell: String,
    pub node: String,
    pub image: String,
    pub model: String,
    pub port: u16,
    pub client: PathBuf,
    pub config: Value,
    pub model_path: String,
    pub session: PathBuf,
    pub required: u64,
    /// The node's protected MemAvailable floor: manifest `host_safety.mem_floor_mib` (plan_26120817 D12 · no default).
    pub host_floor: u64,
    pub tp: u64,
    pub ttl: u64,
    pub ready: u64,
    pub declare: Vec<String>,
    pub env: Env,
    pub argv: Vec<String>,
    pub files: Vec<(PathBuf, Vec<u8>)>,
}

impl Input {
    pub fn unchanged(&self) -> io::Result<()> {
        for (path, approved) in &self.files {
            need(
                fs::read(path)? == *approved,
                "materialized inputs changed during admission",
            )?;
        }
        Ok(())
    }

    pub fn node_dir(&self) -> PathBuf {
        self.repo.join("docs/logs").join(&self.node)
    }

    pub fn scoped_env(&self, run: &Path) -> Env {
        let mut env = self.env.clone();
        for (key, relative) in CACHE_DIRS {
            env.insert(
                key.into(),
                run.join(relative).to_string_lossy().into_owned(),
            );
        }
        env.insert(
            "TMPDIR".into(),
            run.join("tmp").to_string_lossy().into_owned(),
        );
        env.insert(
            "PATH".into(),
            format!("{}:{PATH}", self.client.parent().unwrap().display()),
        );
        for key in [
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
            "VLLM_NO_USAGE_STATS",
            "DO_NOT_TRACK",
            "PYTHONNOUSERSITE",
            "PIP_NO_INDEX",
        ] {
            env.insert(key.into(), "1".into());
        }
        env.insert("VLLM_HOST_IP".into(), "127.0.0.1".into());
        env
    }
}

fn read_env(text: &str) -> io::Result<Env> {
    let mut env = Env::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| fail("invalid materialized env entry"))?;
        need(
            !key.is_empty()
                && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && !value.contains(['\t', '\r', '\0']),
            "invalid materialized env entry",
        )?;
        need(
            env.insert(key.into(), value.into()).is_none(),
            "duplicate materialized env key",
        )?;
    }
    Ok(env)
}

fn literal(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/,+-".contains(&b))
}

fn recipe_env(key: &str, value: &str) -> io::Result<()> {
    need(
        matches!(
            key,
            "VLLM_ATTENTION_BACKEND"
                | "VLLM_PLE_MMAP"
                | "VLLM_USE_FLASHINFER_MOE_FP8"
                | "VLLM_USE_DEEP_GEMM"
                | "VLLM_USE_FLASHINFER_MOE_FP4"
                | "CUDA_VISIBLE_DEVICES"
                | "MAX_JOBS"
                | "OMP_NUM_THREADS"
        ) && literal(value),
        "unsupported Native serving environment entry",
    )
}

// Consume the generated triplet's fixed runner form as data. Each optional flag has
// the same spelling and literal value the recipe generator would give to vLLM.
fn runner(text: &str, env: &mut Env) -> io::Result<Vec<String>> {
    let mut serve = None;
    let flattened = text.replace("\\\n", " ");
    for line in flattened
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        match line {
            "if [ \"$TIKTOKEN_ENABLED\" = \"true\" ]; then"
            | "export TIKTOKEN_ENCODINGS_BASE=/encodings"
            | "export TIKTOKEN_RS_CACHE_DIR=/encodings"
            | "fi"
            | "if [ -f /app/configs/arm_patch.sh ]; then source /app/configs/arm_patch.sh; fi"
            | "set -euo pipefail" => (),
            line if line.starts_with("export ") && serve.is_none() => {
                let (key, value) = line[7..]
                    .split_once('=')
                    .ok_or_else(|| fail("invalid runner export"))?;
                recipe_env(key, value)?;
                env.insert(key.into(), value.into());
            }
            line if serve.is_none() => {
                let parts: Vec<_> = line.split_whitespace().collect();
                let ["vllm", "serve", "--config", "\"/app/configs/${CONFIG_FILE}.yaml\"", "--served-model-name", "\"$SERVING_MODEL_NAME\"", rest @ ..] =
                    parts.as_slice()
                else {
                    return Err(fail("unsupported Native triplet runner form"));
                };
                serve = Some(runner_flags(rest)?);
            }
            _ => return Err(fail("unexpected command in serving triplet")),
        }
    }
    serve.ok_or_else(|| fail("serving triplet has no generated vLLM command"))
}

fn runner_flags(mut parts: &[&str]) -> io::Result<Vec<String>> {
    let mut args: Vec<String> = Vec::new();
    while let [flag, tail @ ..] = parts {
        need(
            !args.iter().any(|arg| arg == flag),
            "duplicate Native runner flag",
        )?;
        args.push((*flag).into());
        parts = match (*flag, tail) {
            ("--enable-auto-tool-choice", _) => tail,
            ("--tool-call-parser" | "--reasoning-parser", [value, tail @ ..])
                if literal(value) && !value.starts_with('-') =>
            {
                args.push((*value).into());
                tail
            }
            _ => return Err(fail("unsupported Native runner argument")),
        };
    }
    Ok(args)
}

fn approved_prep(
    repo: &Path,
    venv: &Path,
    image: &str,
    source_role: &str,
) -> io::Result<(PathBuf, Env, Vec<(PathBuf, Vec<u8>)>)> {
    need(
        venv.is_absolute()
            && fs::canonicalize(venv)? == venv
            && venv.file_name().is_some_and(|name| name == "venv"),
        "provide the canonical D28 prepared venv directory",
    )?;
    let client = venv.join("bin/vllm");
    need(
        owned_file(&client)?.mode() & 0o100 != 0,
        "prepared vLLM is not executable",
    )?;
    let prep = venv
        .parent()
        .ok_or_else(|| fail("missing preparation directory"))?;
    for dir in [prep, venv, &venv.join("bin")] {
        let mode = fs::metadata(dir)?;
        need(
            mode.is_dir() && mode.uid() == uid() && mode.mode() & 0o022 == 0,
            "prepared venv directories must be controlled by the serving user",
        )?;
    }
    let receipt = prep.join("wheelhouse-verify.json");
    need(
        owned_file(&receipt)?.mode() & 0o077 == 0,
        "D28 preparation report must be private",
    )?;
    let accept_path = repo.join(WHEEL_ACCEPT_REL);
    let bytes = fs::read(&receipt)?;
    let approval = fs::read(&accept_path)?;
    let report = parse_json(&bytes)?;
    need(
        report["kind"] == "native_wheelhouse_verify"
            && report["schema_version"] == 1
            && report["verdict"] == "PASS"
            && report["diagnostic_only"] == false
            && report["installer"] == "uv"
            && report["venv"]
                .as_str()
                .is_some_and(|p| Path::new(p) == venv)
            && ["installed_set", "ldd", "import_cuda", "installed_abi"]
                .iter()
                .all(|gate| report["gates"][gate]["result"] == "PASS")
            && report["accept"]["image_tag"] == image
            && report["accept"]["image_node"] == source_role,
        "D28 preparation does not match the installed role, exact approved source and verified ABI",
    )?;
    let id = field(&report["accept"], "image_id")?;
    let accept = parse_json(&approval)?;
    need(
        accept["images"].as_array().is_some_and(|images| {
            images
                .iter()
                .filter(|row| row["node"] == source_role && row["tag"] == image && row["id"] == id)
                .count()
                == 1
        }),
        "prepared source is outside current upstream approval",
    )?;
    let stage = repo.join(native_install::INSTALL).join("wheelhouse");
    need(
        fs::canonicalize(&stage)? == stage
            && stage.is_dir()
            && report["wheelhouse_dir"].as_str().map(Path::new) == Some(stage.as_path()),
        "D28 preparation report must name the installed stage",
    )?;
    let cuda = stage.join("runtime-lib/cuda");
    let mut env = Env::new();
    let environment = report["env"]
        .as_object()
        .ok_or_else(|| fail("D28 runtime environment missing"))?;
    for (name, _) in environment {
        let value = field(&report["env"], name)?;
        let paths: Vec<_> = if name == "LD_LIBRARY_PATH" {
            value.split(':').collect()
        } else {
            vec![value]
        };
        need(
            matches!(
                name.as_str(),
                "LD_LIBRARY_PATH" | "CUDA_HOME" | "TRITON_PTXAS_PATH"
            ) && paths.iter().all(|entry| {
                let path = Path::new(entry);
                path.is_absolute()
                    && fs::canonicalize(path).is_ok_and(|resolved| match name.as_str() {
                        "CUDA_HOME" => path == cuda && resolved == cuda && resolved.is_dir(),
                        "TRITON_PTXAS_PATH" => {
                            path.starts_with(cuda.join("bin"))
                                && resolved.starts_with(cuda.join("bin"))
                                && cuda
                                    .join("bin/ptxas")
                                    .canonicalize()
                                    .is_ok_and(|ptxas| ptxas == resolved)
                                && resolved
                                    .metadata()
                                    .is_ok_and(|meta| meta.is_file() && meta.mode() & 0o111 != 0)
                        }
                        _ => {
                            (resolved.starts_with(&stage) || resolved.starts_with(venv))
                                && resolved.is_dir()
                        }
                    })
            }),
            "unavailable or unapproved D28 runtime library path",
        )?;
        env.insert(name.clone(), value.into());
    }
    Ok((client, env, vec![(receipt, bytes), (accept_path, approval)]))
}

fn single_role(manifest: &Value) -> io::Result<&str> {
    match manifest.get("self_role") {
        None => Ok("main"),
        Some(role) if role == "main" => Ok("main"),
        Some(role) if role == "sub" => Ok("sub"),
        _ => Err(fail("unsupported installed role for single Native serving")),
    }
}

fn number(value: &str, min: u64, max: u64, label: &str) -> io::Result<u64> {
    value
        .parse()
        .ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| fail(format!("invalid {label}")))
}

fn emitted<'a>(out: &'a str, label: &str) -> io::Result<&'a str> {
    let prefix = format!("[NAS-check] {label} ");
    let mut rows = out.lines().filter_map(|row| row.strip_prefix(&prefix));
    let value = rows
        .next()
        .ok_or_else(|| fail(format!("model gate did not emit {label}")))?;
    need(rows.next().is_none(), "duplicate model gate output")?;
    Ok(value)
}

fn gate_field<'a>(row: &'a str, name: &str) -> io::Result<&'a str> {
    let prefix = format!("{name}=");
    row.split_whitespace()
        .find_map(|token| token.strip_prefix(&prefix))
        .ok_or_else(|| fail(format!("model gate did not provide {name}")))
}

fn memory_total() -> io::Result<u64> {
    let text = fs::read_to_string("/proc/meminfo")?;
    let kib = text
        .lines()
        .find_map(|row| row.strip_prefix("MemTotal:"))
        .and_then(|row| row.split_whitespace().next())
        .ok_or_else(|| fail("MemTotal unavailable"))?;
    Ok(number(kib, 1024, i64::MAX as u64, "MemTotal")? / 1024)
}

fn model_root<'a>(
    path: &str,
    root: &'a Env,
    manifest: &Value,
) -> io::Result<(&'a str, &'static str)> {
    let (key, field_name) = if path.starts_with("/app/models/") {
        ("NAS_MODEL_PATH", "nas_model_path")
    } else if path.starts_with("/app/quant_models/") {
        ("QUANT_MODEL_PATH", "quant_model_path")
    } else {
        return Err(fail(
            "single Native requires a model under the materialized NAS or quant mount",
        ));
    };
    let value = root
        .get(key)
        .ok_or_else(|| fail("materialized model root is missing"))?;
    // plan_26121209 F1: the NAS mount of a CUSTOM node is its one registered model-root space.
    let declared = if key == "NAS_MODEL_PATH" {
        role_contract::space_ledger::model_mount_root(manifest).map_err(fail)?.0
    } else {
        manifest[field_name].as_str().unwrap_or("").to_string()
    };
    need(
        Path::new(value).is_absolute() && declared == *value,
        "materialized model root is stale against the installed manifest",
    )?;
    Ok((value, key))
}

fn text_input(path: &Path) -> io::Result<String> {
    need(
        fs::symlink_metadata(path)?.is_file() && fs::canonicalize(path)? == path,
        "materialized input must be a canonical regular file",
    )?;
    fs::read_to_string(path)
}

fn tool(bin: &Path) -> io::Result<()> {
    use std::io::Read;
    let mut magic = [0; 4];
    fs::File::open(bin)?.read_exact(&mut magic)?;
    need(
        owned_file(bin)?.mode() & 0o100 != 0 && magic == *b"\x7fELF",
        "required rebuilt node-local executable is unavailable",
    )
}

fn blackbox(repo: &Path) -> io::Result<PathBuf> {
    // the blackbox placement this node has (role_contract::repo_input · plan_26120905 X5)
    role_contract::repo_input::node_blackbox_dir(repo)
    .ok_or_else(|| fail("installed node blackbox tools are unavailable"))
}

pub(super) fn prepare(args: &[String]) -> io::Result<Input> {
    let [repo, cell, stage, node, ttl, overhead, ready, load, old, decision] = args else {
        return Err(fail("invalid single Native launcher options"));
    };
    need(slug(cell), "invalid Native config name")?;
    let previous = match (old.is_empty(), decision.is_empty()) {
        (true, true) => None,
        (false, false) if run_id(old) && slug(decision) => Some((old.clone(), decision.clone())),
        _ => {
            return Err(fail(
                "resize requires an exact old run and resource request ID",
            ))
        }
    };
    let repo = fs::canonicalize(repo)?;
    let active_path = repo.join("campaigns/ACTIVE");
    let active = text_input(&active_path)?;
    let campaign = active.trim().to_string();
    need(
        slug(&campaign),
        "Native serving requires a named active campaign",
    )?;
    let output = repo.join("output/single");
    let manifest_path = output.join("manifest.yaml");
    let source = text_input(&manifest_path)?;
    let mut manifest = yaml::from_str(&source).map_err(io::Error::other)?;
    // plan_26121214: the registered external spaces (the CUSTOM model-root mount) come from the common-layer ledger.
    role_contract::space_ledger::overlay_common(&mut manifest, &repo).map_err(io::Error::other)?;
    ManifestPolicy::from_manifest(&manifest, "single")
        .and_then(|policy| policy.resolve(Some(BuildMethod::Native), None))
        .map_err(io::Error::other)?;
    let (host_floor, _host_floor_source) =
        role_contract::host_safety_floor::read_mem_floor_mib(&manifest).map_err(io::Error::other)?;
    let role = single_role(&manifest)?;
    let config_path = output.join("configs").join(format!("{cell}.yaml"));
    let recipe = text_input(&config_path)?;
    let mut config = yaml::from_str(&recipe).map_err(io::Error::other)?;
    need(
        config.is_object()
            && config["distributed-executor-backend"]
                .as_str()
                .is_none_or(|b| b == "mp"),
        "distributed or invalid Native serving config",
    )?;
    let configured_model = field(&config, "model")?.to_owned();
    let cfg_env_path = output.join("envs").join(format!(".env.{cell}"));
    let cfg_env = text_input(&cfg_env_path)?;
    let entries = read_env(&cfg_env)?;
    let setting = |key| {
        entries
            .get(key)
            .map(String::as_str)
            .filter(|value| literal(value))
            .ok_or_else(|| fail(format!("missing or invalid {key}")))
    };
    need(
        setting("CONFIG_FILE")? == cell,
        "materialized CONFIG_FILE does not match the requested config",
    )?;
    let image = setting("IMAGE_TAG")?.to_string();
    let model = setting("SERVING_MODEL_NAME")?.to_string();
    let port = number(setting("SERVING_PORT")?, 1, u16::MAX.into(), "SERVING_PORT")? as u16;
    need(
        !present(&output.join("configs").join(format!("{cell}_patch.py")))?
            && entries
                .get("TIKTOKEN_ENABLED")
                .is_none_or(|value| matches!(value.as_str(), "false" | "0" | "")),
        "Native serving does not support this runtime patch or tiktoken recipe",
    )?;
    let venv_path = repo.join(native_install::VLLM_PREPARATION).join("venv");
    need(
        Path::new(stage).as_os_str() == venv_path.as_os_str(),
        "vLLM must use the installed Native preparation directory",
    )?;
    native_install::directories(&venv_path, Some(&repo))?;
    let (client, mut env, mut files) = approved_prep(&repo, Path::new(stage), &image, role)?;
    for (key, value) in &entries {
        match key.as_str() {
            "CONFIG_FILE"
            | "IMAGE_TAG"
            | "SERVING_PORT"
            | "SERVING_MODEL_NAME"
            | "SERVING_IP"
            | "TIKTOKEN_ENABLED"
            | "COMPOSE_PROJECT_NAME"
            | "CONTAINER_NAME"
            | "VERSION"
            | "VLLM_VERSION"
            | "BUILD_DOCKERFILE"
            | "VLLM_REF" => (),
            "NVIDIA_VISIBLE_DEVICES" if value == "all" => (),
            _ => {
                recipe_env(key, value)?;
                env.insert(key.clone(), value.clone());
            }
        }
    }
    let runner_path = output.join("configs").join(format!("{cell}.sh"));
    let run_text = text_input(&runner_path)?;
    let argv = runner(&run_text, &mut env)?;
    // PLE accounting reads the materialized env. The runner must agree with that source.
    need(
        env.get("VLLM_PLE_MMAP") == entries.get("VLLM_PLE_MMAP"),
        "VLLM_PLE_MMAP must agree with the materialized accounting input",
    )?;
    let root_path = output.join(".env");
    let root = text_input(&root_path)?;
    let roots = read_env(&root)?;
    let (mount, key) = model_root(&configured_model, &roots, &manifest)?;
    let compose_path = output.join("docker-compose.yaml");
    let compose = text_input(&compose_path)?;
    let bb = blackbox(&repo)?;
    let session = bb.join("blackbox_session.sh");
    need(
        session.is_file(),
        "installed blackbox session launcher unavailable",
    )?;
    let chosen_node = checked(
        "installed node identity",
        shell(&bb.join("node_identity.sh"))
            .args(["--resolve", "--repo"])
            .arg(&repo)
            .output()?,
    )?;
    let chosen_node = std::str::from_utf8(&chosen_node)
        .map_err(io::Error::other)?
        .trim();
    need(
        slug(chosen_node) && (node.is_empty() || node == chosen_node),
        "requested node does not match the installed local node identity",
    )?;
    for (verb, flag) in [
        ("declare-budget", "--exclusive"),
        ("clear-budget", "--expect-label"),
    ] {
        let help = checked(
            "blackbox budget owner",
            shell(&session).args([verb, "--help"]).output()?,
        )?;
        need(
            String::from_utf8_lossy(&help).contains(flag),
            "rebuild the coordinated Native budget owner",
        )?;
    }
    let node = chosen_node.to_string();
    let node_dir = repo.join("docs/logs").join(&node);
    if previous.is_none() {
        need(
            !present(&node_dir.join("serve_budget.env"))?,
            "this node already has a serving budget; identify and retire its owner first",
        )?;
    }
    for name in ["native_vllm_scope", "native_serve_admission"] {
        tool(&repo.join(BIN).join(name))?;
    }
    checked(
        "campaign grounding",
        shell(&repo.join(TERRA).join("campaign_init.sh"))
            .current_dir(&repo)
            .arg("--grounding-check")
            .output()?,
    )?;

    let suffix = configured_model
        .splitn(4, '/')
        .nth(3)
        .ok_or_else(|| fail("model suffix missing"))?;
    let expected = Path::new(mount).join(suffix);
    native_install::directories(&expected, None)?;
    need(
        expected.is_dir() && expected.starts_with(Path::new(mount).canonicalize()?),
        "materialized model is outside the admitted host root",
    )?;
    config["model"] = Value::String(
        expected
            .to_str()
            .ok_or_else(|| fail("invalid model path"))?
            .into(),
    );
    config["host"] = Value::String("127.0.0.1".into());
    config["port"] = Value::from(port);
    let overhead = number(overhead, 0, i64::MAX as u64, "explicit --overhead-mib")?;
    let total = memory_total()?;
    need(overhead <= total, "declared overhead exceeds host memory")?;
    let ready = number(ready, 1, 86400, "readiness timeout")?;
    let expected_load = if load.is_empty() {
        ready
    } else {
        number(load, 1, 86400, "expected load")?
    };
    let ttl = if ttl.is_empty() {
        let bytes = checked(
            "blackbox default budget TTL",
            shell(&session)
                .arg("--node-dir")
                .arg(&node_dir)
                .args(["budget-defaults", "--field", "ttl_s"])
                .output()?,
        )?;
        std::str::from_utf8(&bytes)
            .map_err(io::Error::other)?
            .trim()
            .to_string()
    } else {
        ttl.clone()
    };
    let ttl = number(&ttl, 2, i64::MAX as u64, "budget TTL")?;
    if previous.is_some() {
        for (script, option) in [
            ("check_smoke_model.sh", "--native-single"),
            ("budget_preflight.sh", "--declared-gmu-yaml"),
        ] {
            let help = checked(
                "resize preflight interface",
                shell(&repo.join(SCRIPTS).join(script))
                    .arg("--help")
                    .output()?,
            )?;
            need(
                String::from_utf8_lossy(&help).contains(option),
                "required Native preflight tool is unavailable",
            )?;
        }
    }
    if let Some((old, decision)) = &previous {
        // Approval and old-scope cleanup precede the fresh usable-RAM observation.
        owner::retire_for_resize(&repo, &campaign, cell, &node, old, decision, &config)?;
    }
    let gate = checked(
        "Native model and RAM gate",
        shell(&repo.join(SCRIPTS).join("check_smoke_model.sh"))
            .current_dir(&repo)
            .env(key, mount)
            .arg(cell)
            .args([
                "--topology",
                "single",
                "--emit-gate-params",
                "--native-single",
            ])
            .output()?,
    )?;
    let gate = std::str::from_utf8(&gate).map_err(io::Error::other)?;
    let model_path = emitted(gate, "NATIVE_MODEL_PATH")?.to_string();
    need(
        Path::new(&model_path) == expected && expected.is_dir(),
        "admitted model path differs from the materialized model",
    )?;
    let required = number(
        gate_field(emitted(gate, "GATE_PARAMS")?, "required_mib")?,
        1,
        u64::MAX,
        "RAM requirement",
    )?;
    let budget = emitted(gate, "BUDGET_PARAMS")?;
    let tp = number(
        gate_field(budget, "tp")?,
        1,
        i64::MAX as u64,
        "tensor parallel size",
    )?;
    let kv = number(
        gate_field(budget, "kv_mib")?,
        0,
        i64::MAX as u64,
        "KV budget",
    )?;
    need(
        config["tensor-parallel-size"].as_u64().unwrap_or(1) == tp
            && config["kv-cache-memory-bytes"]
                .as_u64()
                .filter(|n| *n > 0)
                .map(|n| n / (1024 * 1024))
                == Some(kv),
        "admitted tensor parallel size or absolute KV differs from the serving YAML",
    )?;
    let ckpt = number(
        gate_field(budget, "ckpt_mib")?,
        1,
        i64::MAX as u64,
        "checkpoint size",
    )?;
    let ple = gate_field(budget, "ple_mib")?.parse::<u64>().ok();
    need(
        tp <= 1024
            && ckpt <= total.saturating_mul(tp)
            && overhead <= total
            && kv <= total
            && ple.is_none_or(|mib| mib < ckpt),
        "invalid resident accounting inputs",
    )?;
    let mut pf = shell(&repo.join(SCRIPTS).join("budget_preflight.sh"));
    pf.current_dir(&repo)
        .args(["--json", "--declared-gmu-yaml"])
        .arg(&config_path)
        .args([
            "--mem-total-mib",
            &total.to_string(),
            "--ckpt-mib",
            &ckpt.to_string(),
            "--tp",
            &tp.to_string(),
            "--kv-mib",
            &kv.to_string(),
            "--overhead-mib",
            &overhead.to_string(),
        ]);
    if env.get("VLLM_PLE_MMAP").is_some_and(|mmap| mmap == "1") {
        pf.args([
            "--ple-mmap",
            "--ple-mib",
            &ple.ok_or_else(|| fail("PLE mmap requires measured offloadable weights"))?
                .to_string(),
        ]);
    }
    let pf = parse_json(&checked("budget preflight", pf.output()?)?)?;
    let weights = pf["weights_mib"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or_else(|| fail("invalid resident weights result"))?;
    need(
        pf["declare_ok"] == true
            && pf["floor_mib"].as_u64().is_some_and(|floor| {
                floor > host_floor
            }),
        "serving budget does not clear the D30 protected RAM floor",
    )?;
    let declare = [
        "--mem-total-mib",
        &total.to_string(),
        "--weights-mib",
        &weights.to_string(),
        "--kv-mib",
        &kv.to_string(),
        "--overhead-mib",
        &overhead.to_string(),
        "--ttl-s",
        &ttl.to_string(),
        "--expected-load-s",
        &expected_load.to_string(),
    ]
    .map(str::to_string)
    .to_vec();
    checked(
        "D30 scope capability",
        command(repo.join(BIN).join("native_vllm_scope"))
            .args([
                "--check-capability",
                &required.to_string(),
                &host_floor.to_string(),
            ])
            .output()?,
    )?;
    files.extend(
        [
            (active_path, active),
            (manifest_path, source),
            (config_path, recipe),
            (cfg_env_path, cfg_env),
            (runner_path, run_text),
            (root_path, root),
            (compose_path, compose),
        ]
        .into_iter()
        .map(|(path, text)| (path, text.into_bytes())),
    );
    let input = Input {
        repo,
        campaign,
        cell: cell.clone(),
        node,
        image,
        model,
        port,
        client,
        config,
        model_path,
        session,
        required,
        host_floor,
        tp,
        ttl,
        ready,
        declare,
        env,
        argv,
        files,
    };
    input.unchanged()?;
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runtime_support::serde_json::json;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn approved_uv_report_binds_sibling_stage_and_venv_paths() {
        let repo = env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("single-prep-{}", std::process::id()));
        let prep = repo.join(native_install::VLLM_PREPARATION);
        let venv = prep.join("venv");
        let site = venv.join("lib/python3.12/site-packages/torch/lib");
        let stage = repo.join(native_install::INSTALL).join("wheelhouse");
        let lib = stage.join("runtime-lib/lib");
        let cuda = stage.join("runtime-lib/cuda");
        let accept = repo.join(WHEEL_ACCEPT_REL);
        for dir in [
            &venv.join("bin"),
            &site,
            &lib,
            &cuda.join("bin"),
            accept.parent().unwrap(),
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        for dir in [&prep, &venv, &venv.join("bin")] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        for executable in [venv.join("bin/vllm"), cuda.join("bin/ptxas")] {
            fs::write(&executable, b"").unwrap();
            fs::set_permissions(executable, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(
            &accept,
            br#"{"images":[{"node":"main","tag":"fixture:v1","id":"sha256:fixture"}]}"#,
        )
        .unwrap();
        let receipt = prep.join("wheelhouse-verify.json");
        let mut report = json!({
            "kind": "native_wheelhouse_verify", "schema_version": 1, "verdict": "PASS",
            "diagnostic_only": false, "installer": "uv", "venv": venv, "wheelhouse_dir": stage,
            "accept": {"image_node": "main", "image_tag": "fixture:v1", "image_id": "sha256:fixture"},
            "gates": {
                "installed_set": {"result": "PASS", "pins": 3},
                "ldd": {"result": "PASS"}, "import_cuda": {"result": "PASS"},
                "installed_abi": {"result": "PASS"},
            },
            "env": {
                "LD_LIBRARY_PATH": format!("{}:{}", lib.display(), site.display()),
                "CUDA_HOME": cuda, "TRITON_PTXAS_PATH": cuda.join("bin/ptxas"),
            },
        });
        let mut file = private_file(&receipt, 0o600).unwrap();
        file.write_all(report.to_string().as_bytes()).unwrap();
        let (client, environment, _) = approved_prep(&repo, &venv, "fixture:v1", "main").unwrap();
        assert_eq!(client, venv.join("bin/vllm"));
        assert_eq!(environment["CUDA_HOME"], cuda.to_str().unwrap());
        assert_eq!(
            environment["TRITON_PTXAS_PATH"],
            cuda.join("bin/ptxas").to_str().unwrap()
        );
        assert_eq!(
            environment["LD_LIBRARY_PATH"],
            format!("{}:{}", lib.display(), site.display())
        );

        let other_tool = cuda.join("bin/other");
        fs::copy(cuda.join("bin/ptxas"), &other_tool).unwrap();
        report["env"]["TRITON_PTXAS_PATH"] = json!(other_tool);
        fs::write(&receipt, report.to_string()).unwrap();
        assert!(approved_prep(&repo, &venv, "fixture:v1", "main").is_err());
        report["env"]["TRITON_PTXAS_PATH"] = json!(cuda.join("bin/ptxas"));
        let foreign = repo.join("foreign");
        fs::create_dir(&foreign).unwrap();
        let escape = lib.join("escape");
        symlink(&foreign, &escape).unwrap();
        report["env"]["LD_LIBRARY_PATH"] = json!(escape);
        fs::write(&receipt, report.to_string()).unwrap();
        assert!(approved_prep(&repo, &venv, "fixture:v1", "main").is_err());
        report["env"]["LD_LIBRARY_PATH"] = json!(lib);
        report["wheelhouse_dir"] = json!(foreign);
        fs::write(&receipt, report.to_string()).unwrap();
        assert!(approved_prep(&repo, &venv, "fixture:v1", "main").is_err());
        fs::remove_dir_all(repo).unwrap();
    }
}
