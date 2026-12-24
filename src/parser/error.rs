use std::result;

use crate::{ast::Position, code::Code};

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("{position}: expected {expected}, found {found}")]
    Expected {
        position: Position,
        expected: String,
        found: String,
    },
    #[error("{0}: the left side of an assignment must be a variable or a field")]
    NotAPlace(Position),
    #[error("{0}: code is nested too deeply")]
    TooDeep(Position),
    #[error("{0}: a raw function has no `proc`, write `raw name(..) {{ .. }}`")]
    RawProc(Position),
}

pub(crate) type Result<T> = result::Result<T, Error>;

impl Error {
    /// The stable code of this kind of error.
    pub(crate) const fn code(&self) -> Code {
        match self {
            Self::Expected { .. } => Code::Expected,
            Self::NotAPlace(_) => Code::AssignNotAPlace,
            Self::TooDeep(_) => Code::TooDeep,
            Self::RawProc(_) => Code::RawProc,
        }
    }

    /// Where the error is found: the line and column in its file.
    pub(crate) const fn position(&self) -> Position {
        match self {
            Self::Expected { position, .. }
            | Self::NotAPlace(position)
            | Self::TooDeep(position)
            | Self::RawProc(position) => *position,
        }
    }
}
