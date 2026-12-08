//! Clauses ported against the vllm-recipe-explorer owner (`recipe_runtime`, driven in-process -- the analogue of the
//! original's `import` + monkeypatch of `preload_ram_gate` / `cleanup_docker` / `crosscheck_model_card` / `recipe` /
//! `gen_recipe_set`). Every operating-system seam the original monkeypatched is a trait or a value of the owner library:
//! the gate's `Host`/`Provider` (MemAvailable, the drop-caches helper) and the `Fetch` callable of the HF lookup. The
//! cleanup's process steps are real `subprocess` runs in the owner, so the original's `_run`/`list_images` stand-ins are a
//! stand-in `docker` executable first on `PATH` (the owner fixture's own seam), never the real daemon.
//!
//! Where the original read a `.py` SOURCE as evidence (`run_trial.py` `_start_memwatch`, the `cleanup_docker.py`
//! argparse/imports/source order, `inspect.getsource` of the `recipe.py` functions) the same property is read from the
//! Rust owner source that now implements it.
use crate::recipe_boundary::{self, GateHost};
use crate::support::*;
use recipe_runtime::cleanup_docker as cd;
use recipe_runtime::cliparse::Kind;
use recipe_runtime::memory as mem;
use std::path::Path;

const RECIPE_RT: &str = ".claude/skills/vllm-recipe-explorer/rust/runtime";

fn rt_src(rel: &str) -> R<String> {
    read(&format!("{RECIPE_RT}/{rel}"))
}

/// The text of one top-level Rust function through its closing column-0 brace.
fn rust_fn_body(src: &str, name: &str) -> R<String> {
    let head = format!("fn {name}");
    let start = src
        .match_indices(&head)
        .map(|(i, _)| i)
        .find(|&i| {
            src[i + head.len()..].starts_with(['(', '<'])
                && src[..i]
                    .rsplit('\n')
                    .next()
                    .is_some_and(|prefix| matches!(prefix, "" | "pub " | "pub(crate) "))
        })
        .ok_or_else(|| {
            Fail::predicate(format!(
                "Rust function {} not found in the owner source",
                repr(name)
            ))
        })?;
    let rest = &src[start..];
    let end = rest.find("\n}\n").map(|e| e + 3).unwrap_or(rest.len());
    Ok(rest[..end].to_string())
}

