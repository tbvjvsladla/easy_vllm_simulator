//! `scan_node --assemble-sub-manifest` and `--confirm-sub-manifest`: the sub node's own side of the install flow (campaign
//! evs-rust-261122, cell b0a-sub-manifest-fix; Flag approval ref `evs-rust-261122:h1`). Both run ON the sub, by the sub's agent.
//!
//! * `--assemble-sub-manifest <main-values.yaml> [--topology single|multi] [--out <path>]`: the sub measures itself, joins the main facts of
//!   the values file, and writes its manifest (`self_role: sub`, `terraforming.issued_by: sub`, no `confirmed_by`). That Flag is not
//!   readiness (info-only) until the main's confirmation is applied. The manifest is written only when the contract fails for that one
//!   reason; any other failure (no GPU observed, a missing field) writes nothing. stdout = the assembly summary the agent reports.
//! * `--confirm-sub-manifest <record.json> [--topology T] [--manifest <path>]`: writes the main's confirmation record into the sub's own
//!   manifest, only if the record's compared values equal the manifest's own; the result must pass the Flag contract, or nothing is written.
//!
//! Both are decided before the argparse interface of the original (like `--narrow-env-mode`), so the original usage and help stay as they were.

use crate::scan_node_build_method::{
    initialize_at, parse_capability, CAPABILITY_FLAG, CAPABILITY_SOURCE_KEY, METHOD_FLAG,
};
use crate::scan_node_cli::World;
use agent_runtime_support::yaml::to_block_text;
use agent_runtime_support::{
    json,
    serde_json::{self, json, Value},
};
use role_contract::build_method::BuildMethod;
use role_contract::host_safety_floor;
use role_contract::load::load_yaml_at;
use role_contract::manifest_gate::{evaluate_manifest_value, EXIT_NO_FLAG};
use role_contract::scan_node_probe as probe;
use role_contract::sub_assembly::{apply_confirmation, assemble_sub_manifest, assembly_summary};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub const ASSEMBLE_FLAG: &str = "--assemble-sub-manifest";
pub const CONFIRM_FLAG: &str = "--confirm-sub-manifest";
const EXIT_OK: i32 = 0;
const EXIT_USAGE: i32 = 2;
const EXIT_REFUSED: i32 = 3;
const EXIT_NOT_VALID: i32 = 5;

/// True when the first argument selects one of the two sub-side modes.
pub fn selects(arguments: &[OsString]) -> bool {
    arguments
        .first()
        .is_some_and(|word| word == ASSEMBLE_FLAG || word == CONFIRM_FLAG)
}

struct Options {
    mode: String,
    input: PathBuf,
    topology: Option<String>,
    target: Option<PathBuf>,
    build_method: Option<BuildMethod>,
    docker_capable: Option<bool>,
}

fn parse(arguments: &[OsString]) -> Result<Options, String> {
    let words = arguments;
    let target_flag = if words[0] == ASSEMBLE_FLAG {
        "--out"
    } else {
        "--manifest"
    };
    let input = words.get(1).cloned().unwrap_or_default();
    if input.is_empty() || input.as_encoded_bytes().starts_with(b"--") {
        return Err(format!(
            "{} 는 입력 파일 경로가 필요하다",
            words[0].to_string_lossy()
        ));
    }
    let mut options = Options {
        mode: words[0].to_str().expect("subcommand recognized").to_owned(),
        input: PathBuf::from(input),
        topology: None,
        target: None,
        build_method: None,
        docker_capable: None,
    };
    let mut index = 2;
    while index < words.len() {
        let word = words[index].to_str().ok_or("인자가 UTF-8 이 아니다")?;
        let value = words
            .get(index + 1)
            .ok_or_else(|| format!("{word} 의 값이 없다"))?;
        let text = || value.to_str().ok_or("인자가 UTF-8 이 아니다");
        if word == "--topology" {
            if value != "single" && value != "multi" {
                return Err("--topology 는 single|multi".into());
            }
            options.topology = Some(text()?.to_owned());
        } else if word == target_flag {
            options.target = Some(value.into());
        } else if options.mode == ASSEMBLE_FLAG && word == METHOD_FLAG {
            options.build_method = Some(
                text()?
                    .parse::<BuildMethod>()
                    .map_err(|error| error.to_string())?,
            );
        } else if options.mode == ASSEMBLE_FLAG && word == CAPABILITY_FLAG {
            options.docker_capable =
                Some(parse_capability(text()?).map_err(|error| error.to_string())?);
        } else {
            return Err(format!("알 수 없는 인자: {word}"));
        }
        index += 2;
    }
    Ok(options)
}

