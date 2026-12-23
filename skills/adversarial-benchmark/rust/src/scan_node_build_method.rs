use crate::cli::{print_failed, write_stderr, Streams};
use agent_runtime_support::yaml;
use role_contract::build_method::{self, BuildMethod, Error, ManifestPolicy};
use role_contract::scan_node_files::Files;
use role_contract::scan_node_probe as probe;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub(crate) const RESOLVE_FLAG: &str = "--resolve-build-method";
pub(crate) const METHOD_FLAG: &str = "--build-method";
pub(crate) const CAPABILITY_FLAG: &str = "--docker-capable";

pub(crate) fn parse_capability(value: &str) -> Result<bool, Error> {
    value.parse().map_err(|_| Error::InvalidCapability)
}

/// The installed policy an emission writes, with the provenance of its `docker_capable`: the explicit flag, else the
/// stored manifest, else the docker daemon probe (run only then, so an explicit or stored fact refuses before any
/// probe). The emission always records both fields; nothing is assumed from a missing field.
pub(crate) fn initialize_at(
    files: &dyn Files,
    path: &Path,
    topology: &str,
    requested: Option<BuildMethod>,
    capability: Option<bool>,
    probe: &dyn Fn() -> bool,
) -> Result<(ManifestPolicy, String), Error> {
    let mut stored_source = None;
    let stored = match files.read(path.as_os_str().as_bytes()) {
        Ok(bytes) => {
            let manifest = yaml::from_slice(&bytes).map_err(Error::InvalidYaml)?;
            stored_source = manifest
                .get(CAPABILITY_SOURCE_KEY)
                .and_then(|value| value.as_str())
                .map(str::to_owned);
            ManifestPolicy::from_manifest(&manifest, topology)?
        }
        Err(fault)
            if std::io::Error::from_raw_os_error(fault.errno).kind()
                == std::io::ErrorKind::NotFound =>
        {
            ManifestPolicy::default()
        }
        Err(fault) => {
            return Err(Error::Read {
                path: path.to_owned(),
                source: std::io::Error::from_raw_os_error(fault.errno),
            })
        }
    };
    let (capability, source) = match (capability, stored.docker_capable) {
        (Some(explicit), _) => (explicit, EXPLICIT_SOURCE.to_owned()),
        (None, Some(stored)) => (
            stored,
            stored_source.unwrap_or_else(|| STORED_SOURCE.to_owned()),
        ),
        (None, None) => (probe(), probe::DOCKER_PROBE_SOURCE.to_owned()),
    };
    Ok((stored.initialize(requested, Some(capability))?, source))
}

/// Provenance of an explicit `--docker-capable` (the interview's confirmed provisioning fact).
const EXPLICIT_SOURCE: &str = "explicit:--docker-capable";
/// Provenance of a capability kept from an installed manifest that recorded none (re-emission keeps a recorded one).
const STORED_SOURCE: &str = "manifest:stored";
/// The manifest key of that provenance.
pub(crate) const CAPABILITY_SOURCE_KEY: &str = "docker_capable_source";

const USAGE: &str = "usage: scan_node --resolve-build-method --topology single|multi [--repo ROOT] [--build-method docker|native] [--docker-capable true|false]\n\
Terraforming emission and sub assembly accept --build-method and --docker-capable as installation inputs.\n";

fn resolve(arguments: &[std::ffi::OsString]) -> Result<BuildMethod, String> {
    let mut topology = None;
    let mut repo = None;
    let mut requested = None;
    let mut capability = None;
    for arguments in arguments.chunks(2) {
        let [flag, value] = arguments else {
            return Err("each option requires a value".into());
        };
        let flag = flag.to_str().ok_or("option must be UTF-8")?;
        let text = || value.to_str().ok_or("option value must be UTF-8");
        match flag {
            "--topology" if topology.is_none() => topology = Some(text()?),
            "--repo" if repo.is_none() && !value.is_empty() => repo = Some(PathBuf::from(value)),
            METHOD_FLAG if requested.is_none() => {
                requested = Some(
                    text()?
                        .parse::<BuildMethod>()
                        .map_err(|err| err.to_string())?,
                );
            }
            CAPABILITY_FLAG if capability.is_none() => {
                capability = Some(parse_capability(text()?).map_err(|err| err.to_string())?);
            }
            _ => return Err(format!("invalid or repeated option {flag}")),
        }
    }
    let topology = topology.ok_or("--topology is required")?;
    let repo = repo.as_deref().unwrap_or(Path::new("."));
    build_method::read_installed(repo, topology)
        .and_then(|policy| policy.resolve(requested, capability))
        .map_err(|err| err.to_string())
}

pub(crate) fn run_resolver(arguments: &[std::ffi::OsString], io: &mut Streams<'_>) -> i32 {
    if let [help] = arguments {
        if help == "--help" || help == "-h" {
            io.print_help(USAGE);
            return io.finish(0);
        }
    }
    let method = match resolve(arguments) {
        Ok(method) => method,
        Err(error) => {
            write_stderr(io, &format!("[scan_node] {RESOLVE_FLAG}: {error}\n"));
            return io.finish(role_contract::EXIT_USAGE);
        }
    };
    if let Err(failure) = io.write_plain(&format!("{}\n", method.as_str())) {
        return print_failed(io, &failure, "");
    }
    io.finish(0)
}
