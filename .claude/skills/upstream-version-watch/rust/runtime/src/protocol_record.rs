use agent_runtime_support::json::wire::{self, Record, Text};
use recipe_runtime::error::Error;
use recipe_runtime::operation_record::{self, Layout};

pub(crate) use operation_record::render_wire as render;

pub(crate) fn read(input: &str) -> Result<Record, wire::Error> {
    wire::from_str(input).map(|document| Record::decode(document.root()))
}

pub(crate) fn read_points(input: &Text<'static>) -> Result<Record, wire::Error> {
    match input.as_str() {
        Some(text) => read(text),
        None => wire::from_code_points(input.code_points(), false),
    }
}

pub(crate) fn ascii(value: &Record, layout: Layout) -> Result<String, Error> {
    render(value, true, layout).map(|text| text.into_utf8().expect("ASCII JSON"))
}

pub(crate) fn unicode(value: &Record, layout: Layout) -> Option<String> {
    render(value, false, layout).ok()?.into_utf8()
}

pub(crate) fn sorted(value: &Record) -> Record {
    match value {
        Record::Object(fields) => {
            let mut fields: Vec<_> = fields
                .iter()
                .map(|(key, value)| (key.clone(), sorted(value)))
                .collect();
            fields.sort_by(|(a, _), (b, _)| a.code_points().cmp(b.code_points()));
            Record::Object(fields)
        }
        Record::Array(items) => Record::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

pub(crate) fn read_line(line: &[u8]) -> Result<Record, wire::Error> {
    wire::from_stdin(line).map(|document| Record::decode(document.root()))
}
