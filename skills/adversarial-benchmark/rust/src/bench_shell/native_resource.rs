use super::{argument_text, native_attachment, Console, Context, Done, Stop};
use crate::native_guidellm::Runner;
use agent_runtime_support::json::wire::{self, Format, Record};
use agent_runtime_support::{
    json,
    serde_json::{self, json, Value},
};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const EXIT_RESOURCE_DECISION: u8 = 8;
const REQUEST: &str = "native_guidellm_resource_request";
const REPLY: &str = "native_guidellm_resource_reply";
const OWNER: &str = "upstream-version-watch";
const REDUCE: &str = "reduce-vllm";
const LITE: &str = "lite-only";

#[derive(Clone, Copy)]
enum Stage {
    BeforeFull,
    DuringFull,
}

struct Scope<'a> {
    repo: &'a Path,
    topology: &'a str,
    cell: &'a str,
    run: &'a str,
    campaign: &'a str,
}

impl Scope<'_> {
    fn verified(&self) -> Result<Value, String> {
        let attachment = native_attachment::verified(
            self.repo,
            self.topology,
            self.cell,
            self.run,
            self.campaign,
        )?;
        let boot =
            fs::read_to_string("/proc/sys/kernel/random/boot_id").map_err(|e| e.to_string())?;
        let mut scope = json!({
            "topology": self.topology, "cell": self.cell, "run_id": self.run,
            "campaign_id": self.campaign, "attachment": attachment.line, "boot_id": boot.trim(),
        });
        if let Some(floor) = attachment.host_floor_mib {
            scope["host_mem_available_floor_mib"] = json!(floor);
        }
        Ok(scope)
    }

    fn directory(&self) -> PathBuf {
        self.repo
            .join("output")
            .join(self.topology)
            .join("benchlog/native_resource")
            .join(self.campaign)
            .join(self.cell)
            .join(self.run)
    }
}

fn read_record(path: &Path) -> Result<Option<Value>, String> {
    read_document(path, |text| {
        json::from_str_unique(text).map_err(|e| e.to_string())
    })
}

fn read_completion(path: &Path) -> Result<Option<Record>, String> {
    read_document(path, |text| {
        wire::from_str_unique(text)
            .map(|document| Record::decode(document.root()))
            .map_err(|e| e.to_string())
    })
}

fn read_document<T>(
    path: &Path,
    decode: impl FnOnce(&str) -> Result<T, String>,
) -> Result<Option<T>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {
            let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
            decode(&text).map(Some)
        }
        Ok(_) => Err(format!("invalid resource decision file {}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn nonce() -> Result<String, String> {
    let value = fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|e| e.to_string())?;
    let value = value.trim();
    if value.len() != 36 || !value.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
        return Err("invalid kernel request identifier".into());
    }
    Ok(value.into())
}

fn publish(path: &Path, record: &Value) -> io::Result<()> {
    publish_document(path, |file| Ok(serde_json::to_writer_pretty(file, record)?))
}

fn publish_document(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let temporary = path.with_file_name(format!(".{}", nonce().map_err(io::Error::other)?));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = (|| {
        write(&mut file)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::hard_link(&temporary, path)
    })();
    let removed = fs::remove_file(&temporary);
    result.and(removed)
}

fn budget_bytes(mib: u64) -> Option<u64> {
    mib.checked_mul(1024 * 1024).filter(|n| *n > 0)
}

fn observe(supervisor: &Path, budget_mib: u64) -> Result<Value, String> {
    let output = Command::new(supervisor)
        .args([
            "--probe-resources",
            "--memory-mib",
            &budget_mib.to_string(),
            "--network",
            "none",
        ])
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("GuideLLM protection verifier unavailable: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "GuideLLM protection or capacity verifier unavailable ({})",
            output.status
        ));
    }
    let text = std::str::from_utf8(&output.stdout).map_err(|e| e.to_string())?;
    json::from_str_unique(text).map_err(|e| e.to_string())
}

