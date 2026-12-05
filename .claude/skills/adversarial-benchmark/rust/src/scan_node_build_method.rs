use crate::wire_text::{WireText, WireTextExt as _, wire_text};
use crate::cli::{print_failed, write_stderr, Streams};
use role_contract::build_method::{self, BuildMethod, Error, ManifestPolicy};
use role_contract::scan_node_files::Files;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub(crate) const RESOLVE_FLAG: &str = "--resolve-build-method";
pub(crate) const METHOD_FLAG: &str = "--build-method";
pub(crate) const CAPABILITY_FLAG: &str = "--docker-capable";

pub(crate) fn parse_capability(value: &str) -> Result<bool, Error> {
    value.parse().map_err(|_| Error::InvalidCapability)
}

pub(crate) fn initialize_at(
    files: &dyn Files,
    path: &Path,
    topology: &str,
    requested: Option<BuildMethod>,
    capability: Option<bool>,
) -> Result<ManifestPolicy, Error> {
    let stored = match files.read(path.as_os_str().as_bytes()) {
        Ok(bytes) => ManifestPolicy::from_yaml(&bytes, topology)?,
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
    stored.initialize(requested, capability)
}

const USAGE: &str = "usage: scan_node --resolve-build-method --topology single|multi [--repo ROOT] [--build-method docker|native] [--docker-capable true|false]\n\
Terraforming emission and sub assembly accept --build-method and --docker-capable as installation inputs.\n";

fn resolve(arguments: &[WireText]) -> Result<BuildMethod, String> {
    let mut topology = None;
    let mut repo = None;
    let mut requested = None;
    let mut capability = None;
    for arguments in arguments.chunks(2) {
        let [flag, value] = arguments else {
            return Err("each option requires a value".into());
        };
        let flag = flag.to_utf8().ok_or("option must be UTF-8")?;
        let value = value.to_utf8().ok_or("option value must be UTF-8")?;
        match flag.as_str() {
            "--topology" if topology.is_none() => topology = Some(value),
            "--repo" if repo.is_none() && !value.is_empty() => repo = Some(PathBuf::from(value)),
            METHOD_FLAG if requested.is_none() => {
                requested = Some(
                    value
                        .parse::<BuildMethod>()
                        .map_err(|err| err.to_string())?,
                );
            }
            CAPABILITY_FLAG if capability.is_none() => {
                capability = Some(parse_capability(&value).map_err(|err| err.to_string())?);
            }
            _ => return Err(format!("invalid or repeated option {flag}")),
        }
    }
    let topology = topology.ok_or("--topology is required")?;
    let repo = repo.as_deref().unwrap_or(Path::new("."));
    build_method::read_installed(repo, &topology)
        .and_then(|policy| policy.resolve(requested, capability))
        .map_err(|err| err.to_string())
}

pub(crate) fn run_resolver(arguments: &[WireText], io: &mut Streams<'_>) -> i32 {
    if let [help] = arguments {
        if help.matches_text("--help") || help.matches_text("-h") {
            io.print_help(USAGE);
            return io.finish(0);
        }
    }
    let method = match resolve(arguments) {
        Ok(method) => method,
        Err(error) => {
            write_stderr(
                io,
                &wire_text(&format!("[scan_node] {RESOLVE_FLAG}: {error}\n")),
            );
            return io.finish(role_contract::EXIT_USAGE);
        }
    };
    if let Err(failure) = io.write_plain(&wire_text(&format!("{}\n", method.as_str()))) {
        return print_failed(io, &failure, "");
    }
    io.finish(0)
}
