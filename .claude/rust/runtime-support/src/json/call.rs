//! Bind positional and keyword arguments from a validated JSON request.

use super::wire::{Array, Fields, Text, Value};
use crate::text::{CodePointString, Failure};
use serde_json::Value as Json;
use std::borrow::Cow;
use std::fmt;

pub struct Param {
    pub name: &'static str,
    pub default: Option<fn() -> Json>,
}

pub const fn required(name: &'static str) -> Param {
    Param {
        name,
        default: None,
    }
}

pub const fn optional(name: &'static str, default: fn() -> Json) -> Param {
    Param {
        name,
        default: Some(default),
    }
}

/// Parameters are positional or keyword. Defaults follow the required parameters.
pub struct Signature {
    pub name: &'static str,
    pub params: &'static [Param],
    pub rest: bool,
}

#[derive(Debug)]
enum Slot<'a> {
    Supplied(Value<'a>),
    Default(Json),
}

#[derive(Debug)]
pub struct Bound<'a> {
    slots: Vec<Slot<'a>>,
    rest: Vec<(&'a Text<'a>, Value<'a>)>,
}

#[derive(Clone, Copy, Debug)]
pub enum Argument<'a> {
    Supplied(Value<'a>),
    Default(&'a Json),
}

impl Bound<'_> {
    pub fn get(&self, index: usize) -> Option<Argument<'_>> {
        Some(match self.slots.get(index)? {
            Slot::Supplied(value) => Argument::Supplied(*value),
            Slot::Default(value) => Argument::Default(value),
        })
    }

    /// Explicit JSON null counts as supplied.
    pub fn is_supplied(&self, index: usize) -> bool {
        matches!(self.get(index), Some(Argument::Supplied(_)))
    }

    pub fn rest(&self) -> &[(&Text<'_>, Value<'_>)] {
        &self.rest
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct BindError<'a> {
    pub function: &'static str,
    pub kind: ErrorKind<'a>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ErrorKind<'a> {
    UnexpectedKeyword(&'a Text<'a>),
    MultipleValues {
        parameter: &'static str,
    },
    TooManyPositionals {
        required: usize,
        total: usize,
        given: usize,
    },
    Missing {
        parameters: Vec<&'static str>,
    },
}

impl BindError<'_> {
    /// The diagnostic as raw code points, including any lone surrogate in a keyword.
    pub fn message_points(&self) -> Vec<u32> {
        match self.kind {
            ErrorKind::UnexpectedKeyword(key) => self
                .unexpected_prefix()
                .chars()
                .map(u32::from)
                .chain(key.code_points())
                .chain(std::iter::once(u32::from('\'')))
                .collect(),
            _ => self.to_string().chars().map(u32::from).collect(),
        }
    }

    fn unexpected_prefix(&self) -> String {
        format!("{}() got an unexpected keyword argument '", self.function)
    }
}

impl fmt::Display for BindError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let ErrorKind::UnexpectedKeyword(key) = self.kind {
            return write!(f, "{}{key}'", self.unexpected_prefix());
        }
        write!(f, "{}() ", self.function)?;
        match &self.kind {
            ErrorKind::UnexpectedKeyword(_) => unreachable!("unexpected keyword displayed above"),
            ErrorKind::MultipleValues { parameter } => {
                write!(f, "got multiple values for argument '{parameter}'")
            }
            ErrorKind::TooManyPositionals {
                required,
                total,
                given,
            } => {
                if required == total {
                    write!(f, "takes {total} positional argument{}", plural(*total))?;
                } else {
                    write!(f, "takes from {required} to {total} positional arguments")?;
                }
                let verb = if *given == 1 { "was" } else { "were" };
                write!(f, " but {given} {verb} given")
            }
            ErrorKind::Missing { parameters } => {
                let count = parameters.len();
                write!(
                    f,
                    "missing {count} required positional argument{}: ",
                    plural(count)
                )?;
                for (index, name) in parameters.iter().enumerate() {
                    let separator = match index {
                        0 => "",
                        1 if count == 2 => " and ",
                        index if index + 1 == count => ", and ",
                        _ => ", ",
                    };
                    write!(f, "{separator}'{name}'")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for BindError<'_> {}

fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

/// A parameter's location in the original request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Positional(usize),
    Keyword(usize),
    Default,
}

impl Signature {
    /// Bind by position so owned operation records can borrow their original
    /// arguments, or write them back to the correct request slot.
    pub fn sources<'a>(
        &self,
        positional: usize,
        keywords: impl IntoIterator<Item = &'a Text<'a>>,
    ) -> Result<Vec<Source>, BindError<'a>> {
        let error = |kind| BindError {
            function: self.name,
            kind,
        };
        let total = self.params.len();
        let mut slots = vec![Source::Default; total];
        for (index, slot) in slots.iter_mut().take(positional).enumerate() {
            *slot = Source::Positional(index);
        }
        for (order, key) in keywords.into_iter().enumerate() {
            match self.params.iter().position(|param| key.as_str() == Some(param.name)) {
                None if self.rest => {}
                None => return Err(error(ErrorKind::UnexpectedKeyword(key))),
                Some(index) if slots[index] != Source::Default => {
                    return Err(error(ErrorKind::MultipleValues {
                        parameter: self.params[index].name,
                    }));
                }
                Some(index) => slots[index] = Source::Keyword(order),
            }
        }
        if positional > total {
            return Err(error(ErrorKind::TooManyPositionals {
                required: self.params.iter().filter(|param| param.default.is_none()).count(),
                total,
                given: positional,
            }));
        }
        let parameters: Vec<_> = self.params.iter().zip(&slots).filter_map(|(param, slot)| {
            (param.default.is_none() && *slot == Source::Default).then_some(param.name)
        }).collect();
        if !parameters.is_empty() {
            return Err(error(ErrorKind::Missing { parameters }));
        }
        Ok(slots)
    }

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

    /// Inspect keywords in wire order, then positional arity, then missing parameters.
    pub fn bind<'a>(
        &self,
        args: Array<'a>,
        kwargs: Fields<'a>,
    ) -> Result<Bound<'a>, BindError<'a>> {
        let keywords: Vec<_> = kwargs.iter().collect();
        let sources = self.sources(args.len(), keywords.iter().map(|(key, _)| *key))?;
        let rest = if self.rest {
            keywords.iter().copied().filter(|(key, _)| {
                !self.params.iter().any(|param| key.as_str() == Some(param.name))
            }).collect()
        } else {
            Vec::new()
        };
        let slots = self.params.iter().zip(sources).map(|(param, source)| match source {
            Source::Positional(index) => Slot::Supplied(args.get(index).expect("bound position")),
            Source::Keyword(index) => Slot::Supplied(keywords[index].1),
            Source::Default => Slot::Default(param.default.expect("bound default")()),
        }).collect();
        Ok(Bound { slots, rest })
    }
}