fn fail(io: &mut crate::cli::Streams<'_>, code: i32, message: &str) -> i32 {
    crate::cli::write_stderr(io, &format!("[scan_node] {message}\n"));
    io.finish(code)
}

fn write_manifest(path: &Path, manifest: &Value) -> Result<(), String> {
    let body = to_block_text(manifest);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{} 의 디렉터리를 만들 수 없다: {error}", path.display()))?;
    }
    std::fs::write(path, body).map_err(|error| format!("{} 를 쓸 수 없다: {error}", path.display()))
}

fn load(path: &Path) -> Result<Value, String> {
    load_yaml_at(path).map_err(|_| format!("{} 를 읽을 수 없다(YAML)", path.display()))
}

/// Runs one of the two modes; the caller has checked [`selects`].
pub fn run(arguments: &[OsString], io: &mut crate::cli::Streams<'_>, world: &World<'_>) -> i32 {
    let options = match parse(arguments) {
        Ok(options) => options,
        Err(message) => return fail(io, EXIT_USAGE, &format!("usage: scan_node {ASSEMBLE_FLAG} <main-values.yaml> [--topology T] [--out P] [--build-method docker|native] [--docker-capable true|false] | {CONFIRM_FLAG} <record.json> [--topology T] [--manifest P] — {message}")),
    };
    if options.mode == ASSEMBLE_FLAG {
        assemble(&options, io, world)
    } else {
        confirm(&options, io)
    }
}

/// The manifest as the gate must see it: the node's common-layer external spaces ledger in place of any copy the file
/// carries (plan_26121214 — the ledger is not part of a topology's manifest). A target outside `W/output/<t>/` has no
/// ledger to read, so the gate sees an empty one.
fn with_ledger(manifest: &Value, target: &Path) -> Result<Value, String> {
    let mut out = manifest.clone();
    match role_contract::space_ledger::workspace_of(target) {
        Some(ws) => role_contract::space_ledger::overlay_common(&mut out, &ws)?,
        None => {
            if let Some(o) = out.as_object_mut() {
                o.remove(role_contract::space_ledger::FIELD);
            }
        }
    }
    Ok(out)
}

/// The manifest as written: never a ledger copy (its one home is the common file).
fn without_ledger(manifest: &Value) -> Value {
    let mut out = manifest.clone();
    if let Some(o) = out.as_object_mut() {
        o.remove(role_contract::space_ledger::FIELD);
    }
    out
}

fn gate(manifest: &Value, topology: &str) -> Result<(bool, i32, String), String> {
    let verdict = evaluate_manifest_value(manifest, &Value::from(topology))
        .map_err(|_| "Flag 계약을 평가할 수 없다".to_string())?;
    let reason = verdict.reason_text().to_owned();
    Ok((verdict.flag(), verdict.exit_code(), reason))
}

/// A copy of the assembled manifest with `terraforming.confirmed_by: main` and a non-empty `confirmed_at`, used only to evaluate the
/// rest of the Flag contract; the copy is never written.
fn with_stand_in_confirmation(manifest: &Value) -> Value {
    let mut out = manifest.clone();
    out["terraforming"]["confirmed_by"] = Value::from("main");
    out["terraforming"]["confirmed_at"] = Value::from("stand-in");
    out
}

