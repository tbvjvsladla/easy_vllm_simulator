use agent_runtime_support::json::wire::Record;
use agent_runtime_support::text::{CodePointString, Failure};
use recipe_runtime::operation_record::{render, render_line, Layout};

/// Format fixture record values without projecting exact numbers or code points.
pub trait InspectRecord {
    fn dumps_ascii(&self) -> Result<String, Failure>;
    fn dumps_unicode(&self) -> Result<CodePointString, Failure>;
    fn dumps_pretty(&self) -> Result<CodePointString, Failure>;
    fn display_text(&self) -> CodePointString;
}

impl InspectRecord for Record {
    fn dumps_ascii(&self) -> Result<String, Failure> {
        render_line(self)
    }

    fn dumps_unicode(&self) -> Result<CodePointString, Failure> {
        render(self, false, Layout::Compact)
    }

    fn dumps_pretty(&self) -> Result<CodePointString, Failure> {
        render(self, false, Layout::Pretty(2))
    }

    fn display_text(&self) -> CodePointString {
        match self {
            Record::String(text) => CodePointString::from_code_points(text.code_points().collect()),
            other => CodePointString::new(&other.repr()),
        }
    }
}
