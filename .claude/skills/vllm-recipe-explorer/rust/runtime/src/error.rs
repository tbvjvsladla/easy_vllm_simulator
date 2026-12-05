//! Typed errors for recipe operations and their external diagnostics.

use agent_runtime_support::decimal::NumberError;
use agent_runtime_support::json::wire::Text;
use std::borrow::Cow;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Assertion,
    Attribute,
    WouldBlock,
    Boundary,
    BrokenPipe,
    ChildProcess,
    ConnectionAborted,
    ConnectionRefused,
    ConnectionReset,
    FileExists,
    FileNotFound,
    IncompleteRead,
    Index,
    Interrupted,
    InvalidUrl,
    IsDirectory,
    JsonDecode,
    MissingKey,
    Memory,
    ModuleNotFound,
    NotDirectory,
    NotImplemented,
    Io,
    Overflow,
    PermissionDenied,
    ProcessLookup,
    RecursionLimit,
    Request,
    Runtime,
    SessionAborted,
    FixtureSpec,
    Timeout,
    Type,
    TextDecode,
    TextEncode,
    Value,
    Yaml,
    DivisionByZero,
    BinaryLayout,
    Exception,
    Arithmetic,
    Import,
    Lookup,
    Connection,
    Classify,
    HttpStatus,
    Url,
    Certificate,
    RemoteDisconnected,
    LineTooLong,
    UnknownProtocol,
    BadStatusLine,
    ContentTooShort,
    ContractViolation,
    YamlScanner,
    YamlParser,
    YamlComposer,
    YamlConstructor,
    YamlReader,
    PackageNotFound,
    Unicode,
    BadZip,
    EndOfFile,
    StopIteration,
    HttpProtocol,
    InvalidVersion,
    Argument,
    Exit(i32),
    External(&'static str),
}

impl ErrorKind {
    /// Decode a diagnostic label received from a legacy producer.
    pub fn from_class(class: &str) -> Option<Self> {
        Some(match class {
            "AssertionError" => Self::Assertion,
            "AttributeError" => Self::Attribute,
            "BlockingIOError" => Self::WouldBlock,
            "BoundaryViolation" => Self::Boundary,
            "BrokenPipeError" => Self::BrokenPipe,
            "ChildProcessError" => Self::ChildProcess,
            "ConnectionAbortedError" => Self::ConnectionAborted,
            "ConnectionRefusedError" => Self::ConnectionRefused,
            "ConnectionResetError" => Self::ConnectionReset,
            "FileExistsError" => Self::FileExists,
            "FileNotFoundError" => Self::FileNotFound,
            "IncompleteRead" => Self::IncompleteRead,
            "IndexError" => Self::Index,
            "InterruptedError" => Self::Interrupted,
            "InvalidURL" => Self::InvalidUrl,
            "IsADirectoryError" => Self::IsDirectory,
            "JSONDecodeError" => Self::JsonDecode,
            "KeyError" => Self::MissingKey,
            "MemoryError" => Self::Memory,
            "ModuleNotFoundError" => Self::ModuleNotFound,
            "NotADirectoryError" => Self::NotDirectory,
            "NotImplementedError" => Self::NotImplemented,
            "OSError" => Self::Io,
            "OverflowError" => Self::Overflow,
            "PermissionError" => Self::PermissionDenied,
            "ProcessLookupError" => Self::ProcessLookup,
            "RecursionError" => Self::RecursionLimit,
            "RequestError" => Self::Request,
            "RuntimeError" => Self::Runtime,
            "SessionAborted" => Self::SessionAborted,
            "SpecError" => Self::FixtureSpec,
            "TimeoutError" => Self::Timeout,
            "TypeError" => Self::Type,
            "UnicodeDecodeError" => Self::TextDecode,
            "UnicodeEncodeError" => Self::TextEncode,
            "ValueError" => Self::Value,
            "YAMLError" => Self::Yaml,
            "ZeroDivisionError" => Self::DivisionByZero,
            "error" => Self::BinaryLayout,
            "Exception" => Self::Exception,
            "ArithmeticError" => Self::Arithmetic,
            "ImportError" => Self::Import,
            "LookupError" => Self::Lookup,
            "ConnectionError" => Self::Connection,
            "ClassifyError" => Self::Classify,
            "HTTPError" => Self::HttpStatus,
            "URLError" => Self::Url,
            "SSLCertVerificationError" => Self::Certificate,
            "RemoteDisconnected" => Self::RemoteDisconnected,
            "LineTooLong" => Self::LineTooLong,
            "UnknownProtocol" => Self::UnknownProtocol,
            "BadStatusLine" => Self::BadStatusLine,
            "ContentTooShortError" => Self::ContentTooShort,
            "ContractViolation" => Self::ContractViolation,
            "ScannerError" => Self::YamlScanner,
            "ParserError" => Self::YamlParser,
            "ComposerError" => Self::YamlComposer,
            "ConstructorError" => Self::YamlConstructor,
            "ReaderError" => Self::YamlReader,
            "PackageNotFoundError" => Self::PackageNotFound,
            "UnicodeError" => Self::Unicode,
            "BadZipFile" => Self::BadZip,
            "EOFError" => Self::EndOfFile,
            "StopIteration" => Self::StopIteration,
            "HTTPException" => Self::HttpProtocol,
            "InvalidVersion" => Self::InvalidVersion,
            "ArgumentError" => Self::Argument,
            _ => return None,
        })
    }