fn check_capacity(
    budget: u64,
    host_floor_mib: Option<u64>,
    observation: &Value,
) -> Result<bool, String> {
    let available = observation["host_mem_available_bytes"]
        .as_u64()
        .ok_or("supervisor did not attest Linux MemAvailable")?;
    let headroom = match &observation["ancestor_memory"] {
        Value::Null if observation.get("ancestor_memory").is_some() => u64::MAX,
        row => {
            let max = row["memory_max_bytes"]
                .as_u64()
                .ok_or("missing ancestor memory.max")?;
            let used = row["memory_current_bytes"]
                .as_u64()
                .ok_or("missing ancestor memory.current")?;
            if row["scope"].as_str().is_none_or(str::is_empty) {
                return Err("missing measured ancestor cgroup scope".into());
            }
            max.saturating_sub(used)
        }
    };
    if observation["source"] != "guidellm_host_supervisor/linux-cgroup-v2"
        || observation["memory_max_bytes"].as_u64() != Some(budget)
        || observation["memory_swap_max_bytes"].as_u64() != Some(0)
    {
        return Err(
            "supervisor resource attestation does not match the budget or swap policy".into(),
        );
    }
    let host_required = match host_floor_mib {
        Some(floor) => budget_bytes(floor)
            .and_then(|floor| budget.checked_add(floor))
            .ok_or("host memory floor plus GuideLLM budget overflows bytes")?,
        None => budget,
    };
    Ok(available < host_required || headroom < budget)
}

fn pending(
    scope: &Value,
    budget_mib: u64,
    observation: &Value,
    request_id: &str,
    stage: Stage,
) -> Value {
    let (stage, prompt) = match stage {
        Stage::BeforeFull => ("before_full", "Native GuideLLM full cannot fit alongside this vLLM run. Choose one option."),
        Stage::DuringFull => ("during_full", "Native GuideLLM full failed and its managed cgroup reported local memory exhaustion. Choose one option."),
    };
    json!({
        "schema_version": 1, "kind": REQUEST, "scope": scope,
        "hitl": {
            "needed": true, "blocking": true, "request_id": request_id,
            "prompt": prompt,
            "options": [
                {"id": REDUCE, "label": "Authorize upstream-version-watch to reduce this vLLM footprint, then verify updated serving ownership, readiness and measured headroom before retrying full."},
                {"id": LITE, "label": "Run or retain verified lite and end the benchmark. Record lite only and do not publish a full hint."}
            ]
        },
        "stage": stage, "bench_budget_mib": budget_mib, "observation": observation,
    })
}

fn decision(request: &Value, scope: &Value, id: &str, choice: &str) -> Result<Value, String> {
    if request["kind"] != REQUEST
        || request["schema_version"] != 1
        || request["scope"] != *scope
        || request["hitl"]["request_id"] != id
        || request["hitl"]["needed"] != true
        || request["hitl"]["blocking"] != true
    {
        return Err(
            "reply does not match an unresolved request and its current live serving run".into(),
        );
    }
    let owner = match choice {
        REDUCE => OWNER,
        LITE => "adversarial-benchmark",
        _ => return Err("choose reduce-vllm or lite-only".into()),
    };
    Ok(json!({
        "schema_version": 1, "kind": REPLY, "request_id": id, "scope": scope,
        "choice": choice, "owner": owner, "bench_budget_mib": request["bench_budget_mib"],
        "requires_new_serve_run": choice == REDUCE, "full_allowed_on_this_run": false,
    }))
}

fn print(console: &mut Console, value: &Value) {
    console.print(value.to_string());
}

fn report(result: Result<(), String>, console: &mut Console) -> Done {
    result.map_err(|e| {
        console.warn(&format!(
            "[bench_shell] Native GuideLLM resource decision: {e}\n"
        ));
        Stop::Exit(2)
    })
}

fn show_pending(
    dir: &Path,
    live: &Value,
    record: &Value,
    console: &mut Console,
) -> Result<bool, String> {
    if record["kind"] != REQUEST || record["scope"] != *live {
        return Err("existing resource request belongs to a different serving instance".into());
    }
    if read_record(&dir.join("reply.json"))?.is_some() {
        return Err(
            "this serving run has a recorded resource decision; follow the selected owner action"
                .into(),
        );
    }
    console.warn(&format!(
        "[bench_shell] Native GuideLLM requires a decision. Request: {}\n",
        dir.join("request.json").display()
    ));
    print(console, record);
    Ok(true)
}

