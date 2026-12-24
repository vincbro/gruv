//! The `gruv` command.

mod ast;
mod check;
mod code;
mod driver;
mod emit;
mod lexer;
mod lsp;
mod mcp;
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
        /// Print the errors as JSON on stdout, as the `check` tool of `gruv mcp` does.
        #[arg(long)]
        json: bool,
    },
    /// Say what an error code means, with a program that gives it and the same program fixed.
    Explain {
        /// The code, such as E0344.
        code: String,
    },
    /// Teach how to write Gruv: a short primer, or one topic of the book.
    Learn {
        /// A topic name or number. Leave it out for the primer and the list of topics.
        topic: Option<String>,
    },
    /// Search the book and the error codes.
    Search {
        /// The words to look for.
        #[arg(required = true)]
        query: Vec<String>,
    },
    /// Serve the tools to a coding agent over the Model Context Protocol, on stdin and stdout.
    Mcp,
    /// Serve editors over the Language Server Protocol, on stdin and stdout: errors, hover and
    /// go to definition.
    Lsp,
    /// Print the C generated for the whole file, some lines of it or one function or struct,
    /// with a `// from file.gruv:LINES` line before each part. Nothing is built.
    #[command(name = "c")]
    ShowC {
        /// The .gruv file the program starts in.
        file: PathBuf,
        /// The items on these lines, such as `3-9` or `4`: an item that is touched at all comes
        /// out whole.
        #[arg(long, value_name = "A-B", value_parser = query::parse_lines, conflicts_with = "item")]
        lines: Option<(u32, u32)>,
        /// The function or struct with this name.
        #[arg(long)]
        item: Option<String>,
        /// Print JSON on stdout, as the `c` tool of `gruv mcp` does, with the line ranges of
        /// each part.
        #[arg(long)]
        json: bool,
    },
    /// Print how the procs of a file take and return their values, and what its structs
    /// hold, as JSON: what the `signature` tool of `gruv mcp` returns.
    Signature {
        /// The .gruv file the program starts in.
        file: PathBuf,
        /// One proc or struct, as `name` or `module::name`. Leave it out for all of the file.
        name: Option<String>,
    },
    /// Print what the compiler knows at a line of a file, or about a variable, proc or struct,
    /// as JSON: what the `inspect` tool of `gruv mcp` returns.
    Inspect {
        /// The .gruv file the program starts in.
        file: PathBuf,
        /// A line of the file, and a column on it if you want: `12` or `12:5`.
        #[arg(value_parser = parse_position, required_unless_present = "name", conflicts_with = "name")]
        position: Option<(u32, Option<u32>)>,
        /// A variable, proc or struct, as `name` or `module::name`, instead of a line.
        #[arg(long)]
        name: Option<String>,
    },
    /// Say what a change did to the guarantees of a program: new `raw` and `.copy()`, a `func`
    /// that became a `proc`, a freeze that is gone, a parameter that now moves or borrows
    /// mutably. Prints nothing but "no changes" for code that only changed in layout.
    Diff {
        /// The .gruv file the old program starts in.
        old: PathBuf,
        /// The .gruv file the new program starts in.
        new: PathBuf,
        /// Print the changes as JSON on stdout, as the `diff` tool of `gruv mcp` does.
        #[arg(long)]
        json: bool,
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
        Command::Check { file, json } => check(&file, json),
        Command::Explain { code } => explain(&code),
        Command::Learn { topic } => learn(topic.as_deref()),
        Command::Search { query } => Ok(search(&query.join(" "))),
        Command::Mcp => serve(),
        Command::Lsp => serve_editor(),
        Command::ShowC {
            file,
            lines,
            item,
            json,
        } => {
            let selection = match (lines, &item) {
                (Some((first, last)), _) => query::Selection::Lines { first, last },
                (None, Some(name)) => query::Selection::Item(name),
                (None, None) => query::Selection::Whole,
            };
            show_c(&file, &selection, json)
        }
        Command::Signature { file, name } => signature(&file, name.as_deref()),
        Command::Inspect {
            file,
            position,
            name,
        } => {
            let target = match (&name, position) {
                (Some(name), _) => query::Target::Name(name),
                (None, Some((line, column))) => query::Target::Line { line, column },
                (None, None) => unreachable!("clap requires a position or a name"),
            };
            inspect(&file, target)
        }
        Command::Diff { old, new, json } => diff(&old, &new, json),
        Command::Build { file, emit_c: true } => emit_c(&file),
        Command::Build {
            file,
            emit_c: false,
        } => build(&file),
    }
}

/// Prints the errors of a program that did not check once each, as `gruv check` does, and
/// fails. Any other failure is returned for `main` to print.
fn report_errors<T>(result: driver::Result<T>) -> anyhow::Result<Result<T, ExitCode>> {
    match result {
        Ok(done) => Ok(Ok(done)),
        Err(driver::Error::Diagnostics(errors)) => finish(None, &errors, false).map(Err),
        Err(other) => Err(other.into()),
    }
}

