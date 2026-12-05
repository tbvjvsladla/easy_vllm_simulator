//! Typed benchmark failures and their external diagnostic spelling.

use crate::wire_text::{wire_text, WireText};
use agent_runtime_support::decimal::NumberError;
use agent_runtime_support::json::wire::Text;
use std::fmt;

macro_rules! error_kinds {
    ($($kind:ident => $name:literal),+ $(,)?) => {
        /// Standard and library errors carried by benchmark adapters.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum ErrorKind {
            $($kind),+
        }

        impl ErrorKind {
            pub(crate) fn from_external_class(class: &str) -> Option<Self> {
                match class {
                    $($name => Some(Self::$kind),)+
                    _ => None,
                }
            }

            pub(crate) fn class(self) -> &'static str {
                match self {
                    $(Self::$kind => $name,)+
                }
            }
        }
    };
}

error_kinds! {
    ArgumentError => "ArgumentError",
    ArithmeticError => "ArithmeticError",
    AssertionError => "AssertionError",
    AttributeError => "AttributeError",
    BenchSectionFailure => "BenchSectionFailure",
    BlockingIOError => "BlockingIOError",
    BrokenPipeError => "BrokenPipeError",
    BufferError => "BufferError",
    BytesWarning => "BytesWarning",
    CalledProcessError => "CalledProcessError",
    ChildProcessError => "ChildProcessError",
    ConnectionAbortedError => "ConnectionAbortedError",
    ConnectionError => "ConnectionError",
    ConnectionRefusedError => "ConnectionRefusedError",
    ConnectionResetError => "ConnectionResetError",
    DeprecationWarning => "DeprecationWarning",
    EofError => "EOFError",
    EncodingWarning => "EncodingWarning",
    EnvironmentError => "EnvironmentError",
    Exception => "Exception",
    ExceptionGroup => "ExceptionGroup",
    FileExistsError => "FileExistsError",
    FileNotFoundError => "FileNotFoundError",
    FloatingPointError => "FloatingPointError",
    FutureWarning => "FutureWarning",
    HttpError => "HTTPError",
    IoError => "IOError",
    ImportError => "ImportError",
    ImportWarning => "ImportWarning",
    IncompleteRead => "IncompleteRead",
    IndentationError => "IndentationError",
    IndexError => "IndexError",
    InterruptedError => "InterruptedError",
    InvalidUrl => "InvalidURL",
    IsADirectoryError => "IsADirectoryError",
    JsonDecodeError => "JSONDecodeError",
    KeyError => "KeyError",
    LookupError => "LookupError",
    MemoryError => "MemoryError",
    ModuleNotFoundError => "ModuleNotFoundError",
    NameError => "NameError",
    NativeGuideLlmError => "NativeGuideLlmError",
    NotADirectoryError => "NotADirectoryError",
    NotImplementedError => "NotImplementedError",
    OsError => "OSError",
    OverflowError => "OverflowError",
    OwnerBridgeError => "OwnerBridgeError",
    PendingDeprecationWarning => "PendingDeprecationWarning",
    PermissionError => "PermissionError",
    ProcessLookupError => "ProcessLookupError",
    RecursionError => "RecursionError",
    ReferenceError => "ReferenceError",
    ResourceWarning => "ResourceWarning",
    RoleContractBridgeError => "RoleContractBridgeError",
    RuntimeError => "RuntimeError",
    RuntimeWarning => "RuntimeWarning",
    SameFileError => "SameFileError",
    StopAsyncIteration => "StopAsyncIteration",
    StopIteration => "StopIteration",
    SyntaxError => "SyntaxError",
    SyntaxWarning => "SyntaxWarning",
    SystemError => "SystemError",
    TabError => "TabError",
    TimeoutError => "TimeoutError",
    TimeoutExpired => "TimeoutExpired",
    TypeError => "TypeError",
    UrlError => "URLError",
    UnboundLocalError => "UnboundLocalError",
    UnicodeDecodeError => "UnicodeDecodeError",
    UnicodeEncodeError => "UnicodeEncodeError",
    UnicodeError => "UnicodeError",
    UnicodeTranslateError => "UnicodeTranslateError",
    UnicodeWarning => "UnicodeWarning",
    UnsupportedInput => "UnsupportedInput",
    UserWarning => "UserWarning",
    ValueError => "ValueError",
    Warning => "Warning",
    YamlError => "YAMLError",
    ZeroDivisionError => "ZeroDivisionError",
}

