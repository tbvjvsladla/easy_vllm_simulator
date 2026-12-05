use agent_runtime_support::json::wire::Text;
use recipe_runtime::error::Error;
use agent_runtime_support::json::wire::Record;
use recipe_runtime::operation_record::{render, render_line, Layout};

/// Format fixture record values without projecting exact numbers or code points.
pub trait InspectRecord {
    fn dumps_ascii(&self) -> Result<String, Error>;
    fn dumps_unicode(&self) -> Result<Text<'static>, Error>;
    fn dumps_pretty(&self) -> Result<Text<'static>, Error>;
    fn display_text(&self) -> Text<'static>;
}

impl InspectRecord for Record {
    fn dumps_ascii(&self) -> Result<String, Error> {
        render_line(self)
    }

    fn dumps_unicode(&self) -> Result<Text<'static>, Error> {
        render(self, false, Layout::Compact)
    }

    fn dumps_pretty(&self) -> Result<Text<'static>, Error> {
        render(self, false, Layout::Pretty(2))
    }

    fn display_text(&self) -> Text<'static> {
        match self {
            Record::String(text) => text.clone(),
            other => Text::from(other.repr()),
        }
    }
}
