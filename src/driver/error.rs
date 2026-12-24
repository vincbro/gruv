use std::{io, path::PathBuf, result};

use crate::{ast::Position, check, lexer, parser, query::Diagnostic};

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error(
        "`{0}` can't be used as a file name: use lowercase letters, digits and single \
         underscores, start with a letter, don't end with `_`, and don't call it `gruv`"
    )]
    ModuleName(Box<str>),
    #[error(
        "{0}: `{1}` can't be used as a module name: use lowercase letters, digits and single \
         underscores, start with a letter, don't end with `_`, and don't call it `gruv`"
    )]
    ImportName(Position, Box<str>),
    #[error("{0}: there is no file called `{1}.gruv` next to the main file")]
    ModuleNotFound(Position, Box<str>),
    #[error("could not read {}", .0.display())]
    Read(PathBuf, #[source] io::Error),
    #[error("could not write {}", .0.display())]
    Write(PathBuf, #[source] io::Error),
    #[error(transparent)]
    Lex(#[from] lexer::Error),
    #[error(transparent)]
    Parse(#[from] parser::Error),
    #[error(transparent)]
    Check(#[from] check::Error),
    /// Every error found when checking, one per line.
    #[error("{}", lines(.0))]
    Diagnostics(Vec<Diagnostic>),
    // not a `source`: the message already includes it, and would be printed twice
    #[error("{}:{error}", .path.display())]
    At { path: PathBuf, error: Box<Self> },
    #[error("could not start the C compiler `{0}`")]
    CompilerMissing(String, #[source] io::Error),
    #[error(
        "the C compiler rejected the generated code. If the error is inside the C text of a `raw` item it points at the `.gruv` file and is yours, and anywhere else it is a bug in gruv:\n{0}"
    )]
    CompilerFailed(String),
    #[error("could not run {}", .0.display())]
    Run(PathBuf, #[source] io::Error),
}

fn lines(diagnostics: &[Diagnostic]) -> String {
    let lines: Vec<String> = diagnostics.iter().map(ToString::to_string).collect();
    lines.join("\n")
}

pub(crate) type Result<T> = result::Result<T, Error>;