    pub fn class(self) -> &'static str {
        match self {
            Self::Assertion => "AssertionError",
            Self::Attribute => "AttributeError",
            Self::WouldBlock => "BlockingIOError",
            Self::Boundary => "BoundaryViolation",
            Self::BrokenPipe => "BrokenPipeError",
            Self::ChildProcess => "ChildProcessError",
            Self::ConnectionAborted => "ConnectionAbortedError",
            Self::ConnectionRefused => "ConnectionRefusedError",
            Self::ConnectionReset => "ConnectionResetError",
            Self::FileExists => "FileExistsError",
            Self::FileNotFound => "FileNotFoundError",
            Self::IncompleteRead => "IncompleteRead",
            Self::Index => "IndexError",
            Self::Interrupted => "InterruptedError",
            Self::InvalidUrl => "InvalidURL",
            Self::IsDirectory => "IsADirectoryError",
            Self::JsonDecode => "JSONDecodeError",
            Self::MissingKey => "KeyError",
            Self::Memory => "MemoryError",
            Self::ModuleNotFound => "ModuleNotFoundError",
            Self::NotDirectory => "NotADirectoryError",
            Self::NotImplemented => "NotImplementedError",
            Self::Io => "OSError",
            Self::Overflow => "OverflowError",
            Self::PermissionDenied => "PermissionError",
            Self::ProcessLookup => "ProcessLookupError",
            Self::RecursionLimit => "RecursionError",
            Self::Request => "RequestError",
            Self::Runtime => "RuntimeError",
            Self::SessionAborted => "SessionAborted",
            Self::FixtureSpec => "SpecError",
            Self::Timeout => "TimeoutError",
            Self::Type => "TypeError",
            Self::TextDecode => "UnicodeDecodeError",
            Self::TextEncode => "UnicodeEncodeError",
            Self::Value => "ValueError",
            Self::Yaml => "YAMLError",
            Self::DivisionByZero => "ZeroDivisionError",
            Self::BinaryLayout => "error",
            Self::Exception => "Exception",
            Self::Arithmetic => "ArithmeticError",
            Self::Import => "ImportError",
            Self::Lookup => "LookupError",
            Self::Connection => "ConnectionError",
            Self::Classify => "ClassifyError",
            Self::HttpStatus => "HTTPError",
            Self::Url => "URLError",
            Self::Certificate => "SSLCertVerificationError",
            Self::RemoteDisconnected => "RemoteDisconnected",
            Self::LineTooLong => "LineTooLong",
            Self::UnknownProtocol => "UnknownProtocol",
            Self::BadStatusLine => "BadStatusLine",
            Self::ContentTooShort => "ContentTooShortError",
            Self::ContractViolation => "ContractViolation",
            Self::YamlScanner => "ScannerError",
            Self::YamlParser => "ParserError",
            Self::YamlComposer => "ComposerError",
            Self::YamlConstructor => "ConstructorError",
            Self::YamlReader => "ReaderError",
            Self::PackageNotFound => "PackageNotFoundError",
            Self::Unicode => "UnicodeError",
            Self::BadZip => "BadZipFile",
            Self::EndOfFile => "EOFError",
            Self::StopIteration => "StopIteration",
            Self::HttpProtocol => "HTTPException",
            Self::InvalidVersion => "InvalidVersion",
            Self::Argument => "ArgumentError",
            Self::Exit(_) => "SystemExit",
            Self::External(name) => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Message(ErrorKind, String),
    Wire(ErrorKind, Text<'static>),
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self::Message(kind, message.into())
    }

    pub fn from_wire(kind: ErrorKind, message: Text<'static>) -> Self {
        if let Some(text) = message.as_str() {
            Self::new(kind, text)
        } else {
            Self::Wire(kind, message)
        }
    }

    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Message(kind, _) | Self::Wire(kind, _) => *kind,
        }
    }

    pub fn class(&self) -> &'static str {
        self.kind().class()
    }

    pub fn message(&self) -> Cow<'_, str> {
        match self {
            Self::Message(_, message) => Cow::Borrowed(message),
            Self::Wire(_, message) => Cow::Owned(message.to_string()),
        }
    }

    pub fn wire_message(&self) -> Text<'static> {
        match self {
            Self::Message(_, message) => message.clone().into(),
            Self::Wire(_, message) => message.clone(),
        }
    }

    pub fn is_value_error(&self) -> bool {
        self.kind() == ErrorKind::Value
    }

    pub fn line(&self) -> Text<'static> {
        let mut line = Text::from(self.class()).into_owned();
        let message = self.wire_message();
        if message.code_points().next().is_some() {
            line.push_str(": ");
            line.push_text(&message);
        }
        line
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.line().fmt(f)
    }
}

impl std::error::Error for Error {}

impl Error {
    pub fn number_kind(error: &NumberError) -> ErrorKind {
        ErrorKind::from_class(error.class).unwrap_or(ErrorKind::External(error.class))
    }
}

impl From<NumberError> for Error {
    fn from(error: NumberError) -> Self {
        let kind = Self::number_kind(&error);
        Self::new(kind, error.message)
    }
}
