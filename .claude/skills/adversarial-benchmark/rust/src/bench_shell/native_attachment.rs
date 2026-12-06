//! Reads a live Native attachment from the upstream serving owner.

use super::{argument_text, Console, Context, Done, Stop};
use agent_runtime_support::{json, serde_json::Value};
use std::fs;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path};
use std::process::{Command, Stdio};

pub(super) fn read(context: &Context<'_>, console: &mut Console) -> Done {
    let result = (|| -> Result<String, String> {
        match context.args {
            [repo, topology, cell, run_id, campaign] => verified(
                Path::new(repo),
                argument_text(topology)?,
                argument_text(cell)?,
                argument_text(run_id)?,
                argument_text(campaign)?,
            )
            .map(|attachment| attachment.line),
            [repo, topology, cell, run_id, campaign, option, expected]
                if topology == "single" && option == "--model-path" && !campaign.is_empty() =>
            {
                let repo = Path::new(repo);
                let (cell, run_id, campaign) = (
                    argument_text(cell)?,
                    argument_text(run_id)?,
                    argument_text(campaign)?,
                );
                let attachment = verified(repo, "single", cell, run_id, campaign)?;
                if attachment.line != argument_text(expected)? {
                    return Err("serving attachment changed before reading its model path".into());
                }
                single_model_path(repo, campaign, cell, run_id)
            }
            _ => Err("native-attachment requires REPO TOPOLOGY CELL RUN_ID CAMPAIGN".into()),
        }
    })();
    match result {
        Ok(value) => {
            console.print(value);
            Ok(())
        }
        Err(reason) => {
            console.warn(&format!(
                "[bench_shell] Native serve attachment: {reason}\n"
            ));
            Err(Stop::Exit(2))
        }
    }
}

fn single_model_path(repo: &Path, campaign: &str, cell: &str, run: &str) -> Result<String, String> {
    let path = repo
        .join(".claude/runtime/native-serving/single")
        .join(campaign)
        .join(cell)
        .join(run)
        .join("serving.yaml");
    let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o777 != 0o600
        || fs::canonicalize(&path).ok().as_ref() != Some(&path)
    {
        return Err("Native owner serving config must be a private canonical file".into());
    }
    let config =
        agent_runtime_support::yaml::from_slice(&fs::read(&path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    config["model"]
        .as_str()
        .filter(|value| !value.contains(['\t', '\n', '\r', '\0']))
        .filter(|value| {
            let path = Path::new(value);
            path.is_absolute()
                && path.is_dir()
                && fs::canonicalize(path).ok().as_deref() == Some(path)
        })
        .map(str::to_owned)
        .ok_or_else(|| "Native owner config has no canonical local model directory".into())
}

pub(super) struct Attachment {
    pub(super) line: String,
    pub(super) host_floor_mib: Option<u64>,
}

pub(super) fn verified(
    repo: &Path,
    topology: &str,
    cell: &str,
    run: &str,
    expected_campaign: &str,
) -> Result<Attachment, String> {
    if !matches!(topology, "single" | "multi") || !safe_id(cell) || !safe_id(run) || run.len() > 64
    {
        return Err("invalid topology, cell or run ID".into());
    }
    let verifier = crate::native_guidellm_install::admission_verifier(repo)
        .map_err(|e| format!("HOST_SAFETY C1 live Native admission unavailable: {e}"))?;
    let active = fs::read_to_string(repo.join("campaigns/ACTIVE"))
        .map_err(|_| "active campaign is unreadable")?;
    let campaign = active.trim();
    if !safe_id(campaign) || (!expected_campaign.is_empty() && expected_campaign != campaign) {
        return Err("Native run requires the expected active campaign".into());
    }

    let output = Command::new(verifier)
        .arg("--verify-live")
        .arg(repo)
        .args([topology, campaign, cell, run])
        .current_dir(repo)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("HOST_SAFETY C1 live Native admission unavailable: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "HOST_SAFETY C1 live Native admission failed ({})",
            output.status
        ));
    }
    let text =
        std::str::from_utf8(&output.stdout).map_err(|_| "invalid Native admission output")?;
    let proof: Value = json::from_str_unique(text).map_err(|_| "invalid Native admission JSON")?;
    let live = protected_attachment(&proof, topology, campaign, cell, run, verify_listener)?;
    if topology == "multi" && attachment(repo, cell, run, campaign)? != live.line {
        return Err(
            "C1 live Native admission conflicts with the completed producer records".into(),
        );
    }
    Ok(live)
}

