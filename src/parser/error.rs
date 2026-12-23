use std::result;

use crate::ast::Position;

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
}

pub(crate) type Result<T> = result::Result<T, Error>;
