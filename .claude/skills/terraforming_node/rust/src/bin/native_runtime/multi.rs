use super::*;
use agent_runtime_support::{json, serde_json::json, yaml};
use role_contract::{
    build_method::{BuildMethod, ManifestPolicy},
    manifest_gate::evaluate_manifest_value,
    native_install::{read_record, revision, workspace},
    resolve_rank,
};
use sha2::{Digest, Sha256};

pub(super) const BRANCH: &str = "refs/heads/multi-node";
pub(super) const MANIFEST: &str = "output/multi/manifest.yaml";
const MAIN_MANIFEST: &str = ".claude/runtime/native/multi-main-manifest.yaml";
const PREPARATIONS: &str = ".claude/runtime/native/multi-vllm";
const REQUIREMENTS: &str = "requirements-closure.txt";
const VERIFIER: &str =
    ".claude/skills/upstream-version-watch/rust/runtime/target/release/native_wheelhouse";
const ACCEPT: &str =
    ".claude/skills/upstream-version-watch/references/native_wheelhouse_accept.json";
const RECEIPT: &str = "wheelhouse-verify.json";
const SEAL: &str = "prepared.json";
const MAX_REPORT: u64 = 8 * 1024 * 1024;
const ABI: [&str; 4] = ["ray", "torch", "torch_cuda", "vllm"];

