//! `gruv mcp`: a Model Context Protocol server for coding agents, and the tools it serves.
//!
//! The tools are `learn`, `search`, `check`, `explain`, `c`, `signature`, `inspect` and `diff`, and each
//! is also a command. What `learn` teaches is built into the binary from `book.md`.

mod book;
mod c;
mod diff;
mod error;
mod examples;
mod inspect;
mod rpc;
mod search;
mod signature;
mod tools;

use std::io;

pub(crate) use c::json_of as c_json;
pub(crate) use diff::{json_of as diff_json, text_of as diff_text};
pub(crate) use error::{Error, Result};
pub(crate) use inspect::json_of as inspect_json;
pub(crate) use signature::json_of as signature_json;
pub(crate) use tools::{diagnostics_json, explain, learn, search_text};

/// Serves the protocol on standard input and output until the client closes the input.
pub(crate) fn serve() -> io::Result<()> {
    rpc::serve(io::stdin().lock(), io::stdout().lock())
}
