//! An exception of a call with the constructor fields of each row of its chain, and the ancestry the caller reported for it.

use crate::dto::encode_hex;
use crate::tagged::Argument;
use agent_runtime_support::json::wire::Text;

use agent_runtime_support::json::wire::Record;
use recipe_runtime::error::Error as OperationError;
use recipe_runtime::error::ErrorKind;
use recipe_runtime::escalation::Raised;
use recipe_runtime::operation_record::{integer, string};

/// The fields the classes whose constructor needs more than the message are rebuilt from (the ACTUAL ones: nothing is guessed from a message).
#[derive(Clone, Debug)]
pub enum Ctor {
    /// `UnicodeDecodeError(encoding, object, start, end, reason)`.
    Decode {
        encoding: String,
        object: Vec<u8>,
        start: usize,
        end: usize,
        reason: String,
    },
    /// `UnicodeEncodeError(encoding, object, start, end, reason)`.
    Encode {
        encoding: String,
        object: Text<'static>,
        start: usize,
        end: usize,
        reason: String,
    },
    /// `json.decoder.JSONDecodeError(msg, doc, pos)`.
    Json {
        msg: String,
        doc: Text<'static>,
        pos: usize,
    },
    /// `yaml.reader.ReaderError(name, position, character, encoding, reason)`.
    Reader {
        name: Text<'static>,
        position: usize,
        character: u32,
        encoding: String,
        reason: String,
    },
}

/// An exception with the constructor fields of each row of its chain (the top row first).
#[derive(Clone, Debug)]
pub struct Thrown {
    pub raised: Raised,
    pub ctors: Vec<Option<Ctor>>,
    /// The canonical builtin classes in the MRO of an exception the CALLER reported, in MRO order; `None` for one raised here. It classifies
    /// `except` clauses (argparse's, the loader's) and is not part of the result chain.
    pub bases: Option<Vec<ErrorKind>>,
}

pub type Done<T> = Result<T, Box<Thrown>>;

pub(crate) fn from_failure(failure: OperationError) -> Box<Thrown> {
    Thrown::plain(Raised::from(failure))
}

impl Thrown {
    pub(crate) fn code(&self) -> Option<Record> {
        self.raised.code()
    }

    pub fn plain(raised: Raised) -> Box<Thrown> {
        Box::new(Thrown {
            raised,
            ctors: Vec::new(),
            bases: None,
        })
    }

    /// An exception of the builtin module raised here.
    pub fn builtin(class: &str, message: &str) -> Box<Thrown> {
        Thrown::plain(Raised::plain(class, message))
    }

    /// Raised while `context` was being handled: it is the implicit context (`relation: "context"`) unless the exception already has a cause.
    pub fn with_context(mut self: Box<Thrown>, context: &Thrown) -> Box<Thrown> {
        if self.raised.cause.is_none() {
            self.raised.cause = Some(Box::new(context.raised.clone()));
            self.raised.via_context = true;
            self.ctors.resize(1, None);
            self.ctors.extend(context.ctors.iter().cloned());
        }
        self
    }

    /// The chain rows of `raised`, each with its `constructor` (the saved shape, no `kind`) when it has one.
    pub fn chain_record(&self) -> Record {
        let mut chain = self.raised.chain_record();
        if let Record::Array(rows) = &mut chain {
            for (index, row) in rows.iter_mut().enumerate() {
                let Some(Some(ctor)) = self.ctors.get(index) else {
                    continue;
                };
                let Record::Object(_) = row else { continue };
                let mut fields = Record::Object(Vec::new());
                match ctor {
                    Ctor::Decode {
                        encoding,
                        object,
                        start,
                        end,
                        reason,
                    } => {
                        fields.set("encoding", string(encoding));
                        fields.set("object_hex", string(&encode_hex(object)));
                        fields.set("start", integer(*start));
                        fields.set("end", integer(*end));
                        fields.set("reason", string(reason));
                    }
                    Ctor::Encode {
                        encoding,
                        object,
                        start,
                        end,
                        reason,
                    } => {
                        fields.set("encoding", string(encoding));
                        fields.set("object", Record::String(object.clone()));
                        fields.set("start", integer(*start));
                        fields.set("end", integer(*end));
                        fields.set("reason", string(reason));
                    }
                    Ctor::Json { msg, doc, pos } => {
                        fields.set("msg", string(msg));
                        fields.set("doc", Record::String(doc.clone()));
                        fields.set("pos", integer(*pos));
                    }
                    Ctor::Reader {
                        name,
                        position,
                        character,
                        encoding,
                        reason,
                    } => {
                        fields.set("name", Record::String(name.clone()));
                        fields.set("position", integer(*position));
                        fields.set("character", integer(*character));
                        fields.set("encoding", string(encoding));
                        fields.set("reason", string(reason));
                    }
                }
                row.set("constructor", fields);
            }
        }
        chain
    }

    pub fn chain(&self) -> Argument {
        Argument::from(self.chain_record())
    }

    /// Whether a canonical builtin class is among the ancestors: by the reported descriptor, else (raised here) by the builtin class name.
    pub fn is_a(&self, builtin: ErrorKind) -> bool {
        match &self.bases {
            Some(bases) => bases.contains(&builtin),
            None => {
                self.raised.module == "builtins"
                    && self.raised.kind().is_some_and(|kind| {
                        kind == builtin
                            || (builtin == ErrorKind::Import && kind == ErrorKind::ModuleNotFound)
                            || (builtin == ErrorKind::Io && is_os_error(kind))
                    })
            }
        }
    }
}

pub(crate) fn is_os_error(kind: ErrorKind) -> bool {
    recipe_runtime::model_dyn::is_os_error(kind) || kind == ErrorKind::Connection
}

/// The `UnicodeEncodeError` of encoding `object` as UTF-8 (`surrogateescape`): the class and message of the common encoder's failure and
/// its five constructor fields, taken from the failure itself.
pub fn encode_thrown(
    object: &Text<'static>,
    failure: &agent_runtime_support::encoding::EncodeError,
) -> Box<Thrown> {
    Box::new(Thrown {
        raised: Raised::plain("UnicodeEncodeError", &failure.to_string()),
        ctors: vec![Some(Ctor::Encode {
            encoding: "utf-8".to_string(),
            object: object.clone(),
            start: failure.start,
            end: failure.end,
            reason: "surrogates not allowed".to_string(),
        })],
        bases: None,
    })
}

/// The exception of a failed write to a real stream (`BrokenPipeError`, `OSError`, ...).
pub fn write_thrown(error: &std::io::Error) -> Box<Thrown> {
    Thrown::plain(Raised::from(recipe_runtime::stdio::os_failure(error)))
}