/// Benchmark failures shared by readers and CLI adapters.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    Preset(WireText),
    RepeatAxis(WireText),
    Classify(WireText),
    Render(WireText),
    LiteIdentity(WireText),
    NamingCollisionExhausted(WireText),
    NamingSourceUnreadable(WireText),
    Pin(WireText),
    BenchPresetConfiguration(WireText),
    ClassifyCellConfiguration(WireText),
    RepeatAxisConfiguration(WireText),
    ResolveTopologyConfiguration(WireText),
    CampaignRouteObserver(WireText),
    CampaignOwnerAdapter(WireText),
    Exit(i32),
    ExitReason(WireText),
    Builtin(ErrorKind, WireText),
}

impl Failure {
    pub(crate) fn builtin(kind: ErrorKind, message: &str) -> Self {
        Self::Builtin(kind, wire_text(message))
    }

    /// Translate a class supplied by an owner or a shared decoder at its boundary.
    pub(crate) fn from_external(class: &str, message: WireText) -> Self {
        match class {
            "PresetError" => Self::Preset(message),
            "RepeatAxisError" => Self::RepeatAxis(message),
            "ClassifyError" => Self::Classify(message),
            "RenderError" => Self::Render(message),
            "LiteIdentityError" => Self::LiteIdentity(message),
            "NamingCollisionExhausted" => Self::NamingCollisionExhausted(message),
            "NamingSourceUnreadable" => Self::NamingSourceUnreadable(message),
            "PinError" => Self::Pin(message),
            "BenchPresetConfigurationError" => Self::BenchPresetConfiguration(message),
            "ClassifyCellConfigurationError" => Self::ClassifyCellConfiguration(message),
            "RepeatAxisConfigurationError" => Self::RepeatAxisConfiguration(message),
            "ResolveTopologyConfigurationError" => Self::ResolveTopologyConfiguration(message),
            "CampaignRouteObserverError" => Self::CampaignRouteObserver(message),
            "CampaignOwnerAdapterError" => Self::CampaignOwnerAdapter(message),
            "SystemExit" => Self::ExitReason(message),
            _ => match ErrorKind::from_external_class(class) {
                Some(kind) => Self::Builtin(kind, message),
                None => Self::Builtin(
                    ErrorKind::RuntimeError,
                    format!("{class}: {message}").into(),
                ),
            },
        }
    }

