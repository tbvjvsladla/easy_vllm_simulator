//! `load_yaml(path)`: open the file and read it with the common YAML reader ([`agent_runtime_support::yaml`], the YAML 1.2 core reader
//! over yaml-rust2 with `<<` merge).
//!
//! Failures are returned as data ([`LoadFailure`]) so a shell can build the error it needs; nothing is turned into a string here. A YAML failure
//! carries the reader's message and position only; it claims no Python traceback chain.

use crate::{pyprofile::fs_decode, FrameRoot, SourceFrame, OWNER_FILE};
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::yaml::{self, YamlError};
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum LoadFailure<F = PyStr> {
    /// `ValueError: embedded null byte`.
    EmbeddedNull,
    /// An operating-system failure of `open`, with the path named in the error.
    Os { error: std::io::Error, filename: F },
    /// A YAML or decoding error the reader raised.
    Yaml(Box<YamlError>),
}

impl<F> LoadFailure<F> {
    /// The logical traceback of the original owner for this failure: `load_yaml` at the `open` line (105). `None` for a YAML failure and for
    /// a situation outside the profile: the chain is then not claimed.
    pub fn frames(&self) -> Option<Vec<SourceFrame>> {
        let owner = |line| SourceFrame {
            root: FrameRoot::Owner,
            file: OWNER_FILE,
            line,
            function: "load_yaml",
        };
        match self {
            LoadFailure::EmbeddedNull | LoadFailure::Os { .. } => {
                Some(vec![owner(105)])
            }
            LoadFailure::Yaml(_) => None,
        }
    }
}

/// Compatibility entry point for callers that expose the decoded filename.
pub fn load_yaml_path(path: &OsStr) -> Result<Value, LoadFailure> {
    load_yaml_at(Path::new(path)).map_err(|failure| match failure {
        LoadFailure::EmbeddedNull => LoadFailure::EmbeddedNull,
        LoadFailure::Os { error, filename } => LoadFailure::Os {
            error,
            filename: fs_decode(filename.as_os_str().as_bytes()),
        },
        LoadFailure::Yaml(error) => LoadFailure::Yaml(error),
    })
}

/// Read native YAML from a lexical path. The adapter chooses how to display I/O errors.
pub fn load_yaml_at(path: &Path) -> Result<Value, LoadFailure<PathBuf>> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(LoadFailure::EmbeddedNull);
    }
    let failed = |error: std::io::Error| LoadFailure::Os {
        error,
        filename: path.to_owned(),
    };
    let mut file = std::fs::File::open(path).map_err(failed)?;
    // `open()` refuses a directory at the call (EISDIR); `File::open` would succeed and fail at the first read
    if file.metadata().map(|m| m.is_dir()).unwrap_or(false) {
        return Err(failed(std::io::Error::from_raw_os_error(21)));
    }
    let mut content = Vec::new();
    file.read_to_end(&mut content).map_err(failed)?;
    yaml::from_slice(&content).map_err(|error| LoadFailure::Yaml(Box::new(error)))
}
