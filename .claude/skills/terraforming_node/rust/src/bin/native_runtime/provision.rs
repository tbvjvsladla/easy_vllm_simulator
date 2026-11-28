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
const BUILT_ENTRY: &str = ".claude/skills/terraforming_node/rust/target/release/native_runtime";

fn private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path)
}

fn write_new(path: &Path, mode: u32, bytes: &[u8]) -> io::Result<()> {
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
) -> io::Result<()> {
    workspace(root, shared)?;
    require(
        clean_absolute(root) && fs::canonicalize(shared)?.as_os_str() == shared.as_os_str()
            && shared.is_dir() && matches!(role, "main" | "sub") && revision(commit)
            && !bundle.starts_with(shared) && !bundle.starts_with(root),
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
        heads.trim() == format!("{commit} {BRANCH}"),
        "bundle must contain only the reviewed single-node ref",
    )?;

    private_dir(root)?;
    capture(git(root).args(["init", "--template=", "--initial-branch=single-node", "."]))?;
    capture(git(root).args(["bundle", "unbundle"]).arg(bundle))?;
    let commit_description = capture(git(root).args(["rev-list", "--parents", "-n", "1", commit]))?;
    require(
        role == "main" || commit_description.trim() == commit,
        "sub requires a reviewed role-scoped snapshot without parent history",
    )?;
    capture(git(root).args(["reset", "--hard", commit]))?;
    source(root, commit)?;
    fs::create_dir_all(root.join(INSTALL))?;
    for directory in ["tmp", "vllm", "wheelhouse"] {
        private_dir(&root.join(INSTALL).join(directory))?;
    }
    let pending = json!({
        "schema_version": 1, "topology": "single", "root": root,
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
    private_root(root)?;
    require(
        root.join(DECLARATION)
            .symlink_metadata()
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound),
        "Native installation already published",
    )?;
    let mut record = read_record(&root.join(PENDING), root)?;
    require(
        record["schema_version"] == 1
            && record["topology"] == "single"
            && Path::new(text(&record, "root")?).as_os_str() == root.as_os_str()
            && revision(text(&record, "revision")?),
        "foreign or invalid Native provision record",
    )?;
    workspace(root, Path::new(text(&record, "workspace")?))?;
    verify_tree(root)?;
    source(root, text(&record, "revision")?)?;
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
    capture(
        command("/bin/bash")
            .current_dir(root)
            .arg(root.join(T).join("scripts/manifest_contract.sh"))
            .args(["--topology", "single", "--repo"])
            .arg(root)
            .arg("--require-flag"),
    )?;
    capture(
        command("/bin/bash")
            .current_dir(root)
            .arg(root.join(T).join("scripts/campaign_init.sh"))
            .arg("--grounding-check"),
    )?;

    let entry = root.join(ENTRY);
    write_new(&entry, 0o700, &fs::read(root.join(BUILT_ENTRY))?)?;
    let next = root.join(INSTALL).join("install.ready");
    write_new(&next, 0o600, record.to_string().as_bytes())?;
    fs::rename(next, root.join(DECLARATION))?;
    fs::File::open(root.join(INSTALL))?.sync_all()
}