    pub fn class(&self) -> &'static str {
        match self {
            Self::Preset(_) => "PresetError",
            Self::RepeatAxis(_) => "RepeatAxisError",
            Self::Classify(_) => "ClassifyError",
            Self::Render(_) => "RenderError",
            Self::LiteIdentity(_) => "LiteIdentityError",
            Self::NamingCollisionExhausted(_) => "NamingCollisionExhausted",
            Self::NamingSourceUnreadable(_) => "NamingSourceUnreadable",
            Self::Pin(_) => "PinError",
            Self::BenchPresetConfiguration(_) => "BenchPresetConfigurationError",
            Self::ClassifyCellConfiguration(_) => "ClassifyCellConfigurationError",
            Self::RepeatAxisConfiguration(_) => "RepeatAxisConfigurationError",
            Self::ResolveTopologyConfiguration(_) => "ResolveTopologyConfigurationError",
            Self::CampaignRouteObserver(_) => "CampaignRouteObserverError",
            Self::CampaignOwnerAdapter(_) => "CampaignOwnerAdapterError",
            Self::Exit(_) | Self::ExitReason(_) => "SystemExit",
            Self::Builtin(kind, _) => kind.class(),
        }
    }

    pub fn message(&self) -> WireText {
        match self {
            Self::Preset(message)
            | Self::RepeatAxis(message)
            | Self::Classify(message)
            | Self::Render(message)
            | Self::LiteIdentity(message)
            | Self::NamingCollisionExhausted(message)
            | Self::NamingSourceUnreadable(message)
            | Self::Pin(message)
            | Self::BenchPresetConfiguration(message)
            | Self::ClassifyCellConfiguration(message)
            | Self::RepeatAxisConfiguration(message)
            | Self::ResolveTopologyConfiguration(message)
            | Self::CampaignRouteObserver(message)
            | Self::CampaignOwnerAdapter(message)
            | Self::ExitReason(message)
            | Self::Builtin(_, message) => message.clone(),
            Self::Exit(status) => wire_text(&status.to_string()),
        }
    }

    pub fn text(&self) -> Text<'_> {
        self.message()
    }

    pub(crate) fn kind(&self) -> Option<ErrorKind> {
        match self {
            Self::Builtin(kind, _) => Some(*kind),
            _ => None,
        }
    }

    pub fn is_value_error(&self) -> bool {
        matches!(self, Self::Builtin(ErrorKind::ValueError, _))
    }

    pub(crate) fn with_diagnostic(mut self, diagnostic: WireText) -> Self {
        match &mut self {
            Self::Preset(message)
            | Self::RepeatAxis(message)
            | Self::Classify(message)
            | Self::Render(message)
            | Self::LiteIdentity(message)
            | Self::NamingCollisionExhausted(message)
            | Self::NamingSourceUnreadable(message)
            | Self::Pin(message)
            | Self::BenchPresetConfiguration(message)
            | Self::ClassifyCellConfiguration(message)
            | Self::RepeatAxisConfiguration(message)
            | Self::ResolveTopologyConfiguration(message)
            | Self::CampaignRouteObserver(message)
            | Self::CampaignOwnerAdapter(message)
            | Self::ExitReason(message)
            | Self::Builtin(_, message) => *message = diagnostic,
            Self::Exit(_) => {}
        }
        self
    }

    pub fn line(&self) -> WireText {
        let mut line = wire_text(self.class());
        let message = self.message();
        if !message.is_empty() {
            line.push_str(": ");
            line.push_text(&message);
        }
        line
    }
}

impl From<NumberError> for Failure {
    fn from(error: NumberError) -> Self {
        Self::from_external(error.class, error.message.into())
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.line().fmt(f)
    }
}

impl std::error::Error for Failure {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SweepError {
    /// Python `StopEvalError`: the state or declaration cannot be judged, so no stop decision is made.
    StopEval(String),
    /// Python `TypeError` from iterating a truthy non-iterable `cells_remaining` (`int`, `float` or `bool`).
    NotIterable { type_name: &'static str },
    /// Python `OverflowError` from converting a timestamp near the calendar limits to UTC.
    Overflow(String),
}

impl SweepError {
    pub(crate) fn stop_eval(message: impl Into<String>) -> Self {
        SweepError::StopEval(message.into())
    }

    /// The Python exception class name.
    pub fn python_type(&self) -> &'static str {
        match self {
            SweepError::StopEval(_) => "StopEvalError",
            SweepError::NotIterable { .. } => "TypeError",
            SweepError::Overflow(_) => "OverflowError",
        }
    }

    /// `str(exception)` as Python renders it.
    pub fn message(&self) -> String {
        match self {
            SweepError::StopEval(message) | SweepError::Overflow(message) => message.clone(),
            SweepError::NotIterable { type_name } => {
                format!("'{type_name}' object is not iterable")
            }
        }
    }

    /// Only `StopEvalError` is handled by the original CLI (exit 2); the others escape as tracebacks (exit 1).
    pub fn is_declaration_error(&self) -> bool {
        matches!(self, SweepError::StopEval(_))
    }
}

impl fmt::Display for SweepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for SweepError {}
