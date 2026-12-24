//! `gruv mcp`: a Model Context Protocol server for coding agents, and the tools it serves.
//!
//! The tools are `learn`, `search`, `check` and `explain`, and each is also a command. What
//! `learn` teaches is built into the binary from `book.md`.

mod book;
mod error;
mod examples;
mod rpc;
mod search;
mod tools;

use std::io;

pub(crate) use error::{Error, Result};
pub(crate) use tools::{diagnostics_json, explain, learn, search_text};

/// Serves the protocol on standard input and output until the client closes the input.
pub(crate) fn serve() -> io::Result<()> {
    rpc::serve(io::stdin().lock(), io::stdout().lock())
}
