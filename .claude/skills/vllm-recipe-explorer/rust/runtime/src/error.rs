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
    External(&'static str),
}

impl ErrorKind {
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

impl From<NumberError> for Error {
    fn from(error: NumberError) -> Self {
        let kind = match error.class {
            "OverflowError" => ErrorKind::Overflow,
            "TypeError" => ErrorKind::Type,
            "ValueError" => ErrorKind::Value,
            "ZeroDivisionError" => ErrorKind::DivisionByZero,
            class => ErrorKind::External(class),
        };
        Self::new(kind, error.message)
    }
}
