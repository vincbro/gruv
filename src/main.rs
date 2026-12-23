//! The `gruv` command.

mod ast;
mod check;
mod driver;
mod emit;
mod lexer;
mod parser;

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::Context;
use clap::{Parser, Subcommand};

/// The Gruv compiler.
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Compile a program and run it.
    Run {
        /// The .gruv file the program starts in.
        file: PathBuf,
    },
    /// Compile a program into build/NAME/, with the generated C next to the executable.
    Build {
        /// The .gruv file the program starts in.
        file: PathBuf,
        /// Print the generated C instead of building.
        #[arg(long)]
        emit_c: bool,
    },
}

fn main() -> anyhow::Result<ExitCode> {
    match Cli::parse().command {
        Command::Run { file } => run(&file),
        Command::Build { file, emit_c: true } => emit_c(&file),
        Command::Build {
            file,
            emit_c: false,
        } => build(&file),
    }
}

fn run(file: &Path) -> anyhow::Result<ExitCode> {
    let status = driver::run(file)?;
    let code = status
        .code()
        .context("the program was stopped by a signal")?;
    Ok(u8::try_from(code).map_or(ExitCode::FAILURE, ExitCode::from))
}

fn build(file: &Path) -> anyhow::Result<ExitCode> {
    let name = file.file_stem().context("the path has no file name")?;
    driver::build(file, &Path::new("build").join(name))?;
    Ok(ExitCode::SUCCESS)
}

fn emit_c(file: &Path) -> anyhow::Result<ExitCode> {
    let mut code = String::new();
    for generated in driver::to_c(file)? {
        code.extend(["// ==== ", &generated.name, "\n", &generated.contents, "\n"]);
    }
    io::stdout()
        .write_all(code.as_bytes())
        .context("could not write to stdout")?;
    Ok(ExitCode::SUCCESS)
}
