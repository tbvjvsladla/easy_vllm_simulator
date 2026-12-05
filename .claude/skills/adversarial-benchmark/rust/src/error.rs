//! The failures the original program can raise, kept as distinct kinds so callers can map them to exit codes.

use crate::wire_text::WireText;
use agent_runtime_support::decimal::NumberError;
use agent_runtime_support::json::wire::Text;
use std::fmt;

/// Failures shared by benchmark readers and their CLI adapters.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    InvalidValue(String),
    InvalidType(String),
    Exit(String),
    Overflow(String),
    Encode(String),
    Decode(String),
    Reported {
        class: &'static str,
        message: String,
    },
    Wire {
        class: &'static str,
        message: WireText,
    },
}

impl Failure {
    pub fn new(class: &'static str, message: &str) -> Self {
        Self::with_text(class, message.to_owned())
    }

    fn with_text(class: &'static str, message: String) -> Self {
        match class {
            "ValueError" => Self::InvalidValue(message),
            "TypeError" => Self::InvalidType(message),
            "SystemExit" => Self::Exit(message),
            "OverflowError" => Self::Overflow(message),
            "UnicodeEncodeError" => Self::Encode(message),
            "UnicodeDecodeError" => Self::Decode(message),
            _ => Self::Reported { class, message },
        }
    }

    pub fn with_message(class: &'static str, message: WireText) -> Self {
        if message.as_str().is_some() {
            Self::with_text(class, message.into_utf8().expect("checked UTF-8"))
        } else {
            Self::Wire { class, message }
        }
    }

    pub fn class(&self) -> &'static str {
        match self {
            Self::InvalidValue(_) => "ValueError",
            Self::InvalidType(_) => "TypeError",
            Self::Exit(_) => "SystemExit",
            Self::Overflow(_) => "OverflowError",
            Self::Encode(_) => "UnicodeEncodeError",
            Self::Decode(_) => "UnicodeDecodeError",
            Self::Reported { class, .. } | Self::Wire { class, .. } => class,
        }
    }

    pub fn message(&self) -> WireText {
        self.text().into_owned()
    }

    pub fn text(&self) -> Text<'_> {
        match self {
            Self::InvalidValue(text)
            | Self::InvalidType(text)
            | Self::Exit(text)
            | Self::Overflow(text)
            | Self::Encode(text)
            | Self::Decode(text)
            | Self::Reported { message: text, .. } => Text::from(text.as_str()),
            Self::Wire { message, .. } => message.clone(),
        }
    }

    pub fn is_value_error(&self) -> bool {
        matches!(
            self,
            Self::InvalidValue(_)
                | Self::Wire {
                    class: "ValueError",
                    ..
                }
        )
    }

    pub fn line(&self) -> WireText {
        let mut line = WireText::from(self.class());
        let text = self.text();
        if !text.is_empty() {
            line.push_str(": ");
            line.push_text(&text);
        }
        line
    }
}

impl From<NumberError> for Failure {
    fn from(error: NumberError) -> Self {
        Self::with_text(error.class, error.message)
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