fn protected_attachment(
    proof: &Value,
    topology: &str,
    campaign: &str,
    cell: &str,
    run: &str,
    listener: impl FnOnce(u16, Process) -> Result<(), String>,
) -> Result<Attachment, String> {
    if proof["schema_version"] != 1
        || proof["kind"] != "native_serve_admission"
        || proof["topology"] != topology
        || proof["campaign_id"] != campaign
        || proof["cell"] != cell
        || proof["run_id"] != run
        || proof["protection"]["c1_active"] != true
        || proof["health"]["http_status"] != 200
        || proof["inference"]["ok"] != true
    {
        return Err(
            "C1 admission does not attest protection and readiness for the expected run".into(),
        );
    }
    let host_floor_mib = proof["protection"]
        .get("host_mem_available_floor_mib")
        .map(|value| {
            value
                .as_u64()
                .filter(|mib| *mib > 0 && mib.checked_mul(1024 * 1024).is_some())
                .ok_or("invalid C1 enforced host MemAvailable floor")
        })
        .transpose()?;
    let leader =
        Process::recorded(&proof["process"]).ok_or("C1 admission leader is no longer live")?;
    let port = proof["port"]
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)
        .ok_or("C1 admission port is invalid")?;
    let field = |key| {
        proof[key]
            .as_str()
            .filter(|text| !text.contains(['\t', '\n', '\r', '\0']))
            .ok_or_else(|| format!("C1 admission field {key} is invalid"))
    };
    let client = field("client_vllm")?;
    let log = field("engine_log")?;
    if !crate::native_guidellm::executable(Path::new(client))
        || !Path::new(log).is_absolute()
        || !fs::symlink_metadata(log).is_ok_and(|meta| meta.is_file())
    {
        return Err("C1 admission client or engine log is not a valid owned attachment".into());
    }
    let source_image = field("source_image")?;
    listener(port, leader)?;
    Ok(Attachment {
        line: format!(
            "http://127.0.0.1:{port}\t{client}\t{log}\t{campaign}\t{}:{}:{}\t{source_image}",
            leader.pid, leader.pgid, leader.starttime
        ),
        host_floor_mib,
    })
}

pub(super) fn safe_id(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}

fn record(path: &Path) -> Result<Value, String> {
    let invalid = || format!("unreadable or invalid record {}", path.display());
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(invalid());
    }
    let text = fs::read_to_string(path).map_err(|_| invalid())?;
    json::from_str_unique(&text).map_err(|_| invalid())
}