pub(super) fn package_alias(root: &Path, link: &Path) -> io::Result<bool> {
    if let Ok(relative) = link.strip_prefix(root.join(PREPARATIONS)) {
        if let Some(run) = relative.components().next() {
            let venv = root.join(PREPARATIONS).join(run).join("venv");
            if link.starts_with(&venv) {
                require(
                    metadata(link)?.uid() == metadata(root)?.uid(),
                    "foreign Multi package alias",
                )?;
                venv_alias(root, link, &venv)?;
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn read_yaml(root: &Path, relative: impl AsRef<Path>) -> io::Result<Value> {
    let path = root.join(relative);
    require(
        file(&path, Some(root))?.len() <= MAX_REPORT,
        "Multi YAML exceeds read limit",
    )?;
    yaml::from_slice(&fs::read(path)?).map_err(|error| fail(error.to_string()))
}

fn text_field<'a>(doc: &'a Value, key: &str) -> io::Result<&'a str> {
    text(doc, key).and_then(|value| {
        require(!value.is_empty(), format!("empty Multi field: {key}"))?;
        Ok(value)
    })
}

fn role(doc: &Value) -> io::Result<&'static str> {
    match doc.get("self_role") {
        None => Ok("main"),
        Some(value) if value == "main" => Ok("main"),
        Some(value) if value == "sub" => Ok("sub"),
        _ => Err(fail("invalid installed Multi role")),
    }
}

fn participants(manifest: &Value) -> io::Result<Value> {
    let flag = evaluate_manifest_value(manifest, &"multi".into())
        .map_err(|error| fail(format!("invalid Multi Flag: {error:?}")))?;
    require(
        flag.flag(),
        flag.text("reason")
            .unwrap_or_else(|| "invalid Multi Flag".into()),
    )?;
    let policy = ManifestPolicy::from_manifest(manifest, "multi")
        .map_err(|error| fail(error.to_string()))?;
    policy
        .resolve(Some(BuildMethod::Native), None)
        .map_err(|error| fail(error.to_string()))?;
    let nodes = &manifest["nodes"];
    require(
        nodes.as_array().is_some_and(|rows| rows.len() == 2),
        "Multi preparation requires one main and one sub",
    )?;
    let participant = |role: &str| -> io::Result<Value> {
        let rank = resolve_rank(&manifest["topology"], nodes, &role.into())
            .map_err(|error| fail(error.message))?
            .value
            .as_u64()
            .ok_or_else(|| fail("missing Multi rank"))? as usize;
        let row = &nodes[rank];
        let host = text_field(row, "host")?;
        let user = text_field(row, "ssh_user")?;
        let work_dir = text_field(row, "work_dir")?;
        require(
            [host, user].iter().all(|part| {
                !part.starts_with('-')
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-:".contains(&b))
            }) && clean_absolute(Path::new(work_dir)),
            "invalid Multi participant endpoint or workspace",
        )?;
        Ok(
            json!({"node": role, "role": role, "rank": rank, "endpoint": format!("{user}@{host}"), "user": user, "workspace": work_dir}),
        )
    };
    let main = participant("main")?;
    let sub = participant("sub")?;
    require(
        main["endpoint"] != sub["endpoint"],
        "Multi participants must have distinct endpoints",
    )?;
    Ok(json!({"main": main, "sub": sub}))
}

fn identity(root: &Path, record: &Value) -> io::Result<Value> {
    let local = read_yaml(root, MANIFEST)?;
    let local_role = role(&local)?;
    let local_pair = participants(&local)?;
    let authority = if local_role == "main" {
        local
    } else {
        read_yaml(root, MAIN_MANIFEST)?
    };
    require(
        role(&authority)? == "main",
        "Multi authority requires the installed main manifest",
    )?;
    let main_pair = participants(&authority)?;
    require(
        local_pair == main_pair
            && record["role"] == local_role
            && record["workspace"] == main_pair[local_role]["workspace"],
        "Multi role, rank, endpoint or workspace differs from installed main authority",
    )?;
    Ok(main_pair)
}

fn declaration(root: &Path, record: &Value) -> io::Result<Value> {
    let (owner, fixed_root) = native_install::multi_owner()?;
    workspace(root, Path::new(text(record, "workspace")?))?;
    require(
        root == fixed_root
            && record["schema_version"] == 1
            && record["topology"] == "multi"
            && Path::new(text(record, "root")?).as_os_str() == root.as_os_str()
            && revision(text(record, "revision")?),
        "foreign or invalid Multi Native install declaration",
    )?;
    verify_tree(root, true)?;
    source(root, text(record, "revision")?, BRANCH)?;
    let pair = identity(root, record)?;
    require(
        pair[text(record, "role")?]["user"] == owner,
        "local owner account differs from the Multi participant",
    )?;
    Ok(pair)
}

pub(super) fn seal(root: &Path, mut record: Value) -> io::Result<()> {
    let pair = declaration(root, &record)?;
    for relative in [provision::BUILT_ENTRY, VERIFIER] {
        elf(&root.join(relative), Some(root))?;
    }
    approved_input(root)?;
    provision::validate_grounding(root)?;
    require(
        fs::read_dir(root.join(PREPARATIONS))?.next().is_none(),
        "Multi Native installation must begin without preparation records",
    )?;
    record["participants"] = pair;
    provision::publish(root, &record)
}

fn approved_input(root: &Path) -> io::Result<PathBuf> {
    capture(git(root).args(["ls-files", "--error-unmatch", "--", ACCEPT]))?;
    let accept = root.join(ACCEPT);
    file(&accept, Some(root))?;
    Ok(accept)
}

struct Run<'a> {
    campaign: &'a str,
    cell: &'a str,
    id: &'a str,
    image: &'a str,
}

impl Run<'_> {
    fn binding(&self, root: &Path, record: &Value, pair: &Value) -> io::Result<Value> {
        require_input(
            [self.campaign, self.cell, self.id]
                .into_iter()
                .all(report_attempt::valid_id)
                && self.campaign != "_bootstrap"
                && self.image.len() <= 256
                && self
                    .image
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && self
                    .image
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b)),
            "invalid Multi campaign, cell, run or approved image tag",
        )?;
        let active = root.join("campaigns/ACTIVE");
        file(&active, Some(root))?;
        require(
            fs::read_to_string(active)?.trim() == self.campaign,
            "Multi run is outside the active campaign",
        )?;
        let campaign = read_yaml(root, format!("campaigns/{}/campaign.yaml", self.campaign))?;
        self.bind_campaign(record, pair, &campaign)
    }

    fn bind_campaign(&self, record: &Value, pair: &Value, campaign: &Value) -> io::Result<Value> {
        let section = &campaign["topology_sections"]["multi"];
        require(
            section["native_cells"]
                .as_array()
                .is_some_and(|cells| cells.iter().any(|cell| cell == self.cell))
                && section["native_sub_host"] == pair["sub"]["endpoint"],
            "Multi run cell or selected worker is outside campaign authority",
        )?;
        let role = text(record, "role")?;
        Ok(json!({
            "topology": "multi", "build_method": "native", "revision": record["revision"],
            "participant": pair[role], "participants": pair,
            "campaign": self.campaign, "cell": self.cell, "run_id": self.id,
            "image_tag": self.image,
        }))
    }
}