fn publish_pending(
    dir: &Path,
    live: &Value,
    budget_mib: u64,
    observation: &Value,
    stage: Stage,
    console: &mut Console,
) -> Result<bool, String> {
    let path = dir.join("request.json");
    let record = pending(live, budget_mib, observation, &nonce()?, stage);
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let record = match publish(&path, &record) {
        Ok(()) => record,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            read_record(&path)?.ok_or("simultaneous resource request disappeared")?
        }
        Err(e) => return Err(e.to_string()),
    };
    show_pending(dir, live, &record, console)
}

fn decision_status(result: Result<bool, String>, console: &mut Console) -> Done {
    match result {
        Ok(true) => Err(Stop::Exit(i32::from(EXIT_RESOURCE_DECISION))),
        Ok(false) => Ok(()),
        Err(e) => report(Err(e), console),
    }
}

pub(super) fn check(context: &Context<'_>, console: &mut Console) -> Done {
    let result = args(context.args, |scope, extra| {
        let [expected, budget, client, runner, version] = extra else {
            return Err("native-resource-check requires REPO TOPOLOGY CELL RUN CAMPAIGN ATTACHMENT BUDGET CLIENT RUNNER VERSION".into());
        };
        let live = scope.verified()?;
        if live["attachment"] != argument_text(expected)? {
            return Err("serving attachment changed before capacity check".into());
        }
        let dir = scope.directory();
        if let Some(record) = read_record(&dir.join("request.json"))? {
            return show_pending(&dir, &live, &record, console);
        }
        let budget_mib = argument_text(budget)?
            .parse::<u64>()
            .map_err(|e| e.to_string())?;
        let bytes = budget_bytes(budget_mib).ok_or("invalid declared benchmark budget")?;
        let installation = crate::native_guidellm_install::installed(
            Path::new(client),
            Path::new(runner),
            argument_text(version)?,
        )?;
        let observation = observe(&installation.supervisor, budget_mib)?;
        if scope.verified()? != live {
            return Err("serving attachment changed during the capacity check".into());
        }
        if !check_capacity(
            bytes,
            live["host_mem_available_floor_mib"].as_u64(),
            &observation,
        )? {
            return Ok(false);
        }
        publish_pending(
            &dir,
            &live,
            budget_mib,
            &observation,
            Stage::BeforeFull,
            console,
        )
    });
    decision_status(result, console)
}

pub(super) fn measure(context: &Context<'_>, console: &mut Console) -> Done {
    let scope_len = 6;
    if !matches!(context.args.get(scope_len..), Some([separator, subcommand, ..])
        if separator == "--" && subcommand == "run")
    {
        return report(
            Err(
                "native-tool-run requires REPO TOPOLOGY CELL RUN CAMPAIGN ATTACHMENT -- run ARGS"
                    .into(),
            ),
            console,
        );
    }
    let guide_args = &context.args[scope_len + 1..];
    let result = args(&context.args[..scope_len], |scope, extra| {
        let [expected] = extra else {
            return Err("missing Native attachment".into());
        };
        let live = scope.verified()?;
        if live["attachment"] != argument_text(expected)? {
            return Err("serving attachment changed before GuideLLM measurement".into());
        }
        let dir = scope.directory();
        if let Some(record) = read_record(&dir.join("request.json"))? {
            return show_pending(&dir, &live, &record, console);
        }
        let runner = Runner::from_env().map_err(|error| error.message())?;
        let budget_mib = runner.budget_mib();
        let bytes = budget_bytes(budget_mib).ok_or("invalid declared benchmark budget")?;
        let capacity = observe(runner.supervisor(), budget_mib)?;
        if scope.verified()? != live {
            return Err("serving attachment changed during the capacity check".into());
        }
        if check_capacity(
            bytes,
            live["host_mem_available_floor_mib"].as_u64(),
            &capacity,
        )? {
            return publish_pending(
                &dir,
                &live,
                budget_mib,
                &capacity,
                Stage::BeforeFull,
                console,
            );
        }
        let Some(observation) = runner.measure(guide_args)? else {
            return Ok(false);
        };
        publish_measurement_failure(
            &dir,
            &live,
            &scope.verified()?,
            budget_mib,
            &observation,
            console,
        )
    });
    decision_status(result, console)
}