fn attachment(
    repo: &Path,
    cell: &str,
    run_id: &str,
    expected_campaign: &str,
) -> Result<String, String> {
    if !safe_id(cell) || !safe_id(run_id) || run_id.len() > 64 {
        return Err("invalid cell or run ID".into());
    }
    let campaigns = repo.join("campaigns");
    let active = fs::read_to_string(campaigns.join("ACTIVE"))
        .map_err(|_| "active campaign is unreadable")?;
    let campaign = active.trim();
    if !safe_id(campaign) || (!expected_campaign.is_empty() && expected_campaign != campaign) {
        return Err("Native run requires the expected active campaign".into());
    }
    let declaration =
        role_contract::load::load_yaml_at(&campaigns.join(campaign).join("campaign.yaml"))
            .map_err(|_| "active campaign declaration is unreadable")?;
    let multi = &declaration["topology_sections"]["multi"];
    if !multi["native_cells"]
        .as_array()
        .is_some_and(|cells| cells.iter().any(|name| name.as_str() == Some(cell)))
    {
        return Err("cell is absent from the active campaign's multi Native cells".into());
    }
    let base = multi["native_run_root_base"]
        .as_str()
        .map(Path::new)
        .filter(|path| path.is_absolute() && !path.components().any(|p| p == Component::ParentDir))
        .ok_or("missing or invalid Native run root in the active campaign")?;
    let root = base.join(run_id);
    let proof_rel = format!("output/multi/benchlog/serve_proof_{cell}.json");
    let proof = record(&repo.join(&proof_rel))?;
    if proof["schema_version"].as_u64() != Some(1)
        || proof["kind"].as_str() != Some("native_multinode_serve_proof")
        || proof["plane"].as_str() != Some("native")
        || proof["topology"].as_str() != Some("multi")
        || proof["status"].as_str() != Some("PASS")
        || proof["cell"].as_str() != Some(cell)
        || proof["config"].as_str() != Some(cell)
        || proof["campaign_id"].as_str() != Some(campaign)
        || proof["run_id"].as_str() != Some(run_id)
        || proof["health"]["ok"].as_bool() != Some(true)
        || proof["health"]["http_status"].as_u64() != Some(200)
        || proof["inference"]["ok"].as_bool() != Some(true)
    {
        return Err(
            "serve proof must be PASS for the expected multi Native cell, campaign and run".into(),
        );
    }
    let marker = record(&root.join(".native-multinode-owned.json"))?;
    if marker["created_by"].as_str() != Some("native_multinode_serve.py/v1")
        || marker["run_id"].as_str() != Some(run_id)
    {
        return Err("Native run root ownership does not match the expected run".into());
    }
    let state = record(&root.join("state.json"))?;
    if state["schema_version"].as_u64() != Some(1)
        || state["kind"].as_str() != Some("native_multinode_state")
        || state["cell"].as_str() != Some(cell)
        || state["campaign_id"].as_str() != Some(campaign)
        || state["run_id"].as_str() != Some(run_id)
        || state["proof_rel"].as_str() != Some(&proof_rel)
        || state["nodes"]["main"]["root"].as_str() != root.to_str()
        || !state["up_completed_utc"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    {
        return Err("live producer state does not match the completed Native serve proof".into());
    }
    let port = state["ports"]["serve"]
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0)
        .ok_or("invalid serve port in producer state")?;
    let identities = state["identities"]
        .as_array()
        .ok_or("missing producer identities")?;
    let mut serving = identities.iter().filter(|row| {
        row["node"].as_str() == Some("main")
            && row["kind"].as_str() == Some("serve")
            && row["role"].as_str() == Some("vllm-serve")
    });
    let server = serving.next().ok_or("missing vLLM process identity")?;
    let leader = Process::recorded(server)
        .filter(|_| serving.next().is_none())
        .ok_or("local vLLM process no longer matches the recorded run identity")?;
    let client = root.join("bin/vllm-client");
    let log = root.join("logs/vllm-serve.log");
    let field_path = |path: &Path| {
        path.to_str()
            .filter(|value| !value.contains(['\t', '\n', '\r', '\0']))
            .map(str::to_owned)
            .ok_or("invalid producer attachment path")
    };
    let client_text = field_path(&client)?;
    let log_text = field_path(&log)?;
    if state["client_vllm"].as_str() != Some(&client_text)
        || server["log_rel"].as_str() != Some("logs/vllm-serve.log")
        || !fs::symlink_metadata(&client)
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        || !fs::symlink_metadata(&log).is_ok_and(|m| m.is_file())
    {
        return Err("producer's local client or engine log is missing or mismatched".into());
    }
    // The producer probes the vLLM port on the local main node. Newer proofs
    // also record the attachment; when present it must agree with live state.
    let endpoint = format!("http://127.0.0.1:{port}");
    for (key, expected) in [
        ("serve_mode", "native"),
        ("base_url", &endpoint),
        ("client_vllm", &client_text),
        ("engine_log", &log_text),
    ] {
        if proof
            .get(key)
            .is_some_and(|field| field.as_str() != Some(expected))
        {
            return Err(format!(
                "serve proof {key} does not match the active Native run"
            ));
        }
    }
    verify_listener(port, leader)?;
    let Process {
        pid,
        pgid,
        starttime,
        ..
    } = leader;
    let process = format!("{pid}:{pgid}:{starttime}");
    let source_image = proof["wheelhouse"]["source_image_tag"]
        .as_str()
        .map(str::trim)
        .filter(|tag| !tag.contains(['\t', '\n', '\r', '\0']))
        .unwrap_or_default();
    Ok(format!(
        "{endpoint}\t{client_text}\t{log_text}\t{campaign}\t{process}\t{source_image}"
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Process {
    pid: u32,
    pgid: u32,
    session: u32,
    starttime: u64,
}

impl Process {
    fn live(pid: u32) -> Option<Self> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (_, fields) = stat.rsplit_once(')')?;
        let mut fields = fields.split_whitespace();
        if matches!(fields.next()?, "Z" | "X" | "x") {
            return None;
        }
        Some(Self {
            pid,
            pgid: fields.nth(1)?.parse().ok()?,
            session: fields.next()?.parse().ok()?,
            starttime: fields.nth(15)?.parse().ok()?,
        })
    }

    fn recorded(identity: &Value) -> Option<Self> {
        let pid = u32::try_from(identity["pid"].as_u64()?).ok()?;
        let process = Self::live(pid)?;
        (identity["pgid"].as_u64() == Some(u64::from(process.pgid))
            && identity["starttime"].as_str() == Some(&process.starttime.to_string()))
        .then_some(process)
    }

    fn owns(self, owner: Self) -> bool {
        // The producer starts the server in a new session. Only its private
        // process group can establish ownership for a different PID.
        owner == self
            || (owner.pid != self.pid
                && self.pid == self.pgid
                && self.pid == self.session
                && owner.pgid == self.pgid
                && owner.session == self.session
                && owner.starttime >= self.starttime)
    }
}

fn verify_listener(port: u16, leader: Process) -> Result<(), String> {
    let output = Command::new("/usr/bin/ss")
        .args(["-ltnHp", &format!("sport = :{port}")])
        .env_clear()
        .output()
        .map_err(|error| format!("Native listener inspection unavailable (ss): {error}"))?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(format!(
            "Native listener inspection failed (ss {}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let listeners = String::from_utf8(output.stdout)
        .map_err(|_| "Native listener inspection returned unreadable output")?;
    let mut loopback = false;
    for row in listeners.lines().filter(|row| !row.trim().is_empty()) {
        let (socket, users) = row
            .split_once("users:")
            .ok_or_else(|| format!("Native listener on port {port} has unknown ownership"))?;
        let fields: Vec<_> = socket.split_whitespace().collect();
        let ["LISTEN", _, _, local, _] = fields.as_slice() else {
            return Err("Native listener inspection returned an unexpected socket row".into());
        };
        let Some((_, local_port)) = local.rsplit_once(':') else {
            return Err("Native listener inspection returned an invalid local address".into());
        };
        if local_port.parse::<u16>() != Ok(port) {
            return Err("Native listener inspection returned a different port".into());
        }
        let owners = users
            .trim()
            .strip_prefix("((")
            .and_then(|owners| owners.strip_suffix("))"))
            .ok_or_else(|| format!("Native listener on port {port} has unknown ownership"))?;
        for owner in owners.split("),(") {
            let owner = socket_owner_pid(owner)
                .and_then(Process::live)
                .ok_or_else(|| {
                    format!("Native listener on port {port} has unknown or stale ownership")
                })?;
            if !leader.owns(owner) {
                return Err(format!(
                    "Native listener on port {port} has an owner outside the recorded run (PID {})",
                    owner.pid
                ));
            }
        }
        loopback |= local.parse::<SocketAddrV4>().is_ok_and(|address| {
            matches!(*address.ip(), Ipv4Addr::LOCALHOST | Ipv4Addr::UNSPECIFIED)
        });
    }
    if !loopback {
        return Err(format!("no verified Native listener for 127.0.0.1:{port}"));
    }
    if Process::live(leader.pid) != Some(leader) {
        return Err("local vLLM process changed during listener inspection".into());
    }
    Ok(())
}

fn socket_owner_pid(owner: &str) -> Option<u32> {
    let (name, identity) = owner.strip_prefix('"')?.split_once("\",pid=")?;
    let (pid, fd) = identity.split_once(",fd=")?;
    if name.contains('"') || fd.parse::<u32>().is_err() {
        return None;
    }
    pid.parse().ok()
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    use agent_runtime_support::serde_json::json;

    #[test]
    fn admission_requires_protection_exact_run_and_an_owned_listener() {
        let process = Process::live(std::process::id()).unwrap();
        let client = std::env::current_exe().unwrap();
        let proof = json!({
            "schema_version": 1, "kind": "native_serve_admission",
            "topology": "single", "campaign_id": "camp", "cell": "cell", "run_id": "run",
            "protection": {"c1_active": true}, "health": {"http_status": 200},
            "inference": {"ok": true}, "port": 8080,
            "process": {"pid": process.pid, "pgid": process.pgid, "starttime": process.starttime.to_string()},
            "client_vllm": client, "engine_log": "/proc/self/stat", "source_image": "",
        });
        let check = |port, holder| {
            assert_eq!(port, 8080);
            assert!(process == holder);
            Ok(())
        };
        assert_eq!(
            protected_attachment(&proof, "single", "camp", "cell", "run", check)
                .unwrap()
                .host_floor_mib,
            None
        );
        let mut enforced = proof.clone();
        enforced["protection"]["host_mem_available_floor_mib"] = json!(10240);
        assert_eq!(
            protected_attachment(&enforced, "single", "camp", "cell", "run", check)
                .unwrap()
                .host_floor_mib,
            Some(10240)
        );
        for invalid in [json!(null), json!(0), json!("10240"), json!(u64::MAX)] {
            enforced["protection"]["host_mem_available_floor_mib"] = invalid;
            assert!(
                protected_attachment(&enforced, "single", "camp", "cell", "run", check).is_err()
            );
        }
        assert!(protected_attachment(&proof, "single", "camp", "cell", "wrong", check).is_err());
        assert!(
            protected_attachment(&proof, "single", "camp", "cell", "run", |_, _| {
                Err("fixture listener changed owner".into())
            })
            .is_err()
        );
        let mut unavailable = proof;
        unavailable["protection"]["c1_active"] = json!(false);
        assert!(
            protected_attachment(&unavailable, "single", "camp", "cell", "run", |_, _| {
                panic!("listener must not be probed for unprotected evidence")
            })
            .is_err()
        );
    }
}