fn stamp(path: &Path, meta: &fs::Metadata) -> io::Result<Value> {
    let digest = if meta.is_file() {
        let mut digest = Sha256::new();
        let mut file = fs::File::open(path)?;
        let opened = file.metadata()?;
        require(
            (opened.dev(), opened.ino()) == (meta.dev(), meta.ino()),
            "Multi package input changed during inspection",
        )?;
        io::copy(&mut file, &mut digest)?;
        Some(format!("{:x}", digest.finalize()))
    } else {
        None
    };
    Ok(json!([meta.dev(), meta.ino(), meta.mode(), digest]))
}

fn approval<'a>(accept: &'a Value, binding: &Value) -> io::Result<&'a Value> {
    let mut rows = accept["images"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            row["node"] == binding["participant"]["role"] && row["tag"] == binding["image_tag"]
        });
    let row = rows
        .next()
        .ok_or_else(|| fail("no Upstream approval for this Multi node and image"))?;
    require(
        rows.next().is_none(),
        "ambiguous Upstream approval for this Multi node and image",
    )?;
    text_field(row, "id")?;
    Ok(row)
}

fn observation(receipt: &Value, accepted: &Value, venv: &Path, stage: &Path) -> io::Result<()> {
    require(
        receipt["schema_version"] == 1
            && receipt["kind"] == "native_wheelhouse_verify"
            && receipt["verdict"] == "PASS"
            && receipt["diagnostic_only"] == false
            && receipt["installer"] == "uv"
            && receipt["gates"]["installed_set"]["pins"]
                .as_u64()
                .is_some_and(|pins| pins > 0)
            && receipt["venv"].as_str().map(Path::new) == Some(venv)
            && receipt["wheelhouse_dir"].as_str().map(Path::new) == Some(stage)
            && receipt["accept"]["image_node"] == accepted["node"]
            && receipt["accept"]["image_tag"] == accepted["tag"]
            && receipt["accept"]["image_id"] == accepted["id"]
            && [
                "closure",
                "venv_create",
                "pip_install",
                "installed_set",
                "pip_check",
                "ldd",
                "import_cuda",
                "installed_abi",
            ]
            .iter()
            .all(|gate| receipt["gates"][gate]["result"] == "PASS")
            && ABI
                .iter()
                .all(|key| text_field(&receipt["gates"]["installed_abi"]["versions"], key).is_ok()),
        "incomplete or foreign staged Upstream receipt for Multi",
    )?;
    Ok(())
}

fn receipt_document(bytes: &[u8]) -> io::Result<Value> {
    json::from_slice_unique(bytes).map_err(|error| fail(error.to_string()))
}

#[derive(PartialEq, Eq)]
struct Pins {
    dev: u64,
    ino: u64,
    mode: u32,
    bytes: Vec<u8>,
}

fn read_pins(path: &Path, expected: &fs::Metadata) -> io::Result<Pins> {
    use std::io::Read;
    require(
        expected.len() <= MAX_REPORT,
        "invalid protected Multi receipt, pins or vLLM console",
    )?;
    let file = fs::File::open(path)?;
    let opened = file.metadata()?;
    require(
        opened.is_file()
            && (opened.dev(), opened.ino(), opened.mode())
                == (expected.dev(), expected.ino(), expected.mode()),
        "Multi package input changed during inspection",
    )?;
    let mut bytes = Vec::new();
    file.take(MAX_REPORT + 1).read_to_end(&mut bytes)?;
    require(
        bytes.len() as u64 <= MAX_REPORT,
        "invalid protected Multi receipt, pins or vLLM console",
    )?;
    Ok(Pins {
        dev: opened.dev(),
        ino: opened.ino(),
        mode: opened.mode(),
        bytes,
    })
}