fn publish_measurement_failure(
    dir: &Path,
    launch_scope: &Value,
    current_scope: &Value,
    budget_mib: u64,
    observation: &Value,
    console: &mut Console,
) -> Result<bool, String> {
    if current_scope != launch_scope {
        return Err(
            "serving attachment changed after GuideLLM exited; no resource decision recorded"
                .into(),
        );
    }
    publish_pending(
        dir,
        launch_scope,
        budget_mib,
        observation,
        Stage::DuringFull,
        console,
    )
}

pub(super) fn reply(context: &Context<'_>, console: &mut Console) -> Done {
    let result = args(context.args, |scope, extra| {
        let [id, choice] = extra else {
            return Err(
                "native-resource-reply requires REPO TOPOLOGY CELL RUN CAMPAIGN REQUEST_ID CHOICE"
                    .into(),
            );
        };
        let live = scope.verified()?;
        let dir = scope.directory();
        let request =
            read_record(&dir.join("request.json"))?.ok_or("resource request is absent")?;
        let reply = decision(&request, &live, argument_text(id)?, argument_text(choice)?)?;
        if scope.verified()? != live {
            return Err("serving instance changed before recording the reply".into());
        }
        publish(&dir.join("reply.json"), &reply).map_err(|e| e.to_string())?;
        print(console, &reply);
        Ok(())
    });
    report(result, console)
}

