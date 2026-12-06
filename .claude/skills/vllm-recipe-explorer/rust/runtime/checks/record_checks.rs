use agent_runtime_support::json::wire::Record;
use recipe_runtime::error::Error;
use recipe_runtime::operation_record::{render, render_line, Layout};

/// Format fixture record values without projecting exact numbers or code points.
pub trait InspectRecord {
    fn dumps_ascii(&self) -> Result<String, Error>;
    fn dumps_unicode(&self) -> Result<String, Error>;
    fn dumps_pretty(&self) -> Result<String, Error>;
    fn display_text(&self) -> String;
}

impl InspectRecord for Record {
    fn dumps_ascii(&self) -> Result<String, Error> {
        render_line(self)
    }

    fn dumps_unicode(&self) -> Result<String, Error> {
        render(self, false, Layout::Compact)
    }

    fn dumps_pretty(&self) -> Result<String, Error> {
        render(self, false, Layout::Pretty(2))
    }

    fn display_text(&self) -> String {
        match self {
            Record::String(text) => text.to_string(),
            other => other.repr(),
        }
    }
}
