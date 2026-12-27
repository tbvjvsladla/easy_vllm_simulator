//! Native runtime error values reported on standard error with exit status 1.

use agent_runtime_support::yaml::YamlError;
use std::fmt;

/// A runtime error formatted as `<Class>: <message>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raised(pub String);

impl Raised {
    /// Construct an error with a class name and detail message.
    pub fn new(class: &str, message: &str) -> Self {
        Self(format!("{class}: {message}"))
    }

    /// Format an I/O error together with the path it failed on.
    pub fn os(e: &std::io::Error, path: &str) -> Self {
        Self(crate::pathfmt::os_error(e, path))
    }

    /// Wrap a YAML parsing error.
    pub fn yaml(e: &YamlError) -> Self {
        Self::new("YAMLError", &e.to_string())
    }
}

impl fmt::Display for Raised {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Raised {}

/// Print `r` to standard error and return exit status 1.
pub fn exit(r: &Raised) -> i32 {
    eprintln!("{r}");
    1
}

#[cfg(test)]
mod tests {
    use super::Raised;
    use std::error::Error;

    #[test]
    fn raised_implements_display_and_error() {
        let err = Raised::new("UnknownProvider", "unregistered adapter");
        assert_eq!(err.to_string(), "UnknownProvider: unregistered adapter");
        assert!(err.source().is_none());
        let dyn_err: &dyn Error = &err;
        assert_eq!(dyn_err.to_string(), err.0);
    }

    #[test]
    fn raised_os_formats_path_error() {
        let io_err = std::io::Error::from_raw_os_error(2);
        let err = Raised::os(&io_err, "/tmp/missing.json");
        assert!(err.to_string().contains("/tmp/missing.json"));
    }
}
