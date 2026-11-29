use agent_runtime_support::json::wire::{self, Error, Record, Text};
use agent_runtime_support::text::{CodePointString, Failure};
use recipe_runtime::operation_record::{render, Layout};

pub(crate) fn read(input: &str) -> Result<Record, Error> {
    wire::from_str(input).map(|doc| Record::decode(doc.root()))
}

pub(crate) fn read_points(input: &CodePointString) -> Result<Record, Error> {
    match input.to_utf8() {
        Some(input) => read(&input),
        None => wire::from_code_points(input.code_points().iter().copied(), false),
    }
}

pub(crate) fn points(text: &Text<'_>) -> CodePointString {
    CodePointString::from_code_points(text.code_points().collect())
}

pub(crate) fn ascii(value: &Record, layout: Layout) -> Result<String, Failure> {
    render(value, true, layout).map(|text| text.to_utf8().expect("ASCII JSON"))
}

pub(crate) fn unicode(value: &Record, layout: Layout) -> Option<String> {
    render(value, false, layout).ok()?.to_utf8()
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
