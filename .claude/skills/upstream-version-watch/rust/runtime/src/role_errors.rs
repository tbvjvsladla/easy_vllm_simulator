//! File and YAML diagnostics for the native role CLI.

use crate::py_errors::strerror;
use agent_runtime_support::text::CodePointString;
use role_contract::load::LoadFailure;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

pub(crate) fn load_message(
    failure: LoadFailure<PathBuf>,
) -> Result<CodePointString, (&'static str, String)> {
    match failure {
        LoadFailure::EmbeddedNull => Ok(CodePointString::new("embedded null byte")),
        LoadFailure::Os { error, filename } => {
            let name = role_contract::pyprofile::fs_decode(filename.as_os_str().as_bytes());
            let errno = error
                .raw_os_error()
                .ok_or_else(|| ("open_failure", error.to_string()))?;
            Ok(CodePointString::new(&format!(
                "[Errno {errno}] {}: {}",
                strerror(errno),
                name.repr()
            )))
        }
        LoadFailure::Yaml(error) => Ok(CodePointString::new(&error.to_string())),
    }
}