fn local_inputs(root: &Path, preparation: &Path) -> io::Result<(Value, Pins)> {
    let report_path = preparation.join(RECEIPT);
    let report = file(&report_path, Some(root))?;
    let venv = preparation.join("venv");
    let client_path = venv.join("bin/vllm");
    let client = file(&client_path, Some(root))?;
    let requirements_path = root.join(STAGE).join(REQUIREMENTS);
    let requirements = file(&requirements_path, Some(root))?;
    require(
        report.mode() & 0o777 == 0o600
            && report.len() <= MAX_REPORT
            && requirements.len() <= MAX_REPORT
            && client.mode() & 0o100 != 0,
        "invalid protected Multi receipt, pins or vLLM console",
    )?;
    let pins = read_pins(&requirements_path, &requirements)?;
    let digest = terraforming_runtime::agent_control::pyhelp::sha256_hex(&pins.bytes);
    let inputs = json!({
        "receipt": stamp(&report_path, &report)?, "venv": stamp(&venv, &metadata(&venv)?)?,
        "client": stamp(&client_path, &client)?, "requirements": [pins.dev, pins.ino, pins.mode, digest],
    });
    Ok((inputs, pins))
}

fn prepare(root: &Path, run: &Run<'_>, binding: Value, uv: &Path, utc: &str) -> io::Result<()> {
    require_input(
        utc.len() == 20
            && utc.bytes().enumerate().all(|(index, byte)| match index {
                4 | 7 => byte == b'-',
                10 => byte == b'T',
                13 | 16 => byte == b':',
                19 => byte == b'Z',
                _ => byte.is_ascii_digit(),
            }),
        "Multi preparation requires GENERATED_UTC in YYYY-MM-DDTHH:MM:SSZ form",
    )?;
    let verifier = root.join(VERIFIER);
    let stage = root.join(STAGE);
    let requirements = stage.join(REQUIREMENTS);
    let pins = read_pins(&requirements, &file(&requirements, Some(root))?)?;
    let accept_path = approved_input(root)?;
    let accept = receipt_document(&fs::read(&accept_path)?)?;
    let accepted = approval(&accept, &binding)?;
    elf(&verifier, Some(root))?;
    elf(uv, Some(root))?;
    let preparation = root.join(PREPARATIONS).join(run.id);
    provision::private_dir(&preparation)?;
    let venv = preparation.join("venv");
    let report = preparation.join(RECEIPT);
    let output = capture(
        command(verifier)
            .current_dir(root)
            .env("TMPDIR", &preparation)
            .args(["verify", "--wheelhouse-dir"])
            .arg(&stage)
            .arg("--venv")
            .arg(&venv)
            .arg("--out-json")
            .arg(&report)
            .args(["--generated-utc", utc, "--accept-file"])
            .arg(&accept_path)
            .arg("--uv")
            .arg(uv)
            .args([
                "--expected-image-tag",
                run.image,
                "--expected-image-node",
                text(accepted, "node")?,
            ]),
    )?;
    check_tree(root, &preparation, true)?;
    let (inputs, sealed_pins) = local_inputs(root, &preparation)?;
    let receipt = fs::read(report)?;
    require(
        sealed_pins == pins && receipt == output.as_bytes(),
        "Multi preparation inputs changed or receipt was not emitted by the local verifier",
    )?;
    let receipt = receipt_document(&receipt)?;
    observation(&receipt, accepted, &venv, &stage)?;
    let requirements = std::str::from_utf8(&sealed_pins.bytes).map_err(io::Error::other)?;
    package_set(&receipt, requirements)?;
    publish_preparation(&preparation, binding, inputs)
}

