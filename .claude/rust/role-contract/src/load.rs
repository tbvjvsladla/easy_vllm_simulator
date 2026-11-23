//! `load_yaml(path)`: open the file and read it with the common YAML reader ([`agent_runtime_support::yaml`], the YAML 1.2 core reader
//! over yaml-rust2 with `<<` merge).
//!
//! Failures are returned as data ([`LoadFailure`]) so a shell can build the error it needs; nothing is turned into a string here. A YAML failure
//! carries the reader's message and position only; it claims no Python traceback chain.

use crate::{FrameRoot, SourceFrame, OWNER_FILE};
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::PyValue;
use agent_runtime_support::yaml::{self, YamlError};

#[derive(Debug)]
pub enum LoadFailure {
    /// `open()` of a value that is not a path: `expected str, bytes or os.PathLike object, not 'T'` (the `T` is the type name).
    NotPathLike(&'static str),
    /// `ValueError: embedded null byte`.
    EmbeddedNull,
    /// An operating-system failure of `open`, with the path text Python names in the error.
    Os {
        error: std::io::Error,
        filename: PyStr,
    },
    /// A YAML or decoding error the reader raised.
    Yaml(Box<YamlError>),
    /// A situation outside the named profile.
    Unsupported {
        boundary: &'static str,
        detail: String,
    },
}

impl LoadFailure {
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
            LoadFailure::NotPathLike(_) | LoadFailure::EmbeddedNull | LoadFailure::Os { .. } => {
                Some(vec![owner(105)])
            }
            LoadFailure::Unsupported { .. } | LoadFailure::Yaml(_) => None,
        }
    }
}

/// `load_yaml(path)`.
pub fn load_yaml(path: &PyValue) -> Result<PyValue, LoadFailure> {
    load_with(path)
}

/// `load_yaml(path)` for a caller that keys dictionaries or tests membership with the loaded values. The reader refuses `.nan`, so there is no
/// NaN identity to keep and this is `load_yaml`.
pub fn load_yaml_objects(path: &PyValue) -> Result<PyValue, LoadFailure> {
    load_yaml(path)
}

fn load_with(path: &PyValue) -> Result<PyValue, LoadFailure> {
    let name = match path.peel() {
        PyValue::Str(text) => text.clone(),
        PyValue::Bool(_) | PyValue::Int(_) => {
            return Err(LoadFailure::Unsupported {
                boundary: "open_file_descriptor",
                detail: "an integer path is a file descriptor for open(); not modelled".to_string(),
            })
        }
        PyValue::Bytes(_) => {
            return Err(LoadFailure::Unsupported {
                boundary: "open_bytes_path",
                detail: "a bytes path names its file in bytes in the errors; not modelled"
                    .to_string(),
            })
        }
        other => return Err(LoadFailure::NotPathLike(other.type_name())),
    };
    let bytes = name
        .to_surrogateescape_bytes()
        .map_err(|_| LoadFailure::Unsupported {
            boundary: "path_encoding",
            detail: "the path cannot be encoded for the file system".to_string(),
        })?;
    if bytes.contains(&0) {
        return Err(LoadFailure::EmbeddedNull);
    }
    use std::os::unix::ffi::OsStringExt;
    let os_path = std::path::PathBuf::from(std::ffi::OsString::from_vec(bytes));
    let failed = |error: std::io::Error| LoadFailure::Os {
        error,
        filename: name.clone(),
    };
    let mut file = std::fs::File::open(&os_path).map_err(failed)?;
    // `open()` refuses a directory at the call (EISDIR); `File::open` would succeed and fail at the first read
    if file.metadata().map(|m| m.is_dir()).unwrap_or(false) {
        return Err(failed(std::io::Error::from_raw_os_error(21)));
    }
    let mut content = Vec::new();
    {
        use std::io::Read;
        file.read_to_end(&mut content).map_err(failed)?;
    }
    yaml::from_slice(&content)
        .map(|value| PyValue::from(&value))
        .map_err(|error| LoadFailure::Yaml(Box::new(error)))
}