fn run(file: &Path) -> anyhow::Result<ExitCode> {
    let status = match report_errors(driver::run(file))? {
        Ok(status) => status,
        Err(failed) => return Ok(failed),
    };
    let code = status
        .code()
        .context("the program was stopped by a signal")?;
    Ok(u8::try_from(code).map_or(ExitCode::FAILURE, ExitCode::from))
}

fn check(file: &Path, json: bool) -> anyhow::Result<ExitCode> {
    let diagnostics = driver::check(file)?;
    if json {
        println!("{}", mcp::diagnostics_json(&diagnostics));
        return Ok(exit_code(diagnostics.is_empty()));
    }
    if diagnostics.is_empty() {
        println!("ok: no errors in {}", file.display());
        return Ok(ExitCode::SUCCESS);
    }
    finish(None, &diagnostics, false)
}

const fn exit_code(success: bool) -> ExitCode {
    if success {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn show_c(file: &Path, selection: &query::Selection<'_>, json: bool) -> anyhow::Result<ExitCode> {
    let answer = driver::c_for(file, selection)?;
    let ok = answer.is_ok();
    match (answer, json) {
        (answer, true) => finish(Some(mcp::c_json(&answer) + "\n"), &[], ok),
        (Ok(code), false) => finish(Some(code.render()), &[], ok),
        (Err(errors), false) => finish(None, &errors, ok),
    }
}

fn signature(file: &Path, name: Option<&str>) -> anyhow::Result<ExitCode> {
    match driver::signatures(file, name)? {
        Ok(found) => finish(Some(mcp::signature_json(&Ok(found)) + "\n"), &[], true),
        Err(errors) => finish(None, &errors, false),
    }
}

fn diff(old: &Path, new: &Path, json: bool) -> anyhow::Result<ExitCode> {
    let answer = driver::diff(old, new)?;
    let ok = answer.is_ok();
    match (answer, json) {
        (answer, true) => finish(Some(mcp::diff_json(&answer) + "\n"), &[], ok),
        (Ok(changes), false) => finish(Some(mcp::diff_text(&changes)), &[], ok),
        (Err(errors), false) => finish(None, &errors, ok),
    }
}

/// `LINE` or `LINE:COLUMN`, both from 1.
fn parse_position(text: &str) -> Result<(u32, Option<u32>), String> {
    let number = |digits: &str| {
        digits
            .parse::<u32>()
            .ok()
            .filter(|number| *number > 0)
            .ok_or_else(|| format!("`{digits}` is not a line or column number from 1"))
    };
    match text.split_once(':') {
        Some((line, column)) => Ok((number(line)?, Some(number(column)?))),
        None => Ok((number(text)?, None)),
    }
}

fn inspect(file: &Path, target: query::Target<'_>) -> anyhow::Result<ExitCode> {
    match driver::inspect(file, target)? {
        Ok(found) => finish(Some(mcp::inspect_json(&Ok(found)) + "\n"), &[], true),
        Err(errors) => finish(None, &errors, false),
    }
}

/// Prints `printed` on stdout and the errors on stderr, and succeeds if `ok`.
fn finish(
    printed: Option<String>,
    errors: &[query::Diagnostic],
    ok: bool,
) -> anyhow::Result<ExitCode> {
    if let Some(text) = printed {
        io::stdout()
            .write_all(text.as_bytes())
            .context("could not write to stdout")?;
    }
    let mut stderr = io::stderr().lock();
    for diagnostic in errors {
        writeln!(stderr, "{}", diagnostic.report()).context("could not write to stderr")?;
    }
    Ok(exit_code(ok))
}

fn explain(text: &str) -> anyhow::Result<ExitCode> {
    print!("{}", mcp::explain(text)?);
    Ok(ExitCode::SUCCESS)
}

fn learn(topic: Option<&str>) -> anyhow::Result<ExitCode> {
    println!("{}", mcp::learn(topic)?);
    Ok(ExitCode::SUCCESS)
}

fn search(query: &str) -> ExitCode {
    println!("{}", mcp::search_text(query));
    ExitCode::SUCCESS
}

fn serve() -> anyhow::Result<ExitCode> {
    mcp::serve().context("the connection to the client failed")?;
    Ok(ExitCode::SUCCESS)
}

fn serve_editor() -> anyhow::Result<ExitCode> {
    let clean = lsp::serve().context("the connection to the editor failed")?;
    Ok(exit_code(clean))
}

fn build(file: &Path) -> anyhow::Result<ExitCode> {
    let name = file.file_stem().context("the path has no file name")?;
    match report_errors(driver::build(file, &Path::new("build").join(name)))? {
        Ok(_) => Ok(ExitCode::SUCCESS),
        Err(failed) => Ok(failed),
    }
}

fn emit_c(file: &Path) -> anyhow::Result<ExitCode> {
    let mut code = String::new();
    let files = match report_errors(driver::to_c(file))? {
        Ok(files) => files,
        Err(failed) => return Ok(failed),
    };
    for generated in files {
        code.extend(["// ==== ", &generated.name, "\n", &generated.contents, "\n"]);
    }
    io::stdout()
        .write_all(code.as_bytes())
        .context("could not write to stdout")?;
    Ok(ExitCode::SUCCESS)
}