fn assemble(options: &Options, io: &mut crate::cli::Streams<'_>, world: &World<'_>) -> i32 {
    let values = match load(&options.input) {
        Ok(values) => values,
        Err(message) => return fail(io, EXIT_USAGE, &message),
    };
    let topology_name = options
        .topology
        .clone()
        .unwrap_or_else(|| values["topology"].as_str().unwrap_or_default().to_owned());
    if topology_name != "single" && topology_name != "multi" {
        return fail(
            io,
            EXIT_USAGE,
            "값 파일에도 --topology 에도 single|multi 가 없다",
        );
    }
    let target = options
        .target
        .clone()
        .unwrap_or_else(|| PathBuf::from(format!("output/{topology_name}/manifest.yaml")));
    let Some(written) = target.to_str() else {
        return fail(io, EXIT_USAGE, "manifest 출력 경로가 UTF-8 이 아니다");
    };
    let policy = match initialize_at(
        world.files,
        &target,
        &topology_name,
        options.build_method,
        options.docker_capable,
        &|| probe::scan_docker_reachable(world.host),
    ) {
        Ok(policy) => policy,
        Err(error) => return fail(io, EXIT_USAGE, &error.to_string()),
    };
    let hardware = probe::collect_local_hw(world.host);
    let memory = match probe::scan_gpu_memory(world.host) {
        Ok(memory) => memory,
        Err(_) => {
            return fail(
                io,
                EXIT_NOT_VALID,
                "GPU 메모리 측정 실패 — 서브 manifest 를 쓰지 않는다",
            )
        }
    };
    let mut values = values;
    if let Some(map) = values.as_object_mut() {
        map.insert("topology".into(), Value::from(topology_name.as_str()));
    }
    let hw = match hardware.assembly_report(&memory) {
        Ok(hw) => hw,
        Err(error) => {
            return fail(
                io,
                EXIT_NOT_VALID,
                &format!("manifest 를 YAML 로 쓸 수 없다: {error}"),
            )
        }
    };
    if !matches!(
        hw["gpu_memory_model"].as_str(),
        Some("unified" | "discrete")
    ) {
        return fail(
            io,
            EXIT_NOT_VALID,
            "gpu_memory_model 미관측(unified|discrete 아님) — 서브 manifest 를 쓰지 않는다(추측 ✗ · terraforming 초기화 갱신 필요)",
        );
    }
    let clock = world.clock;
    let mut manifest = match assemble_sub_manifest(&values, &hw, clock) {
        Ok(manifest) => manifest,
        Err(_) => {
            return fail(
                io,
                EXIT_NOT_VALID,
                "서브 manifest 조립 실패 — 값 파일 형식을 확인하라",
            )
        }
    };
    let (policy, capability_source) = policy;
    for (key, value) in policy.fields() {
        manifest[&key] = value;
    }
    manifest[CAPABILITY_SOURCE_KEY] = Value::from(capability_source);
    // The host-safety floor travels with the self-assembled manifest (plan_26120817 D6'); `installed` stays the sub's own answer.
    let floor = host_safety_floor::derive(
        hw["gpu_memory_model"].as_str(),
        hw["gpu_model"].as_str(),
        probe::scan_host_ram_mib(world.host),
        probe::scan_host_cpu_count(world.host),
    );
    let installed = manifest["host_safety"]["installed"].clone();
    let mut block = floor.fields();
    let profile = host_safety_floor::local_profile(hw["gpu_memory_model"].as_str());
    manifest["host_env_profile"] = Value::from(profile);
    manifest["host_env_profile_source"] = Value::from(host_safety_floor::PROFILE_SOURCE);
    if profile == Some("wsl_discrete") {
        for key in ["vram_device_headroom_mib", "vram_device_headroom_source"] {
            block.insert(key.into(), Value::from("__REQUIRED__"));
        }
    }
    if !installed.is_null() {
        block.insert("installed".into(), installed);
    }
    manifest["host_safety"] = Value::Object(block);
    let manifest = without_ledger(&manifest);
    let seen = match with_ledger(&manifest, &target) {
        Ok(seen) => seen,
        Err(message) => {
            return fail(
                io,
                EXIT_NOT_VALID,
                &format!("등록 외부 공간 원장을 읽을 수 없다: {message}"),
            )
        }
    };
    let (flag, code, reason) = match gate(&seen, &topology_name) {
        Ok(verdict) => verdict,
        Err(message) => return fail(io, EXIT_NOT_VALID, &message),
    };
    let only_unconfirmed = !flag && code == EXIT_NO_FLAG && reason.contains("confirmed_by");
    if !only_unconfirmed {
        return fail(io, EXIT_NOT_VALID, &format!("조립 결과가 계약을 통과하지 못한다(확인 대기 외 사유) — exit {code}: {reason} — 아무것도 쓰지 않았다"));
    }
    // The gate stops at the first missing confirmation, so it cannot see a missing field or a GPU-less manifest behind it. Run it on a
    // copy that carries a stand-in confirmation: that copy must be a ready Flag, or nothing is written over the existing manifest.
    let (stand_in_flag, stand_in_code, stand_in_reason) =
        match gate(&with_stand_in_confirmation(&seen), &topology_name) {
            Ok(verdict) => verdict,
            Err(message) => return fail(io, EXIT_NOT_VALID, &message),
        };
    if !stand_in_flag {
        return fail(io, EXIT_NOT_VALID, &format!("확인을 가정해도 계약을 통과하지 못한다(GPU 미관측·필드 누락) — exit {stand_in_code}: {stand_in_reason} — 아무것도 쓰지 않았다"));
    }
    if let Err(message) = write_manifest(&target, &manifest) {
        return fail(io, EXIT_REFUSED, &message);
    }
    emit(
        io,
        &json!({
            "assembly_summary": assembly_summary(&manifest),
            "written": written,
            "readiness": false,
            "pending": "메인 감독 대조 확인(confirmed_by: main) 대기 — 확인 기록 적용 전에는 readiness 가 아니다",
        }),
    )
}