fn mib(n: i64) -> i64 {
    n * i64::from(mem::MIB)
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_HOST_SAFETY_LAYERED_DEFENSE_C1() -> R {
    // The three watchdogs (the absolute-threshold `mem_watchdog`, the ETA watchdog, the thermal watchdog) share one
    // kill-target predicate, `hostsafety/target.rs`. Its rule text, defaults and 8-case table are fixed here; the contract
    // test `target_table_and_defaults` (terraforming `checks/watchdog_contract.rs`) runs the real function over that table.
    let hs = ".claude/skills/terraforming_node/rust/src/hostsafety";
    let tgt = read(&format!("{hs}/target.rs"))?;
    req(
        tgt.contains("pub const DEFAULT_FILTER: &str = \"@vllm\";"),
        "the watchdog must default to the broad @vllm filter",
    )?;
    // No default threshold (plan_26120817 D6'): the node value is manifest host_safety.mem_floor_mib, which every caller
    // passes; `mem_watchdog` refuses an omitted one instead of falling back to a number.
    let mw = read(&format!("{hs}/mem_watchdog.rs"))?;
    req(
        !tgt.contains("THRESH")
            && mw.contains("pub fn threshold_mib(given: &str) -> Result<i64, String>")
            && mw.contains("if given.is_empty() {\n        return Err(\"임계 누락"),
        "the MemAvailable threshold must have no default: an omitted threshold is refused (manifest host_safety.mem_floor_mib)",
    )?;
    req(
        tgt.contains("pub fn bb_target_match(image: &str, names: &str) -> bool"),
        "target.rs must own the shared bb_target_match kill-target predicate",
    )?;
    req(
        tgt.contains("let repo = image.rsplit('/').next().unwrap_or(image).to_lowercase();")
            && tgt.contains("repo.contains(\"vllm\") || names.to_lowercase().contains(\"vllm\")"),
        "the kill-target rule must look at the repository name of the image (registry and organisation dropped) and at the container name, case-insensitively",
    )?;
    let cases: [(&str, &str, &str, bool); 8] = [
        (
            "serve_image_local_build",
            "easy-vllm:0.19.1-cu130-aarch64-wheel",
            "vllm-serve-container",
            true,
        ),
        (
            "serve_image_name_without_vllm",
            "easy-vllm:0.27.1-cu133-aarch64-source",
            "mn-hy3-master",
            true,
        ),
        (
            "serve_image_upstream",
            "vllm/vllm-openai:latest",
            "openai-server",
            true,
        ),
        ("serve_name_only", "ubuntu:24.04", "vllm_trial01", true),
        ("case_insensitive", "EASY-VLLM:0.19.1", "SERVE", true),
        (
            "measurement_tool_tag",
            "ghcr.io/vllm-project/guidellm:latest",
            "guidellm-bench",
            false,
        ),
        (
            "measurement_tool_digest",
            "ghcr.io/vllm-project/guidellm@sha256:00ff",
            "guidellm-bench",
            false,
        ),
        (
            "unrelated_base_image",
            "nvcr.io/nvidia/pytorch:25.08-py3",
            "build-helper",
            false,
        ),
    ];
    for (label, img, name, want) in cases {
        let row = format!("(\"{label}\", \"{img}\", \"{name}\", {want}),");
        req(tgt.contains(&row), format!("broad-mode kill-target table: row {label} ({}, {}) expected is-target={want} is missing or changed", repr(img), repr(name)))?;
    }
    let daemon = read(&format!("{hs}/daemon.rs"))?;
    req(
        daemon.contains("super::target::bb_target_match"),
        "the daemons' target selection must be the shared predicate",
    )?;
    for f in ["mem_watchdog.rs", "eta_watchdog.rs", "thermal_watchdog.rs"] {
        let src = read(&format!("{hs}/{f}"))?;
        req(
            src.contains("daemon::targets(") && !src.contains("fn bb_target_match"),
            format!("{f} must select its targets with the shared predicate, not a copy"),
        )?;
    }
    req(
        read(".claude/skills/terraforming_node/rust/checks/watchdog_contract.rs")?
            .contains("fn target_table_and_defaults()"),
        "the replacement test of the kill-target table must exist",
    )?;

    let mn = read(".claude/skills/upstream-version-watch/scripts/multinode_serve_smoke.sh")?;
    req(mn.contains("MAIN_WATCHDOG=\"$REPO/.claude/skills/terraforming_node/scripts/host_safety/mem_watchdog.sh\"")
        && mn.contains("bash \"$MAIN_WATCHDOG\"") && mn.contains("WD_MAIN_PID=$!"),
        "multinode_serve_smoke.sh must resolve and auto-start the owner-local watchdog")?;

    // run_trial's harness-scoped watchdog: the Rust owner of `_start_memwatch` (run_trial_session.rs `start_memwatch`).
    let rt = rt_src("src/run_trial_session.rs")?;
    let start_fn = rust_fn_body(&rt, "start_memwatch")?;
    req(
        count(&start_fn, "Command::new(") == 1,
        "_start_memwatch must launch exactly one scoped watchdog subprocess",
    )?;
    let launch = &start_fn[index(&start_fn, "Command::new(")?..];
    let launch = &launch[..launch.find(".spawn()").unwrap_or(launch.len())];
    req(
        launch.contains(".arg(&script)")
            && launch.contains(".arg(container)")
            && start_fn.contains("\"mem_watchdog.sh\""),
        "watchdog Popen must bind the resolved script and this trial's container identity",
    )?;
    let session = rust_fn_body(&rt, "run_session_with_candidate")?;
    let session: String = session.split_whitespace().collect();
    req(
        session.contains("start_memwatch(&root,container,"),
        "watchdog Popen must bind the resolved script and this trial's container identity",
    )?;

    let compose = rendered("compose")?;
    req(
        compose.contains("oom_score_adj: 800"),
        "container oom_score_adj must be 800 (kernel OOM-killer targeting)",
    )?;

    // The installers' earlyoom defaults live in the Rust host-safety sources (bb_host; install_host_safety.sh is its launcher).
    let ihs = read(".claude/skills/terraforming_node/rust/src/hostsafety/units.rs")?;
    req(
        ihs.contains("fn earlyoom_defaults(") && ihs.contains("EARLYOOM_ARGS=\\\"-m 4 "),
        "earlyoom backstop must be installed at the -m 4 threshold",
    )?;

    let mut real = GateHost::new(None, mem::DROP_HELPER);
    let res = real.measure(None, 1, None, true)?;
    req(
        res.ok && res.skipped,
        "predicate requirement failed at original line 201",
    )?;

    let mut h = GateHost::new(Some(5000), mem::DROP_HELPER);
    let mut measure = |checkpoint_mib, tp: i64, floor_mib: i64| {
        h.measure(Some(mib(checkpoint_mib)), tp, Some(floor_mib), false)
    };
    let r_tp1 = measure(8192, 1, 1024)?;
    let r_tp4 = measure(8192, 4, 1024)?;
    req(
        !r_tp1.ok && r_tp1.required_mib == Some(9216.into()),
        "tp=1: ceil(8192/1)+1024=9216 > 5000 MemAvailable must refuse",
    )?;
    req(
        r_tp4.ok && r_tp4.required_mib == Some(3072.into()),
        "tp=4: ceil(8192/4)+1024=3072 <= 5000 MemAvailable must pass -- proves TP division is real",
    )?;
    let r_floor0 = measure(4096, 1, 0)?;
    let r_floor_big = measure(4096, 1, 1500)?;
    req(
        r_floor0.ok && r_floor0.required_mib == Some(4096.into()),
        "predicate requirement failed at original line 221",
    )?;
    req(!r_floor_big.ok && r_floor_big.required_mib == Some(5596.into()), "same checkpoint/tp, only floor_mib raised, must flip pass->refuse -- proves the floor is additive")
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_HOST_SAFETY_LAYERED_DEFENSE_C4() -> R {
    let missing = "/nonexistent/vllm-drop-caches";
    req(
        !recipe_boundary::drop_caches_available(missing),
        "predicate requirement failed at original line 327",
    )?;
    host_safety_c4_scenario(missing, 100)
}

/// The rest of C4 for one machine (drop helper path, persistent MemAvailable): the predicate runs it on a missing helper
/// and a scarce 100 MiB (the original's monkeypatch); the checks run it on other machines to prove it can fail.
pub fn host_safety_c4_scenario(missing: &str, mem_mib: i64) -> R {
    let mut h = GateHost::new(Some(mem_mib), missing);
    let gib500 = 500i64 * (1i64 << 30);
    let res = h.measure(Some(gib500), 1, Some(10240), true)?;
    req(
        !res.ok,
        "refusal must be preserved even when the drop helper is absent",
    )?;
    req(
        !res.dropped && !res.skipped,
        "predicate requirement failed at original line 332",
    )?;

    let mut cli = GateHost::new(Some(mem_mib), missing);
    let bytes = (500i64 * (1i64 << 30)).to_string();
    let args = ["--checkpoint-bytes", bytes.as_str(), "--tp", "1", "--floor-mib", "10240"];
    let skill_root = repo_root().join(".claude/skills/vllm-recipe-explorer");
    let code = cli.run_cli(&skill_root, &args)?;
    req(
        code == 7,
        format!("CLI must exit 7 on insufficient memory, got {code}"),
    )?;
    let report = &cli.stderr;
    req(
        report.contains("drop-caches 헬퍼 미가용"),
        "the CLI must truthfully report the missing drop-caches helper, never silently proceed",
    )?;
    req(
        report.contains("REFUSE") && !report.contains("PASS"),
        "the CLI must truthfully report REFUSE, never a fabricated PASS",
    )
}

/// `PATH` with a stand-in `docker` first, restored on drop (the predicates run one at a time).
struct FakePath(Option<std::ffi::OsString>);

impl FakePath {
    fn install(dir: &Path) -> Self {
        let old = std::env::var_os("PATH");
        let mut p = std::ffi::OsString::from(dir.as_os_str());
        if let Some(o) = &old {
            p.push(":");
            p.push(o);
        }
        std::env::set_var("PATH", p);
        FakePath(old)
    }
}

impl Drop for FakePath {
    fn drop(&mut self) {
        match &self.0 {
            Some(o) => std::env::set_var("PATH", o),
            None => std::env::remove_var("PATH"),
        }
    }
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_HOST_SAFETY_LAYERED_DEFENSE_C8() -> R {
    // `--apply` is a store_true flag (never defaulting to True) -- the owner's parser spec.
    let spec = cd::spec("cleanup_docker");
    let apply: Vec<_> = spec
        .options
        .iter()
        .filter(|o| o.flags.contains(&"--apply"))
        .collect();
    req(apply.len() == 1, "--apply must never default to True")?;
    req(
        apply[0].kind == Kind::Flag,
        "--apply must never default to True",
    )?;
    let src = rt_src("src/cleanup_docker.rs")?;
    let main_src = rust_fn_body(&src, "main_with_repo")?;
    let dry_run_idx = index(&main_src, "if !apply {")?;
    let apply_section_idx = index_from(&main_src, "return Ok(());", dry_run_idx)?;
    let rmi_idx = index(&main_src, "run_command(world, &rmi, 120)")?;
    req(
        dry_run_idx < apply_section_idx && apply_section_idx < rmi_idx,
        "the dry-run early-return must precede the human-approved delete section in source order",
    )?;
    req(
        src.contains("Some(\"dry-run 표의 항목을 실제 삭제(사람 승인 후)\")"),
        "predicate requirement failed at original line 450",
    )?;
    // never periodic: no scheduler dependency of the owner package and no wait/loop timer in the cleanup command.
    let cargo = rt_src("Cargo.toml")?;
    let deps = &cargo[index(&cargo, "[dependencies]")?..];
    let deps = &deps[..deps.find("\n[[").unwrap_or(deps.len())];
    let cleanup = [
        src.as_str(),
        &rt_src("src/cleanup_cli.rs")?,
        &rt_src("src/bin/cleanup_docker.rs")?,
    ]
    .concat();
    let banned_crates = [
        "cron",
        "schedule",
        "clokwerk",
        "job_scheduler",
        "tokio-cron",
        "apscheduler",
        "croniter",
    ];
    req(
        !deps
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .any(|l| banned_crates.iter().any(|b| l.contains(b)))
            && !cleanup.contains("thread::sleep")
            && !cleanup.contains("crontab"),
        "no scheduling library may be imported -- this routine is never periodic",
    )?;

    let dockerfile = rendered("dockerfile")?;
    let dockerfile_from = findall("(?m)^FROM\\s+(\\S+)", &dockerfile)
        .into_iter()
        .next()
        .ok_or_else(|| {
            Fail::new(
                "AttributeError",
                "'NoneType' object has no attribute 'group'",
            )
        })?;
    let repo = repo_root();
    let tmp = TempDir::new("pp-cleanup-c8-")?;
    let rmi_log = tmp.path().join("rmi.log");
    let (repo_part, tag_part) = dockerfile_from
        .split_once(':')
        .unwrap_or((dockerfile_from.as_str(), ""));
    let tag_part = if tag_part.is_empty() {
        "latest"
    } else {
        tag_part
    };
    let debris_ref = "easy-vllm:leftover-debris-9999";
    let img = |r: &str, t: &str, id: &str, size: &str, created: &str| {
        format!(
            "{{\"Repository\": {}, \"Tag\": {}, \"ID\": {}, \"Size\": {}, \"CreatedSince\": {}}}",
            json_str(r),
            json_str(t),
            json_str(id),
            json_str(size),
            json_str(created)
        )
    };
    let listing = format!(
        "{}\n{}\n",
        img(repo_part, tag_part, "sha256:keep", "1GB", "1 day ago"),
        img(
            "easy-vllm",
            "leftover-debris-9999",
            "sha256:debris",
            "2GB",
            "40 days ago"
        )
    );
    write(&tmp.path().join("listing.jsonl"), &listing)?;
    let docker = tmp.path().join("docker");
    write(&docker, &format!(
        "#!/bin/sh\nif [ \"$1\" = image ] && [ \"$2\" = ls ]; then cat {}; exit 0; fi\nif [ \"$1\" = rmi ]; then echo \"$*\" >> {}; exit 1; fi\necho 'docker unavailable in test harness'\nexit 1\n",
        shlex_quote(&tmp.path().join("listing.jsonl").to_string_lossy()), shlex_quote(&rmi_log.to_string_lossy())
    ))?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| Fail::new("OSError", e.to_string()))?;
    }
    let _path = FakePath::install(tmp.path());

    req(
        recipe_boundary::preserves_image(&repo, &dockerfile_from)?,
        "preserve_set() must really collect the tracked Dockerfile's FROM base as a preserved ref",
    )?;

    let report = recipe_boundary::cleanup_report(&repo)?;
    let rm_lines: Vec<&str> = report
        .lines()
        .filter(|l| l.trim().starts_with("RM"))
        .collect();
    let keep_lines: Vec<&str> = report
        .lines()
        .filter(|l| l.trim().starts_with("KEEP"))
        .collect();
    let rmi_called = rmi_log.exists();
    req(!rmi_called, "dry-run must never call docker rmi")?;
    req(
        rm_lines.iter().any(|l| l.contains(debris_ref)),
        "an unpreserved debris image must appear as an RM candidate",
    )?;
    req(
        !rm_lines.iter().any(|l| l.contains(&dockerfile_from)),
        "the preserved Dockerfile FROM base must never appear as an RM candidate",
    )?;
    req(
        keep_lines.iter().any(|l| l.contains(&dockerfile_from)),
        "the preserved Dockerfile FROM base must appear in the KEEP table",
    )?;
    req(
        report.contains("DRY-RUN 종료"),
        "predicate requirement failed at original line 510",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_MODEL_ACQUISITION_TERNARY_GATE_C3() -> R {
    // `inspect.signature(crosscheck)`: the Rust owner's parameter list.
    let src = rt_src("src/model_card.rs")?;
    let sig_start = index(&src, "pub fn crosscheck(")? + "pub fn crosscheck(".len();
    let sig = &src[sig_start..index_from(&src, ") -> ", sig_start)?];
    let params: Vec<&str> = sig
        .split(',')
        .filter_map(|p| p.split(':').next())
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    req(
        params.len() >= 4 && !params.contains(&"model_source") && !params.contains(&"mode"),
        "predicate requirement failed at original line 1164",
    )?;

    let cfg = fixture_json("{\"quantization_config\": {\"quant_method\": \"fp8\"}}")?;
    let cprec = recipe_runtime::model_card::config_precision_value(&cfg)?;
    req(
        cprec.starts_with("fp8"),
        "predicate requirement failed at original line 1168",
    )?;
    let card = "| DeepSeek-V4-Flash | FP4 + FP8 Mixed (experts FP4) |\n";
    req(
        recipe_runtime::model_card::card_has_precision_evidence(card, "DeepSeek-V4-Flash"),
        "predicate requirement failed at original line 1171",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_MODEL_ACQUISITION_TERNARY_GATE_C5() -> R {
    use agent_runtime_support::json::wire::Record;
    use agent_runtime_support::serde_json::json;
    use recipe_runtime::operation_record::{string, ObjectFields};
    let fetch_called = std::cell::Cell::new(false);
    let r = recipe_runtime::model_card::crosscheck_external_vram(
        &Record::Null,
        &Record::Null,
        &Record::Float(0.05),
        &|_| {
            fetch_called.set(true);
            Ok(Record::Null)
        },
    )?;
    req(
        !fetch_called.get(),
        "the network boundary must not be reached without a repo_id",
    )?;
    req(
        r.field("verdict")
            .and_then(Record::text)
            .and_then(|value| value.as_str())
            == Some("UNAVAILABLE"),
        "predicate requirement failed at original line 1234",
    )?;
    req(
        matches!(r.field("external_total"), Some(Record::Null)),
        "no fabricated external total on lookup failure",
    )?;
    let reason = r
        .field("reason")
        .and_then(Record::text)
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    req(
        reason.contains("repo_id") || reason.contains("미지정"),
        "predicate requirement failed at original line 1236",
    )?;

    let r_ok = recipe_runtime::model_card::crosscheck_external_vram(
        &Record::Null,
        &string("org/model"),
        &Record::Float(0.05),
        &|_| {
            Ok(Record::from(
                json!({"ok": true, "total": 1000000, "parameters": {"BF16": 500000, "F8_E4M3": 500000}}),
            ))
        },
    )?;
    req(
        r_ok.field("verdict")
            .and_then(Record::text)
            .and_then(|value| value.as_str())
            == Some("OK")
            && r_ok
                .field("mode")
                .and_then(Record::text)
                .and_then(|value| value.as_str())
                == Some("ephemeral-estimate"),
        "predicate requirement failed at original line 1247",
    )?;
    req(
        matches!(r_ok.field("external_total"), Some(Record::Integer(number)) if number == "1000000"),
        "predicate requirement failed at original line 1248",
    )?;
    req(
        r_ok.field("external_native_weight_bytes_est")
            .is_some_and(|value| !matches!(value, Record::Null)),
        "a successful ephemeral lookup must produce a real (non-None) pre-download size estimate",
    )?;
    req(
        r_ok.field("external_native_weight_gib_est")
            .is_some_and(|value| !matches!(value, Record::Null)),
        "predicate requirement failed at original line 1251",
    )
}

fn build_yaml_lines(recipe_json: &str) -> R<Vec<String>> {
    let recipe = fixture_json(recipe_json)?;
    let yaml = recipe_runtime::recipe_set::build_yaml_value(
        "/app/models/org/model",
        "org/model",
        &recipe,
        8000,
    )?;
    Ok(splitlines(&yaml).into_iter().map(str::to_string).collect())
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_KV_ABSOLUTE_CLAMP_PORTABILITY_C1() -> R {
    // `_reject_target_gpu_phase1`: in the Rust owner the Phase-1 refusal is the first step of both Phase-1 commands
    // (estimate, generate) right after the config is read: a defined `target_gpu` dies with status 7 before any emission.
    let src = rt_src("src/recipe_cmd.rs")?;
    for cmd in ["cmd_estimate", "cmd_generate"] {
        let body = rust_fn_body(&src, cmd)?;
        let load = index(&body, "let cfg = load_config(config_path)?;")?
            + "let cfg = load_config(config_path)?;".len();
        let check = "if get(&cfg, \"target_gpu\").map_or(false, |v| v.is_truthy()) {";
        let at = index(&body, check)
            .map_err(|_| Fail::predicate("predicate requirement failed at original line 1278"))?;
        req(
            strip(&body[load..at]).is_empty(),
            "predicate requirement failed at original line 1278",
        )?;
        let guard = &body[at..];
        let guard = &guard[..guard.find("\n    }\n").unwrap_or(guard.len())];
        req(
            guard.contains("return Err(die(")
                && strip(&guard[index(guard, "die(")? + 4..]).starts_with("7,")
                && guard.contains("Phase-1"),
            "predicate requirement failed at original line 1278",
        )?;
    }
    let with_kv = build_yaml_lines("{\"quantization\": \"native\", \"gpu_memory_utilization\": 0.85, \"max_model_len\": 8192, \"kv_cache_memory_bytes\": 123456789}")?;
    req(
        with_kv
            .iter()
            .any(|l| l == "kv-cache-memory-bytes: 123456789"),
        "the measured absolute byte value must be emitted verbatim, unmodified",
    )?;
    let no_kv = build_yaml_lines(
        "{\"quantization\": \"native\", \"gpu_memory_utilization\": 0.85, \"max_model_len\": 8192}",
    )?;
    req(!no_kv.iter().any(|l| l.contains("kv-cache-memory-bytes")), "without a measured absolute value, no kv-cache-memory-bytes line (gmu-derived or otherwise) may appear -- KV sizing is never approximated from the gmu ratio alone")
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_KV_ABSOLUTE_CLAMP_PORTABILITY_C2() -> R {
    let (per_card, gmu, model) = recipe_boundary::budget("NVIDIA RTX PRO 6000", 0.95, None)?;
    req(
        per_card == 96.0 && gmu == 0.95 && model == "NVIDIA RTX PRO 6000",
        "discrete GPU: no hard clamp, per-card VRAM from references.md",
    )?;
    let (_per_card2, gmu2, _model2) = recipe_boundary::budget("NVIDIA GB10", 0.95, Some(120.0))?;
    // plan_26120817 D6: the clamp is the one code constant (no second literal here), and the node rule is unified → that
    // constant, discrete → no gmu emitted (left to the target vLLM).
    use recipe_runtime::gmu_policy::{MemoryModel, UNIFIED_GMU};
    req(
        gmu2 == UNIFIED_GMU,
        "unified-memory GPU must hard-clamp target_gmu to gmu_policy::UNIFIED_GMU",
    )?;
    req(
        MemoryModel::Unified.default_gmu() == Some(UNIFIED_GMU)
            && MemoryModel::Discrete.default_gmu().is_none(),
        "node gmu rule: unified → UNIFIED_GMU, discrete → absent (upstream default)",
    )?;
    let discrete = build_yaml_lines(
        "{\"quantization\": \"native\", \"gpu_memory_utilization\": null, \"max_model_len\": 8192}",
    )?;
    req(
        !discrete.iter().any(|l| l.starts_with("gpu-memory-utilization:")),
        "a discrete (null) gmu must not be emitted — vLLM applies its own default",
    )?;
    let lines = build_yaml_lines(&format!("{{\"quantization\": \"native\", \"gpu_memory_utilization\": {gmu2:?}, \"max_model_len\": 8192, \"kv_cache_memory_bytes\": 987654321}}"))?;
    req(
        lines.iter().any(|l| l == "gpu-memory-utilization: 0.9")
            && lines
                .iter()
                .any(|l| l == "kv-cache-memory-bytes: 987654321"),
        "gpu-memory-utilization must be co-emitted alongside kv-cache-memory-bytes, never dropped",
    )?;
    req(lines.iter().any(|l| l.contains("startup free-memory 게이트") && l.contains("cap")), "the generated yaml must carry the real comment marking gmu as gate/cap only once the absolute KV clamp controls sizing")?;
    let lines_no_kv = build_yaml_lines(
        "{\"quantization\": \"native\", \"gpu_memory_utilization\": 0.85, \"max_model_len\": 8192}",
    )?;
    req(
        lines_no_kv
            .iter()
            .any(|l| l == "gpu-memory-utilization: 0.85"),
        "predicate requirement failed at original line 1331",
    )?;
    req(
        !lines_no_kv
            .iter()
            .any(|l| l.contains("startup free-memory 게이트")),
        "predicate requirement failed at original line 1332",
    )
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_KV_ABSOLUTE_CLAMP_PORTABILITY_C3() -> R {
    let (budget_gib, margin, model) =
        recipe_boundary::budget("NVIDIA RTX PRO 6000", 0.90, Some(50.0))?;
    req(
        budget_gib == 50.0 && margin == 0.9 && model == "NVIDIA RTX PRO 6000",
        "predicate requirement failed at original line 1353",
    )?;
    kv_c3_scenario(budget_gib, margin, 40.0)
}

/// The transfer half of C3 for one host-measured weight figure (the predicate: 40 GiB; the checks: others).
pub fn kv_c3_scenario(budget_gib: f64, margin: f64, weights_gib: f64) -> R {
    use recipe_runtime::simulate_math::{resolve_clamp_kv, Profile};
    let gib = recipe_runtime::estimate_vram::GIB as f64;
    let profile = Profile {
        weights_gib: Some(weights_gib),
        non_kv_overhead_gib: Some(4.0),
        kv_cache_gib: Some(1.0),
        kv_cache_tokens: Some(1000),
        ..Default::default()
    };
    let expected_kv = (10.0 * gib * recipe_runtime::estimate_vram::KV_BLOCK_ALIGN_BUFFER) as i64;
    // the measured per-token rate is present, so the dims formula (`required_kv_bytes(parsed={}, ...)`) is never consulted
    let formula = |_tokens: i64| -> i64 { i64::MAX };
    let r_tp1 = resolve_clamp_kv(
        &profile,
        10000,
        Some(1),
        budget_gib,
        margin,
        1,
        None,
        &formula,
    );
    req(r_tp1.kv.is_none() && r_tp1.fail.as_ref().map(|f| f.0) == Some("vram_infeasible"), "tp_divisor=1: undivided host weights/overhead must exceed the target budget for this required KV -- if this doesn't fail, the transfer isn't using the real host measurement")?;
    let r_tp2 = resolve_clamp_kv(
        &profile,
        10000,
        Some(1),
        budget_gib,
        margin,
        2,
        None,
        &formula,
    );
    req(r_tp2.fail.is_none() && r_tp2.kv == Some(expected_kv), "tp_divisor=2: dividing the SAME host-measured weights/overhead by the target TP must free enough budget to satisfy the identical KV request -- proving the transfer actually applies the host invariants (not a reversal/ignoring of them, not an independent re-approximation)")?;
    let r_tp1_again = resolve_clamp_kv(
        &profile,
        10000,
        Some(1),
        budget_gib,
        margin,
        1,
        None,
        &formula,
    );
    req(r_tp1_again == r_tp1, "porting the identical host profile through a different tp_divisor and back must not leak state -- each port is an independent recomputation, not a carried-forward verdict")
}

#[expect(
    non_snake_case,
    reason = "The registry binds this predicate name as its evidence ID."
)]
pub fn predicate_KV_ABSOLUTE_CLAMP_PORTABILITY_C4() -> R {
    let src = rt_src("src/recipe_cmd.rs")?;
    let lookup_src = rust_fn_body(&src, "lookup_gpu_spec")?;
    req(
        !lookup_src.to_lowercase().contains("manifest"),
        "_lookup_gpu_spec must never read manifest state",
    )?;
    let (per_card, is_unified) =
        recipe_runtime::recipe_cmd::lookup_gpu_spec("NVIDIA GB10", &repo_root());
    req(is_unified == Some(true) && per_card.is_none(), "GB10's references.md section is marked unified-memory but has no per-card VRAM line (quick-win override required) -- proves this is a static reference lookup, not a live scan")?;
    let (per_card2, is_unified2) =
        recipe_runtime::recipe_cmd::lookup_gpu_spec("nonexistent-gpu-xyz", &repo_root());
    req(
        per_card2.is_none() && is_unified2.is_none(),
        "predicate requirement failed at original line 1406",
    )?;
    let budget_src = rust_fn_body(&src, "resolve_target_gpu_budget")?;
    req(!budget_src.to_lowercase().contains("manifest") && !budget_src.contains("read_manifest"), "resolve_target_gpu_budget (config-time intent plane) must never read manifest state -- it is a pure function of cfg.target_gpu + the static references.md lookup")?;
    let tp_src = rust_fn_body(&src, "target_tp")?;
    req(tp_src.contains("read_manifest("), "_target_tp must read manifest state (node_count) -- its contrast with resolve_target_gpu_budget's manifest-free source is the proof of a deliberate split, not an accidental absence of manifest access anywhere in the module")
}
