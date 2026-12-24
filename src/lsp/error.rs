//! Why the server stopped.

use std::{io, result};

/// A connection that cannot go on.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("the connection failed: {0}")]
    Io(#[from] io::Error),
    #[error("a message has no `Content-Length` header")]
    NoLength,
    #[error("a message is {0} bytes, which is more than the server reads")]
    TooLong(usize),
}

pub(crate) type Result<T> = result::Result<T, Error>;