fn publish_preparation(preparation: &Path, binding: Value, inputs: Value) -> io::Result<()> {
    let seal = json!({"schema_version": 1, "binding": binding, "local_inputs": inputs});
    let pending = preparation.join("prepared.pending");
    provision::write_new(&pending, 0o600, seal.to_string().as_bytes())?;
    fs::rename(pending, preparation.join(SEAL))?;
    fs::File::open(preparation)?.sync_all()
}

fn check_seal(seal: &Value, binding: &Value, inputs: &Value) -> io::Result<()> {
    require(
        seal["schema_version"] == 1
            && seal["binding"] == *binding
            && seal["local_inputs"] == *inputs,
        "Multi preparation seal is incomplete or belongs to another installation or run",
    )
}

fn check_participant(
    participant: &Value,
    workspace: &str,
    role: &str,
    rank: &str,
    endpoint: &str,
) -> io::Result<()> {
    require(
        participant["workspace"] == workspace
            && participant["role"] == role
            && rank
                .parse::<u64>()
                .is_ok_and(|rank| participant["rank"] == rank)
            && participant["endpoint"] == endpoint,
        "Multi readiness query does not match the local node, role or rank",
    )
}

fn readiness(root: &Path, run: &Run<'_>, binding: &Value) -> io::Result<Value> {
    let preparation = root.join(PREPARATIONS).join(run.id);
    let stage = root.join(STAGE);
    let seal = read_record(&preparation.join(SEAL), root)?;
    let (inputs, pins) = local_inputs(root, &preparation)?;
    check_seal(&seal, binding, &inputs)?;
    let receipt = receipt_document(&fs::read(preparation.join(RECEIPT))?)?;
    let accept = receipt_document(&fs::read(approved_input(root)?)?)?;
    let accepted = approval(&accept, binding)?;
    observation(&receipt, accepted, &preparation.join("venv"), &stage)?;
    let requirements = std::str::from_utf8(&pins.bytes).map_err(io::Error::other)?;
    let packages = package_set(&receipt, requirements)?;
    Ok(json!({
        "schema_version": 1, "binding": binding, "image_id": accepted["id"], "packages": packages,
        "versions": receipt["gates"]["installed_abi"]["versions"],
    }))
}

fn package_set<'a>(
    receipt: &Value,
    requirements: &'a str,
) -> io::Result<std::collections::BTreeSet<&'a str>> {
    let packages: std::collections::BTreeSet<_> = requirements
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    require(
        !packages.is_empty()
            && receipt["gates"]["installed_set"]["pins"].as_u64() == Some(packages.len() as u64),
        "Multi approved package set is incomplete",
    )?;
    Ok(packages)
}

pub(super) fn dispatch(root: &Path, record: &Value, args: &[String]) -> io::Result<ExitCode> {
    let pair = declaration(root, record)?;
    require(
        record["participants"] == pair,
        "installed Multi participant authority changed",
    )?;
    match args {
        [action] if action == "check" => {}
        [action] if action == "describe" => writeln!(io::stdout().lock(), "{record}")?,
        [action, campaign, cell, id, image, utc, uv] if action == "prepare-vllm" => {
            let run = Run {
                campaign,
                cell,
                id,
                image,
            };
            prepare(
                root,
                &run,
                run.binding(root, record, &pair)?,
                Path::new(uv),
                utc,
            )?;
        }
        [action, workspace, role, rank, endpoint, campaign, cell, id, image]
            if action == "multi-readiness" =>
        {
            let run = Run {
                campaign,
                cell,
                id,
                image,
            };
            let binding = run.binding(root, record, &pair)?;
            check_participant(&binding["participant"], workspace, role, rank, endpoint)?;
            writeln!(io::stdout().lock(), "{}", readiness(root, &run, &binding)?)?;
        }
        _ => return Err(invalid("unsupported Multi Native owner action")),
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
#[path = "multi_checks.rs"]
mod checks;