fn confirm(options: &Options, io: &mut crate::cli::Streams<'_>) -> i32 {
    let raw = match std::fs::read_to_string(&options.input) {
        Ok(raw) => raw,
        Err(error) => {
            return fail(
                io,
                EXIT_USAGE,
                &format!("{} 를 읽을 수 없다: {error}", options.input.display()),
            )
        }
    };
    let record = match serde_json::from_str::<Value>(&raw) {
        Ok(record) => record,
        Err(_) => return fail(io, EXIT_USAGE, "확인 기록이 JSON 이 아니다"),
    };
    let topology_name = options
        .topology
        .clone()
        .unwrap_or_else(|| record["topology"].as_str().unwrap_or_default().to_owned());
    if topology_name != "single" && topology_name != "multi" {
        return fail(
            io,
            EXIT_USAGE,
            "확인 기록에도 --topology 에도 single|multi 가 없다",
        );
    }
    let target = options
        .target
        .clone()
        .unwrap_or_else(|| PathBuf::from(format!("output/{topology_name}/manifest.yaml")));
    let Some(written) = target.to_str() else {
        return fail(io, EXIT_USAGE, "manifest 출력 경로가 UTF-8 이 아니다");
    };
    let own = match load(&target) {
        Ok(own) => own,
        Err(message) => return fail(io, EXIT_USAGE, &message),
    };
    let confirmed = match apply_confirmation(&own, &record) {
        Ok(confirmed) => confirmed,
        Err(mismatches) => {
            return fail(
                io,
                EXIT_REFUSED,
                &format!("확인 기록을 적지 않는다 — {}", mismatches.join(" | ")),
            )
        }
    };
    let confirmed = without_ledger(&confirmed);
    let seen = match with_ledger(&confirmed, &target) {
        Ok(seen) => seen,
        Err(message) => {
            return fail(
                io,
                EXIT_NOT_VALID,
                &format!("등록 외부 공간 원장을 읽을 수 없다: {message}"),
            )
        }
    };
    match gate(&seen, &topology_name) {
        Ok((true, _, _)) => {}
        Ok((false, code, reason)) => return fail(io, EXIT_NOT_VALID, &format!("확인 뒤에도 Flag 계약을 통과하지 못한다 — exit {code}: {reason} — 아무것도 쓰지 않았다")),
        Err(message) => return fail(io, EXIT_NOT_VALID, &message),
    }
    if let Err(message) = write_manifest(&target, &confirmed) {
        return fail(io, EXIT_REFUSED, &message);
    }
    emit(
        io,
        &json!({
            "assembly_summary": assembly_summary(&confirmed),
            "written": written,
            "readiness": true,
        }),
    )
}

fn emit(io: &mut crate::cli::Streams<'_>, report: &Value) -> i32 {
    let mut rendered = json::pretty(report);
    rendered.push('\n');
    if let Err(failure) = io.write_plain(&rendered) {
        return crate::cli::print_failed(io, &failure, "");
    }
    io.finish(EXIT_OK)
}
