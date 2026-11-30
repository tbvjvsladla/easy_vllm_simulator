use super::*;
use agent_runtime_support::serde_json::json;
use role_contract::native_install::{
    installed_role, private_root, read_record, revision, workspace, DECLARATION,
};
use std::{
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
};

const PENDING: &str = ".claude/runtime/native/provision.json";
pub(super) const BUILT_ENTRY: &str =
    ".claude/skills/terraforming_node/rust/target/release/native_runtime";

pub(super) fn private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path)
}

pub(super) fn write_new(path: &Path, mode: u32, bytes: &[u8]) -> io::Result<()> {
    let mut output = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(mode)
        .open(path)?;
    output.write_all(bytes)?;
    output.sync_all()
}

pub(super) fn prepare(
    root: &Path,
    bundle: &Path,
    commit: &str,
    shared: &Path,
    role: &str,
    multi: bool,
) -> io::Result<()> {
    require_input(
        clean_absolute(root) && clean_absolute(shared) && matches!(role, "main" | "sub")
            && revision(commit) && !bundle.starts_with(shared) && !bundle.starts_with(root),
        "provisioning requires canonical R and W, main or sub, and a protected bundle with an exact commit",
    )?;
    workspace(root, shared)?;
    let (topology, branch) = if multi {
        require(
            root == native_install::multi_owner()?.1,
            "use the account-local Multi Native root",
        )?;
        ("multi", super::multi::BRANCH)
    } else {
        ("single", BRANCH)
    };
    require(
        fs::canonicalize(shared)?.as_os_str() == shared.as_os_str() && shared.is_dir(),
        "provisioning requires canonical R and W, main or sub, and a protected bundle with an exact commit",
    )?;
    directories(
        root.parent().ok_or_else(|| fail("missing Native parent"))?,
        None,
    )?;
    file(bundle, None)?;
    let heads = capture(
        command("/usr/bin/git")
            .args(["bundle", "list-heads"])
            .arg(bundle),
    )?;
    require(
        heads.trim() == format!("{commit} {branch}"),
        if multi {
            "bundle must contain only the reviewed multi-node ref"
        } else {
            "bundle must contain only the reviewed single-node ref"
        },
    )?;

    private_dir(root)?;
    capture(
        git(root)
            .args(["init", "--template="])
            .arg(format!("--initial-branch={topology}-node"))
            .arg("."),
    )?;
    capture(git(root).args(["bundle", "unbundle"]).arg(bundle))?;
    let commit_description = capture(git(root).args(["rev-list", "--parents", "-n", "1", commit]))?;
    require(
        role == "main" || commit_description.trim() == commit,
        "sub requires a reviewed role-scoped snapshot without parent history",
    )?;
    capture(git(root).args(["reset", "--hard", commit]))?;
    source(root, commit, branch)?;
    fs::create_dir_all(root.join(INSTALL))?;
    for directory in [
        "tmp",
        if multi { "multi-vllm" } else { "vllm" },
        "wheelhouse",
    ] {
        private_dir(&root.join(INSTALL).join(directory))?;
    }
    let pending = json!({
        "schema_version": 1, "topology": topology, "root": root,
        "workspace": shared, "role": role, "revision": commit,
    });
    write_new(&root.join(PENDING), 0o600, pending.to_string().as_bytes())
}

fn validate_products(root: &Path) -> io::Result<()> {
    for (release, names) in [
        (
            format!("{T}/rust/target/release"),
            &["native_runtime", "bb_host", "blackbox_session"][..],
        ),
        (
            format!("{U}/rust/runtime/target/release"),
            &[
                "native_single_serve",
                "native_vllm_scope",
                "native_serve_admission",
                "native_wheelhouse",
            ][..],
        ),
        (
            format!("{B}/rust/target/release"),
            &[
                "bench_shell",
                "dataset_prep",
                "guidellm_host_supervisor",
                "manifest_contract",
                "campaign_init",
                "scan_node",
            ][..],
        ),
    ] {
        for name in names {
            elf(&root.join(&release).join(name), Some(root))?;
        }
    }
    let exporter = root.join(report_attempt::RELEASE);
    elf(&exporter, Some(root))?;
    require(
        capture(command(exporter).current_dir(root).arg("--help"))?.trim() == report_attempt::USAGE,
        "unexpected Native report release interface",
    )
}

pub(super) fn seal(root: &Path) -> io::Result<()> {
    require_input(
        clean_absolute(root),
        "Native seal needs a canonical absolute root",
    )?;
    private_root(root)?;
    require(
        root.join(DECLARATION)
            .symlink_metadata()
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound),
        "Native installation already published",
    )?;
    let mut record = read_record(&root.join(PENDING), root)?;
    if record["topology"] == "multi" {
        super::multi::seal(root, record)?;
        return Ok(());
    }
    require(
        record["schema_version"] == 1
            && record["topology"] == "single"
            && Path::new(text(&record, "root")?).as_os_str() == root.as_os_str()
            && revision(text(&record, "revision")?),
        "foreign or invalid Native provision record",
    )?;
    workspace(root, Path::new(text(&record, "workspace")?))?;
    verify_tree(root, false)?;
    source(root, text(&record, "revision")?, BRANCH)?;
    let (role, node) = installed_role(root)?;
    require(
        record["role"] == role,
        "provisioned role disagrees with installed manifest",
    )?;
    for existing in [
        ".claude/runtime/native-serving".to_owned(),
        "output/single/benchlog/native_resource".to_owned(),
        report_attempt::BASE.to_owned(),
        format!("docs/logs/{node}/serve_budget.env"),
    ] {
        require(
            root.join(existing)
                .symlink_metadata()
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound),
            "new Native installations must begin without serving, budget, HITL or report state",
        )?;
    }
    record["node"] = node.into();
    validate_products(root)?;
    validate_inputs(root)?;
    publish(root, &record)
}

fn validate_inputs(root: &Path) -> io::Result<()> {
    capture(
        command("/bin/bash")
            .current_dir(root)
            .arg(root.join(T).join("scripts/manifest_contract.sh"))
            .args(["--topology", "single", "--repo"])
            .arg(root)
            .arg("--require-flag"),
    )?;
    validate_grounding(root)
}

pub(super) fn validate_grounding(root: &Path) -> io::Result<()> {
    elf(
        &root.join(B).join("rust/target/release/campaign_init"),
        Some(root),
    )?;
    capture(
        command("/bin/bash")
            .current_dir(root)
            .arg(root.join(T).join("scripts/campaign_init.sh"))
            .arg("--grounding-check"),
    )?;
    Ok(())
}

pub(super) fn publish(root: &Path, record: &Value) -> io::Result<()> {
    let entry = root.join(ENTRY);
    write_new(&entry, 0o700, &fs::read(root.join(BUILT_ENTRY))?)?;
    let next = root.join(INSTALL).join("install.ready");
    write_new(&next, 0o600, record.to_string().as_bytes())?;
    fs::rename(next, root.join(DECLARATION))?;
    fs::File::open(root.join(INSTALL))?.sync_all()
}