fn args<T>(
    arguments: &[OsString],
    use_scope: impl FnOnce(Scope<'_>, &[OsString]) -> Result<T, String>,
) -> Result<T, String> {
    let [repo, topology, cell, run, campaign, extra @ ..] = arguments else {
        return Err(
            "resource decision requires a repository, topology, cell, run and campaign".into(),
        );
    };
    let campaign = argument_text(campaign)?;
    if campaign.is_empty() {
        return Err("resource decision requires the expected campaign ID".into());
    }
    use_scope(
        Scope {
            repo: Path::new(repo),
            topology: argument_text(topology)?,
            cell: argument_text(cell)?,
            run: argument_text(run)?,
            campaign,
        },
        extra,
    )
}

pub(super) fn lite_admit(context: &Context<'_>, console: &mut Console) -> Done {
    let result = args(context.args, |scope, extra| {
        if !extra.is_empty() {
            return Err(
                "native-resource-lite-admit requires REPO TOPOLOGY CELL RUN CAMPAIGN".into(),
            );
        }
        let live = scope.verified()?;
        let dir = scope.directory();
        let Some(request) = read_record(&dir.join("request.json"))? else {
            return Ok(false);
        };
        let id = request["hitl"]["request_id"]
            .as_str()
            .ok_or("invalid resource request ID")?;
        let expected = decision(&request, &live, id, LITE)?;
        match read_record(&dir.join("reply.json"))? {
            None => {
                print(console, &request);
                Ok(true)
            }
            Some(reply) if reply == expected && read_completion(&dir.join("lite.json"))?.is_none() => Ok(false),
            Some(_) => Err("this serving run requires the selected owner action or has already completed verified lite".into()),
        }
    });
    match result {
        Ok(true) => Err(Stop::Exit(i32::from(EXIT_RESOURCE_DECISION))),
        Ok(false) => Ok(()),
        Err(e) => report(Err(e), console),
    }
}

fn verified_lite(raw: &Value, scope: &Value) -> bool {
    let attachment = scope["attachment"].as_str().unwrap_or_default();
    let fields: Vec<_> = attachment.split('\t').collect();
    let [endpoint, _, _, _, process, _] = fields.as_slice() else {
        return false;
    };
    raw["serve_plane"] == "native"
        && raw["config_name"] == scope["cell"]
        && raw["topology"] == scope["topology"]
        && raw["native_run_id"] == scope["run_id"]
        && raw["native_campaign_id"] == scope["campaign_id"]
        && raw["native_boot_id"] == scope["boot_id"]
        && raw["native_process_id"] == *process
        && raw["host_endpoint"] == *endpoint
        && matches!(
            crate::lite_metrics::read_lite_verdict_record(
                crate::campaign_record::CampaignField::Native(raw)
            ),
            Some(crate::lite_metrics::LiteVerdict::Pass)
        )
}

pub(super) fn lite(context: &Context<'_>, console: &mut Console) -> Done {
    let result = args(context.args, |scope, extra| {
        let [id, raw] = extra else {
            return Err(
                "native-resource-lite requires REPO TOPOLOGY CELL RUN CAMPAIGN REQUEST_ID LITE_RAW"
                    .into(),
            );
        };
        let live = scope.verified()?;
        let dir = scope.directory();
        let request =
            read_record(&dir.join("request.json"))?.ok_or("resource request is absent")?;
        let id = argument_text(id)?;
        let expected = decision(&request, &live, id, LITE)?;
        if read_record(&dir.join("reply.json"))? != Some(expected) {
            return Err("verified lite requires the exact approved lite-only reply".into());
        }
        let lite = read_record(Path::new(raw))?.ok_or("lite raw is absent")?;
        if !verified_lite(&lite, &live) {
            return Err("lite raw is not PASS for this exact serving instance".into());
        }
        let mut completion = Record::from(json!({
            "schema_version": 1, "kind": "native_guidellm_resource_lite",
            "request_id": id, "scope": live, "lite_raw": null, "benchmark_mode": "lite",
        }));
        completion.set(
            "lite_raw",
            crate::campaign_record::record_path(Path::new(raw)),
        );
        let path = dir.join("lite.json");
        let encoded;
        let published = if let Ok(native) = completion.project_checked() {
            encoded = native.to_string();
            publish(&path, &native)
        } else {
            encoded = completion
                .encode_text(Format::Ascii)
                .map_err(|error| crate::campaign_record::record_encode_failure(error).message())?
                .into_utf8()
                .expect("ASCII JSON");
            publish_document(&path, |file| file.write_all(encoded.as_bytes()))
        };
        match published {
            Ok(()) => (),
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists
                    && read_completion(&path)? == Some(completion) => {}
            Err(e) => return Err(e.to_string()),
        }
        console.print(encoded);
        Ok(())
    });
    report(result, console)
}

pub(super) fn successor(context: &Context<'_>, console: &mut Console) -> Done {
    let result = args(context.args, |scope, extra| {
        let [old_run, id] = extra else {
            return Err("native-resource-successor requires REPO TOPOLOGY CELL NEW_RUN CAMPAIGN OLD_RUN REQUEST_ID".into());
        };
        let (old_run, id) = (argument_text(old_run)?, argument_text(id)?);
        if !native_attachment::safe_id(old_run) || old_run.len() > 64 || old_run == scope.run {
            return Err("the upstream owner must supply a different serving run ID".into());
        }
        let live = scope.verified()?;
        let old_dir = Scope {
            run: old_run,
            ..scope
        }
        .directory();
        let request = read_record(&old_dir.join("request.json"))?
            .ok_or("previous resource request is absent")?;
        let reply = read_record(&old_dir.join("reply.json"))?;
        let budget_mib = successor_budget(&request, reply.as_ref(), &live, old_run, id)?;
        let budget = budget_bytes(budget_mib).ok_or("invalid declared budget")?;
        let install = crate::native_guidellm_install::installed(Path::new(""), Path::new(""), "")?;
        let observation = observe(&install.supervisor, budget_mib)?;
        if check_capacity(
            budget,
            live["host_mem_available_floor_mib"].as_u64(),
            &observation,
        )? || scope.verified()? != live
        {
            return Err("the new serving instance has not established stable ownership and sufficient headroom".into());
        }
        let successor = json!({
            "schema_version": 1, "kind": "native_guidellm_resource_successor",
            "request_id": id, "previous_scope": request["scope"], "scope": live,
            "bench_budget_mib": budget_mib, "observation": observation, "owner": OWNER,
        });
        publish(&old_dir.join("successor.json"), &successor).map_err(|e| e.to_string())?;
        print(console, &successor);
        Ok(())
    });
    report(result, console)
}

fn process_identity(scope: &Value) -> Option<&str> {
    scope["attachment"]
        .as_str()?
        .split('\t')
        .nth(4)
        .filter(|value| !value.is_empty())
}

fn successor_budget(
    request: &Value,
    reply: Option<&Value>,
    live: &Value,
    old_run: &str,
    id: &str,
) -> Result<u64, String> {
    let old = &request["scope"];
    if old["run_id"] != old_run
        || live["run_id"] == old_run
        || ["campaign_id", "topology", "cell"]
            .iter()
            .any(|key| old[*key] != live[*key])
        || process_identity(old).is_none()
        || process_identity(live).is_none()
        || (old["boot_id"] == live["boot_id"] && process_identity(old) == process_identity(live))
    {
        return Err(
            "new C1 proof must identify a new serving instance for the same campaign and cell"
                .into(),
        );
    }
    if reply != Some(&decision(request, old, id, REDUCE)?) {
        return Err("new full run requires the exact approved reduce-vllm reply".into());
    }
    request["bench_budget_mib"]
        .as_u64()
        .ok_or("invalid declared budget".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(available: u64, ancestor: Value) -> Value {
        json!({
            "source": "guidellm_host_supervisor/linux-cgroup-v2",
            "host_mem_available_bytes": available,
            "ancestor_memory": ancestor,
            "memory_max_bytes": 100, "memory_swap_max_bytes": 0
        })
    }

    #[test]
    fn compares_the_declared_budget_to_attested_host_and_ancestor() {
        assert_eq!(
            check_capacity(100, None, &observation(100, Value::Null)),
            Ok(false)
        );
        assert_eq!(
            check_capacity(100, None, &observation(99, Value::Null)),
            Ok(true)
        );
        let row =
            json!({"scope": "/user.slice", "memory_max_bytes": 300, "memory_current_bytes": 201});
        assert_eq!(check_capacity(100, None, &observation(200, row)), Ok(true));
        assert!(check_capacity(
            100,
            None,
            &observation(200, json!({"memory_max_bytes": 50}))
        )
        .is_err());
        assert!(check_capacity(101, None, &observation(99, Value::Null)).is_err());
    }

    #[test]
    fn protects_only_the_attested_host_floor_without_charging_it_to_cgroups() {
        let floor = 10240;
        let host_required = budget_bytes(floor).unwrap() + 100;
        let ancestor =
            json!({"scope": "/user.slice", "memory_max_bytes": 300, "memory_current_bytes": 200});
        assert_eq!(
            check_capacity(
                100,
                Some(floor),
                &observation(host_required, ancestor.clone())
            ),
            Ok(false)
        );
        assert_eq!(
            check_capacity(100, Some(floor), &observation(host_required - 1, ancestor)),
            Ok(true)
        );
        assert_eq!(
            check_capacity(100, None, &observation(host_required - 1, Value::Null)),
            Ok(false)
        );
        assert!(check_capacity(
            100,
            Some(u64::MAX),
            &observation(host_required, Value::Null)
        )
        .is_err());
    }

    #[test]
    fn both_choices_require_the_exact_unresolved_request() {
        let scope = json!({"run_id": "one", "cell": "cell", "attachment": "pid:one"});
        let request = pending(&scope, 10, &Value::Null, "request", Stage::DuringFull);
        assert_eq!(request["stage"], "during_full");
        assert_eq!(request["hitl"]["options"].as_array().map(Vec::len), Some(2));
        for (choice, owner) in [(REDUCE, OWNER), (LITE, "adversarial-benchmark")] {
            let reply = decision(&request, &scope, "request", choice).unwrap();
            assert_eq!(reply["owner"], owner);
            assert_eq!(reply["full_allowed_on_this_run"], false);
        }
        assert!(decision(&request, &scope, "old-request", LITE).is_err());
        assert!(decision(&request, &scope, "request", "auto").is_err());
        for (field, wrong) in [
            ("run_id", "two"),
            ("cell", "other"),
            ("attachment", "pid:two"),
        ] {
            let mut changed = scope.clone();
            changed[field] = json!(wrong);
            assert!(decision(&request, &changed, "request", REDUCE).is_err());
        }
    }

    #[test]
    fn selected_reply_is_published_once_and_cannot_be_replaced() {
        let dir = std::env::temp_dir().join(format!("guidellm-resource-test-{}", nonce().unwrap()));
        fs::create_dir(&dir).unwrap();
        let request_path = dir.join("request.json");
        let reply_path = dir.join("reply.json");
        let scope = json!({"run_id": "one", "boot_id": "boot", "attachment": "pid:one"});
        let request = pending(
            &scope,
            10,
            &observation(99, Value::Null),
            "request",
            Stage::BeforeFull,
        );
        publish(&request_path, &request).unwrap();
        assert_eq!(read_record(&request_path).unwrap(), Some(request.clone()));
        let lite = decision(&request, &scope, "request", LITE).unwrap();
        let reduce = decision(&request, &scope, "request", REDUCE).unwrap();
        assert!(read_record(&reply_path).unwrap().is_none());
        publish(&reply_path, &lite).unwrap();
        assert_eq!(
            publish(&reply_path, &reduce).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(read_record(&reply_path).unwrap(), Some(lite));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn current_scope_gates_the_runtime_request_and_fresh_capacity_gates_the_successor() {
        let dir = std::env::temp_dir().join(format!("guidellm-runtime-test-{}", nonce().unwrap()));
        let attach = |pid| format!("http://127.0.0.1:9\t/client\t/log\tcampaign\t{pid}:1:1\t");
        let first = json!({
            "topology":"single", "cell":"cell", "campaign_id":"campaign", "run_id":"old",
            "attachment":attach(1), "boot_id":"boot", "host_mem_available_floor_mib":10240
        });
        let mut successor = first.clone();
        successor["run_id"] = json!("new");
        let mut console = Console::default();
        let event = json!({"source":"fixture"});
        assert!(
            publish_measurement_failure(&dir, &first, &successor, 256, &event, &mut console)
                .is_err()
        );
        assert!(!dir.exists());
        assert_eq!(
            publish_measurement_failure(&dir, &first, &first, 256, &event, &mut console),
            Ok(true)
        );
        let request = read_record(&dir.join("request.json")).unwrap().unwrap();
        assert_eq!(request["stage"], "during_full");
        assert_eq!(request["observation"], event);
        let id = request["hitl"]["request_id"].as_str().unwrap();
        let reduce = decision(&request, &first, id, REDUCE).unwrap();
        let lite = decision(&request, &first, id, LITE).unwrap();
        assert!(successor_budget(&request, Some(&reduce), &successor, "old", id).is_err());
        successor["attachment"] = json!(attach(2));
        assert!(successor_budget(&request, None, &successor, "old", id).is_err());
        assert!(successor_budget(&request, Some(&lite), &successor, "old", id).is_err());
        let budget =
            budget_bytes(successor_budget(&request, Some(&reduce), &successor, "old", id).unwrap())
                .unwrap();
        let required = budget + budget_bytes(10240).unwrap();
        let mut fresh = observation(required - 1, Value::Null);
        fresh["memory_max_bytes"] = json!(budget);
        assert_eq!(
            check_capacity(
                budget,
                successor["host_mem_available_floor_mib"].as_u64(),
                &fresh
            ),
            Ok(true)
        );
        fresh["host_mem_available_bytes"] = json!(required);
        assert_eq!(
            check_capacity(
                budget,
                successor["host_mem_available_floor_mib"].as_u64(),
                &fresh
            ),
            Ok(false)
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn retain_only_verified_lite_from_the_exact_current_instance() {
        let scope = json!({
            "topology": "multi", "cell": "cell", "run_id": "one", "campaign_id": "campaign",
            "boot_id": "boot", "attachment": "http://127.0.0.1:9\t/client\t/log\tcampaign\t1:1:1\t"
        });
        let raw = json!({
            "serve_plane": "native", "topology": "multi", "config_name": "cell",
            "native_run_id": "one", "native_campaign_id": "campaign", "native_boot_id": "boot",
            "native_process_id": "1:1:1", "host_endpoint": "http://127.0.0.1:9", "lite_verdict": "PASS"
        });
        assert!(verified_lite(&raw, &scope));
        for (key, value) in [
            ("native_run_id", "two"),
            ("native_campaign_id", "elsewhere"),
            ("native_boot_id", "old"),
            ("native_process_id", "2:2:2"),
            ("host_endpoint", "http://127.0.0.1:8"),
            ("lite_verdict", "server_failed"),
            ("serve_plane", "docker"),
        ] {
            let mut changed = raw.clone();
            changed[key] = json!(value);
            assert!(!verified_lite(&changed, &scope), "{key}");
        }
    }
}
