//! Bind positional and keyword arguments from a validated JSON request.

use super::wire::{Array, Fields, Text, Value};
use serde_json::Value as Json;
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

impl Signature {
    /// Inspect keywords in wire order, then positional arity, then missing parameters.
    pub fn bind<'a>(
        &self,
        args: Array<'a>,
        kwargs: Fields<'a>,
    ) -> Result<Bound<'a>, BindError<'a>> {
        let error = |kind| BindError {
            function: self.name,
            kind,
        };
        let total = self.params.len();
        let mut supplied = vec![None; total];
        for (slot, value) in supplied.iter_mut().zip(args.iter()) {
            *slot = Some(value);
        }
        let mut rest = Vec::new();
        for (key, value) in kwargs.iter() {
            match self
                .params
                .iter()
                .position(|param| key.as_str() == Some(param.name))
            {
                None if self.rest => rest.push((key, value)),
                None => return Err(error(ErrorKind::UnexpectedKeyword(key))),
                Some(index) if supplied[index].is_some() => {
                    return Err(error(ErrorKind::MultipleValues {
                        parameter: self.params[index].name,
                    }));
                }
                Some(index) => supplied[index] = Some(value),
            }
        }
        if args.len() > total {
            return Err(error(ErrorKind::TooManyPositionals {
                required: self
                    .params
                    .iter()
                    .filter(|param| param.default.is_none())
                    .count(),
                total,
                given: args.len(),
            }));
        }
        let parameters: Vec<_> = self
            .params
            .iter()
            .zip(&supplied)
            .filter_map(|(param, value)| {
                (param.default.is_none() && value.is_none()).then_some(param.name)
            })
            .collect();
        if !parameters.is_empty() {
            return Err(error(ErrorKind::Missing { parameters }));
        }
        let slots = self
            .params
            .iter()
            .zip(supplied)
            .map(|(param, value)| match value {
                Some(value) => Slot::Supplied(value),
                None => Slot::Default(param
                    .default
                    .expect("missing required parameters were rejected")(
                )),
            })
            .collect();
        Ok(Bound { slots, rest })
    }
}
