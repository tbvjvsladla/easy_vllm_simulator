//! Compatibility adapters for callers still using legacy text and error types.

use super::{CodePointString, Failure};
use crate::json::call::{Signature, Source};
use crate::json::wire::{EncodeError, Format, Record, Text};
use serde_json::Value as Json;
use std::borrow::Cow;

impl Signature {
    /// Bind the named slots of an already decoded request. Supplied arguments
    /// remain borrowed, including any identity in the caller's representation.
    pub fn bind_values<'a, T: Clone + From<Json>>(
        &self,
        args: &'a [T],
        keywords: impl IntoIterator<Item = (&'a CodePointString, &'a T)>,
    ) -> Result<Vec<Cow<'a, T>>, Failure> {
        let keywords: Vec<_> = keywords
            .into_iter()
            .map(|(key, value)| (Text::from_code_points(key.code_points().to_vec()), value))
            .collect();
        let sources = self
            .sources(args.len(), keywords.iter().map(|(key, _)| key))
            .map_err(|error| {
                Failure::with_message(
                    "TypeError",
                    CodePointString::from_code_points(error.message_points()),
                )
            })?;
        Ok(self
            .params
            .iter()
            .zip(sources)
            .map(|(param, source)| match source {
                Source::Positional(index) => Cow::Borrowed(&args[index]),
                Source::Keyword(index) => Cow::Borrowed(keywords[index].1),
                Source::Default => Cow::Owned(T::from(param.default.expect("bound default")())),
            })
            .collect())
    }
}

/// Sort using the legacy comparison error type.
pub fn sort_with(
    count: usize,
    less: &dyn Fn(usize, usize) -> Result<bool, Failure>,
) -> Result<Vec<usize>, Failure> {
    crate::sort_schedule::sort_indices(count, less)
}

impl Record {
    /// Encode a record as legacy text for existing stream encoders.
    pub fn encode(&self, format: Format) -> Result<CodePointString, EncodeError> {
        self.encode_text(format).map(CodePointString::from)
    }
}

impl From<Text<'_>> for CodePointString {
    fn from(text: Text<'_>) -> Self {
        Self::from_code_points(text.code_points().collect())
    }
}

impl From<&CodePointString> for Text<'static> {
    fn from(text: &CodePointString) -> Self {
        Self::from_code_points(text.code_points().to_vec())
    }
}
