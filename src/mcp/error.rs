//! Why a tool could not answer.

use std::result;

use crate::driver;

/// A tool that cannot answer, and why.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("there is no tool `{0}`")]
    UnknownTool(String),
    #[error("`{0}` is missing")]
    Missing(&'static str),
    #[error("`{0}` has to be {1}")]
    WrongType(&'static str, &'static str),
    #[error("there is no topic `{name}`; the topics are {topics}")]
    UnknownTopic { name: String, topics: String },
    #[error("there is no error code `{0}`; they look like E0344")]
    UnknownCode(String),
    #[error("give `source`, the text of the entry file, or `path`, a file on disk")]
    NothingToCheck,
    #[error("`lines` has to be like `3-9` or `4`: {0}")]
    BadLines(String),
    #[error("give `lines` or `item`, not both")]
    BothLinesAndItem,
    #[error("give `line` (and maybe `column`) or `name`, not both")]
    BothLineAndName,
    #[error("give `line` (and maybe `column`), or `name`")]
    NothingToInspect,
    #[error("give `{0}`, a program as {{source, imports}}, or `{0}_path`, a file on disk")]
    NoSide(&'static str),
    #[error("give `{0}` or `{0}_path`, not both")]
    BothSides(&'static str),
    #[error(transparent)]
    Driver(#[from] driver::Error),
}

pub(crate) type Result<T> = result::Result<T, Error>;
