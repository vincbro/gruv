//! `gruv lsp`: a Language Server Protocol server for editors, on standard input and output.
//!
//! It publishes the errors of the open files, and answers hover and go to definition for
//! procs, structs, modules, parameters and variables. The errors are those of `gruv check`,
//! from the same queries as `gruv mcp`. Names are read from the parse trees, and the server
//! keeps the last trees that parsed, so a file with a syntax error still has them.

mod error;
mod frame;
mod index;
mod server;
mod text;
mod uri;

use std::io::{self, BufReader};

pub(crate) use error::{Error, Result};

/// Serves the protocol until the client sends `exit` or closes the input. Returns whether
/// the client shut the server down first, which is how it should end.
pub(crate) fn serve() -> Result<bool> {
    let mut input = BufReader::new(io::stdin().lock());
    server::Server::default().serve(&mut input, &mut io::stdout().lock())
}
