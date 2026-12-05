use agent_runtime_support::json::wire::{self, Error, Record, Text};
use agent_runtime_support::text::{CodePointString, Failure};
use recipe_runtime::error::{Error as RecipeError, ErrorKind};
use recipe_runtime::escalation::Raised;
use recipe_runtime::operation_record::{self, Layout};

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
    operation_record::render(value, true, layout)
        .map(|text| text.into_utf8().expect("ASCII JSON"))
        .map_err(recipe_failure)
}

pub(crate) fn unicode(value: &Record, layout: Layout) -> Option<String> {
    operation_record::render(value, false, layout)
        .ok()?
        .into_utf8()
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

/// Bridge the recipe owner's wire API while this crate still uses its previous text and error types.
pub(crate) fn text(value: &CodePointString) -> Text<'static> {
    value.into()
}

pub(crate) fn recipe_failure(error: RecipeError) -> Failure {
    Failure::with_message(error.class(), error.wire_message().into())
}

pub(crate) fn raised_from_failure(error: Failure) -> Raised {
    Raised::from(RecipeError::from_wire(
        ErrorKind::External(error.class),
        (&error.message).into(),
    ))
}

pub(crate) fn render(
    value: &Record,
    ascii: bool,
    layout: Layout,
) -> Result<CodePointString, Failure> {
    operation_record::render(value, ascii, layout)
        .map(Into::into)
        .map_err(recipe_failure)
}

pub(crate) fn evaluate_jsonl(
    input: &[u8],
    mut answer: impl FnMut(&CodePointString) -> Record,
) -> Result<Vec<u8>, Failure> {
    operation_record::evaluate_jsonl(input, |line| {
        answer(&CodePointString::from_surrogateescape(line))
    })
    .map_err(recipe_failure)
}

pub(crate) fn raised(class: &str, module: &str, message: CodePointString) -> Raised {
    Raised::new(class, module, (&message).into())
}

pub(crate) fn request(line: &CodePointString) -> Result<operation_record::Request, Record> {
    let input = line.to_surrogateescape_bytes().map_err(|error| {
        operation_record::reply(
            Record::Null,
            [
                ("kind", operation_record::string("exception")),
                ("type", operation_record::string("RequestError")),
                ("message", operation_record::string(&error.to_string())),
            ],
            Vec::new(),
            Vec::new(),
        )
    })?;
    operation_record::request(&input)
}
