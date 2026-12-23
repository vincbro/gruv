use std::result;

use crate::ast::Position;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("{0}: the C text of this `raw` block never ends, its `}}` is missing")]
    UnterminatedCBlock(Position),
    #[error("{0}: this string never ends, its closing `\"` is missing on the same line")]
    UnterminatedString(Position),
    #[error("{0}: unknown escape, a string has `\\n`, `\\t`, `\\r`, `\\0`, `\\\\` and `\\\"`")]
    BadEscape(Position),
    #[error("{0}: unexpected character {1:?}")]
    UnexpectedCharacter(Position, char),
    #[error("{0}: integer literal does not fit in 64 bits")]
    IntegerTooLarge(Position),
    #[error("{0}: invalid float literal")]
    InvalidFloat(Position),
}

pub(crate) type Result<T> = result::Result<T, Error>;
