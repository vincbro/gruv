//! The `gruv` command.

mod ast;
mod check;
mod code;
mod driver;
mod emit;
mod lexer;
mod parser;
mod query;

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
    /// Check a program and print every error it has, with the code of each. Nothing is built.
    Check {
        /// The .gruv file the program starts in.
        file: PathBuf,
    },
    /// Say what an error code means.
    Explain {
        /// The code, such as E0344.
        code: String,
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
        Command::Check { file } => check(&file),
        Command::Explain { code } => explain(&code),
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

fn check(file: &Path) -> anyhow::Result<ExitCode> {
    let diagnostics = driver::check(file)?;
    let mut stderr = io::stderr().lock();
    for diagnostic in &diagnostics {
        writeln!(stderr, "{}", diagnostic.report()).context("could not write to stderr")?;
    }
    Ok(if diagnostics.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn explain(text: &str) -> anyhow::Result<ExitCode> {
    let code = query::find_code(text).with_context(|| format!("there is no code `{text}`"))?;
    println!("{}: {}", code.as_str(), code.meaning());
    Ok(ExitCode::SUCCESS)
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
