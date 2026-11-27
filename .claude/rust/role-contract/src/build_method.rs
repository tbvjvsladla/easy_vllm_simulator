//! Terraforming's installed build policy and the read-only preflight for a run.

use agent_runtime_support::serde_json::{Map, Value};
use agent_runtime_support::yaml;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

const METHOD: &str = "build_method";
const CAPABILITY: &str = "docker_capable";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuildMethod {
    Docker,
    Native,
}

impl BuildMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Native => "native",
        }
    }
}

impl FromStr for BuildMethod {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "docker" => Ok(Self::Docker),
            "native" => Ok(Self::Native),
            _ => Err(Error::InvalidMethod),
        }
    }
}

#[derive(Debug)]
pub enum Error {
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    InvalidYaml(yaml::YamlError),
    InvalidTopology,
    TopologyMismatch,
    MultiMainRequired,
    InvalidMethod,
    InvalidCapability,
    NativeOnly,
    UnconfirmedDockerCapability,
    InstalledNative,
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, source } => write!(out, "{}: {source}", path.display()),
            Self::InvalidYaml(inner) => write!(out, "invalid manifest YAML: {inner}"),
            Self::InvalidTopology => out.write_str("topology must be single or multi"),
            Self::TopologyMismatch => out.write_str("installed manifest must be a mapping with the requested topology"),
            Self::MultiMainRequired => out.write_str("resolve a multi run on the main checkout with its installed manifest"),
            Self::InvalidMethod => out.write_str("build_method must be docker or native"),
            Self::InvalidCapability => out.write_str("docker_capable must be true or false"),
            Self::NativeOnly => out.write_str("Docker capability is unavailable. Use Native and configure --build-method native through Terraforming"),
            Self::UnconfirmedDockerCapability => out.write_str("confirm Docker capability through Terraforming before changing the installed build_method from native to docker"),
            Self::InstalledNative => out.write_str("the installed build_method is native. On a Docker-capable node, configure --build-method docker through Terraforming before requesting Docker"),
        }
    }
}

impl std::error::Error for Error {}

/// Stored policy and capability are independent. Neither records what a run actually started.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ManifestPolicy {
    pub build_method: Option<BuildMethod>,
    pub docker_capable: Option<bool>,
}

impl ManifestPolicy {
    /// Parse the two optional fields from the existing manifest schema, including sub manifests.
    pub fn from_manifest(manifest: &Value, topology: &str) -> Result<Self, Error> {
        if !crate::TOPOLOGIES.contains(&topology) {
            return Err(Error::InvalidTopology);
        }
        let map = manifest.as_object().ok_or(Error::TopologyMismatch)?;
        if map.get("topology").and_then(Value::as_str) != Some(topology) {
            return Err(Error::TopologyMismatch);
        }
        Ok(Self {
            build_method: map
                .get(METHOD)
                .map(|value| value.as_str().ok_or(Error::InvalidMethod)?.parse())
                .transpose()?,
            docker_capable: map
                .get(CAPABILITY)
                .map(|value| value.as_bool().ok_or(Error::InvalidCapability))
                .transpose()?,
        })
    }

    pub fn from_yaml(bytes: &[u8], topology: &str) -> Result<Self, Error> {
        let manifest = yaml::from_slice(bytes).map_err(Error::InvalidYaml)?;
        Self::from_manifest(&manifest, topology)
    }

    /// Terraforming merges an explicit selection and provisioned capability with its installed values.
    pub fn initialize(
        self,
        requested: Option<BuildMethod>,
        docker_capable: Option<bool>,
    ) -> Result<Self, Error> {
        let docker_capable = docker_capable.or(self.docker_capable);
        let default = default_for(docker_capable != Some(false));
        let build_method = requested.or(self.build_method).unwrap_or(default);
        if build_method == BuildMethod::Docker {
            match docker_capable {
                Some(false) => return Err(Error::NativeOnly),
                None if self.build_method == Some(BuildMethod::Native) => {
                    return Err(Error::UnconfirmedDockerCapability);
                }
                _ => {}
            }
        }
        Ok(Self {
            build_method: Some(build_method),
            docker_capable,
        })
    }

    /// Resolve before starting any build, serving, or benchmark process. Additional verified
    /// capability (for example on a legacy install) can restrict Docker, never lift stored policy.
    pub fn resolve(
        self,
        requested: Option<BuildMethod>,
        verified_docker_capable: Option<bool>,
    ) -> Result<BuildMethod, Error> {
        let docker_capable =
            self.docker_capable != Some(false) && verified_docker_capable != Some(false);
        match requested {
            Some(BuildMethod::Docker) if !docker_capable => Err(Error::NativeOnly),
            Some(BuildMethod::Docker) if self.build_method == Some(BuildMethod::Native) => {
                Err(Error::InstalledNative)
            }
            Some(method) => Ok(method),
            None if !docker_capable && self.build_method == Some(BuildMethod::Docker) => {
                Err(Error::NativeOnly)
            }
            None => Ok(self
                .build_method
                .unwrap_or_else(|| default_for(docker_capable))),
        }
    }

    /// Emit these fields through the common YAML writer in the install paths.
    pub fn fields(self) -> Map<String, Value> {
        let mut fields = Map::new();
        if let Some(method) = self.build_method {
            fields.insert(METHOD.into(), method.as_str().into());
        }
        if let Some(capable) = self.docker_capable {
            fields.insert(CAPABILITY.into(), capable.into());
        }
        fields
    }
}

fn default_for(docker_capable: bool) -> BuildMethod {
    if docker_capable {
        BuildMethod::Docker
    } else {
        BuildMethod::Native
    }
}

/// Loads the installed execution authority. For multi runs use the main checkout, even when
/// the resulting mode will be used by workers as well. The caller still owns its readiness gate.
pub fn read_installed(repo: &Path, topology: &str) -> Result<ManifestPolicy, Error> {
    if !crate::TOPOLOGIES.contains(&topology) {
        return Err(Error::InvalidTopology);
    }
    let path = crate::manifest_path_for(repo, topology);
    let bytes = std::fs::read(&path).map_err(|source| Error::Read { path, source })?;
    let manifest = yaml::from_slice(&bytes).map_err(Error::InvalidYaml)?;
    let policy = ManifestPolicy::from_manifest(&manifest, topology)?;
    if topology == "multi"
        && manifest
            .get("self_role")
            .is_some_and(|role| role.as_str() != Some("main"))
    {
        return Err(Error::MultiMainRequired);
    }
    Ok(policy)
}
