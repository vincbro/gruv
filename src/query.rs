//! The compiler as a library: ask it about source text and get the answer as data.
//!
//! [`check_sources`] takes the text of a program, with no files on disk, and returns every
//! error it has as a [`Diagnostic`]: a stable [`Code`], the message, where it is, and the
//! places that led to it. The command line goes through the same code, so what a tool is
//! told is what a person reads.

use std::{
    fmt,
    path::{Path, PathBuf},
};

use crate::{
    ast::Position,
    check::{self, Declarations, ir},
    code::Code,
    driver::{self, Error, Loaded},
};

/// A place in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Location {
    pub(crate) file: Box<str>,
    pub(crate) position: Position,
}

/// A place that led to an error, and what happened there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) location: Location,
    pub(crate) note: &'static str,
}

/// One error, as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Diagnostic {
    pub(crate) code: Code,
    /// What is wrong, as a person reads it: the text after the place.
    pub(crate) message: String,
    /// Where the error is found.
    pub(crate) location: Location,
    /// The places that led to it, in the order they happened and before `location`. A use of
    /// a moved variable has the place it was moved. Empty where the checker records nothing.
    pub(crate) chain: Vec<Link>,
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.file, self.position)
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.location, self.message)
    }
}

impl Diagnostic {
    /// The error with its code, and a line for each place in the chain.
    pub(crate) fn report(&self) -> String {
        let mut lines = vec![format!("error[{}]: {self}", self.code.as_str())];
        let notes = self
            .chain
            .iter()
            .map(|link| format!("  {}: {}", link.location, link.note));
        lines.extend(notes);
        lines.join("\n")
    }
}

/// The text of one Gruv file, and the module it is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Source<'a> {
    /// The module name, which is the file name without `.gruv`.
    pub(crate) name: &'a str,
    pub(crate) text: &'a str,
}

/// A program that has no errors.
#[derive(Debug)]
pub(crate) struct Analysis {
    /// The checked modules, the entry first.
    pub(crate) modules: Vec<ir::Module>,
    pub(crate) declarations: Declarations,
}

/// Checks a program given as text: the `entry` file, and the files it imports, directly or
/// not, in `imports`. Returns every error, which is none for a program that is fine.
///
/// A file that cannot be parsed, or an import that is missing, is one error and stops
/// there. Once every file parses and the declarations are right, each proc is checked,
/// in each file, and each proc that has an error adds one.
pub(crate) fn check_sources(entry: Source<'_>, imports: &[Source<'_>]) -> Vec<Diagnostic> {
    match load_sources(entry, imports).map(|loaded| analyze(&loaded)) {
        Ok(Ok(_)) => Vec::new(),
        Ok(Err(diagnostics)) => diagnostics,
        Err(error) => diagnostics_of(&error, &file_name(entry.name)),
    }
}

fn file_name(name: &str) -> PathBuf {
    PathBuf::from(format!("{name}.gruv"))
}

fn load_sources(entry: Source<'_>, imports: &[Source<'_>]) -> driver::Result<Vec<Loaded>> {
    driver::check_module_name(entry.name)?;
    let first = driver::parse_file(entry.name, &file_name(entry.name), entry.text)?;
    driver::load_imports(first, |importer, import| {
        driver::check_import_name(importer, import)?;
        let Some(source) = imports.iter().find(|source| *source.name == *import.name) else {
            let error = Error::ModuleNotFound(import.position, import.name.clone());
            return Err(driver::at(&importer.path, error));
        };
        driver::parse_file(source.name, &file_name(source.name), source.text)
    })
}

/// Checks the parsed files of a program, the entry first.
pub(crate) fn analyze(loaded: &[Loaded]) -> Result<Analysis, Vec<Diagnostic>> {
    let entry = loaded
        .first()
        .expect("a program has at least its entry file");
    let files: Vec<_> = loaded
        .iter()
        .map(|file| (&*file.name, &file.module))
        .collect();
    let declarations = check::declare(&files).map_err(|error| {
        let (path, error) = match error {
            check::Error::InFile(index, error) => (&loaded[index].path, *error),
            other => (&entry.path, other),
        };
        vec![from_check(path, &error)]
    })?;
    declarations
        .check_entry(&entry.name)
        .map_err(|error| vec![from_check(&entry.path, &error)])?;
    let mut modules = Vec::with_capacity(loaded.len());
    let mut diagnostics = Vec::new();
    for file in loaded {
        match check::procs(&file.name, &file.module, &declarations) {
            Ok(procs) => modules.push(module(file, procs)),
            Err(errors) => {
                diagnostics.extend(errors.iter().map(|error| from_check(&file.path, error)));
            }
        }
    }
    if diagnostics.is_empty() {
        Ok(Analysis {
            modules,
            declarations,
        })
    } else {
        Err(diagnostics)
    }
}

fn module(file: &Loaded, procs: Box<[ir::Proc]>) -> ir::Module {
    ir::Module {
        name: file.name.clone(),
        path: file.path.display().to_string().into(),
        imports: file
            .module
            .imports
            .iter()
            .map(|import| import.name.clone())
            .collect(),
        raws: file.module.raws.clone(),
        procs,
    }
}

/// The code with this text, such as `E0344`, if there is one.
pub(crate) fn find_code(text: &str) -> Option<Code> {
    Code::ALL
        .iter()
        .copied()
        .find(|code| code.as_str().eq_ignore_ascii_case(text))
}

/// What is after the place in an error's message, which starts with it.
fn without_position(message: &str, position: Position) -> String {
    let prefix = format!("{position}: ");
    message.strip_prefix(&prefix).unwrap_or(message).to_owned()
}

fn here(path: &Path, position: Position) -> Location {
    Location {
        file: path.display().to_string().into(),
        position,
    }
}

fn from_check(path: &Path, error: &check::Error) -> Diagnostic {
    let position = error.position();
    Diagnostic {
        code: error.code(),
        message: without_position(&error.to_string(), position),
        location: here(path, position),
        chain: error
            .chain()
            .into_iter()
            .map(|related| Link {
                location: here(path, related.position),
                note: related.note,
            })
            .collect(),
    }
}

/// A single error of the lexer, the parser or loading, with no chain.
fn simple(code: Code, path: &Path, position: Position, message: &str) -> Diagnostic {
    Diagnostic {
        code,
        message: without_position(message, position),
        location: here(path, position),
        chain: Vec::new(),
    }
}

/// The errors in `error`, which is in the file `path` unless it says otherwise.
fn diagnostics_of(error: &Error, path: &Path) -> Vec<Diagnostic> {
    let start = Position { line: 1, col: 1 };
    let message = error.to_string();
    let one = |code, position| vec![simple(code, path, position, &message)];
    match error {
        Error::At { path, error } => diagnostics_of(error, path),
        Error::Diagnostics(diagnostics) => diagnostics.clone(),
        Error::Lex(error) => one(error.code(), error.position()),
        Error::Parse(error) => one(error.code(), error.position()),
        Error::Check(error) => vec![from_check(path, error)],
        Error::ImportName(position, _) => one(Code::ImportName, *position),
        Error::ModuleNotFound(position, _) => one(Code::ModuleNotFound, *position),
        Error::ModuleName(_) => one(Code::ModuleName, start),
        Error::Read(..) => one(Code::Read, start),
        Error::Write(..) => one(Code::Write, start),
        Error::CompilerMissing(..) => one(Code::CompilerMissing, start),
        Error::CompilerFailed(_) => one(Code::CompilerFailed, start),
        Error::Run(..) => one(Code::Run, start),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_one(text: &str) -> Vec<Diagnostic> {
        check_sources(Source { name: "main", text }, &[])
    }

    #[test]
    fn two_broken_procs_give_two_errors_with_codes() {
        let diagnostics = check_one(
            "proc first() { let x = nothing; }
             proc second() { let y: i32 = true; }
             proc main() { }",
        );
        let codes: Vec<_> = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect();
        assert_eq!(codes, ["E0307", "E0312"], "one error per broken proc");
        assert_eq!(
            diagnostics[0].message, "unknown variable `nothing`",
            "the message has no place in front of it"
        );
        assert_eq!(&*diagnostics[0].location.file, "main.gruv");
        assert_eq!(
            diagnostics[0].location.position,
            Position { line: 1, col: 24 }
        );
        assert_eq!(diagnostics[1].location.position.line, 2);
    }

    #[test]
    fn a_program_without_errors_gives_none() {
        assert!(check_one("proc main() { }").is_empty(), "nothing to report");
    }

    #[test]
    fn a_use_after_move_says_where_the_move_was() {
        let diagnostics = check_one(
            "struct P { x: @i32 }
             proc eat(p: @P) { }
             proc main() {
                 let p = P { x: 1 };
                 eat(@p);
                 eat(@p);
             }",
        );
        let [only] = &diagnostics[..] else {
            panic!("one error, got {diagnostics:?}");
        };
        assert_eq!(only.code, Code::UseAfterMove);
        assert_eq!(only.location.position.line, 6, "the second use");
        let [moved] = &only.chain[..] else {
            panic!("one link, got {:?}", only.chain);
        };
        assert_eq!(moved.location.position.line, 5, "the first move");
        assert_eq!(moved.note, "moved here");
        assert_eq!(moved.location.file, only.location.file, "the same file");
    }

    #[test]
    fn a_move_in_a_loop_says_where_the_move_was() {
        let diagnostics = check_one(
            "struct P { x: @i32 }
             proc eat(p: @P) { }
             proc main() {
                 let p = P { x: 1 };
                 while true {
                     eat(@p);
                 }
             }",
        );
        let [only] = &diagnostics[..] else {
            panic!("one error, got {diagnostics:?}");
        };
        assert_eq!(only.code, Code::MovedInLoop);
        assert_eq!(only.chain[0].location.position.line, 6);
    }

    #[test]
    fn a_move_on_one_branch_says_where_the_move_was() {
        let diagnostics = check_one(
            "struct P { x: @i32 }
             proc eat(p: @P) { }
             proc main() {
                 let p = P { x: 1 };
                 if true { eat(@p); }
                 eat(@p);
             }",
        );
        let [only] = &diagnostics[..] else {
            panic!("one error, got {diagnostics:?}");
        };
        assert_eq!(only.code, Code::UseAfterMove);
        assert_eq!(only.chain[0].location.position.line, 5, "inside the branch");
    }

    #[test]
    fn errors_in_an_imported_file_name_that_file() {
        let diagnostics = check_sources(
            Source {
                name: "main",
                text: "import util; proc main() { util::f(); }",
            },
            &[Source {
                name: "util",
                text: "pub proc f() { let x: i32 = true; }",
            }],
        );
        let [only] = &diagnostics[..] else {
            panic!("one error, got {diagnostics:?}");
        };
        assert_eq!(&*only.location.file, "util.gruv");
    }

    #[test]
    fn a_syntax_error_has_a_code() {
        let diagnostics = check_one("proc main( { }");
        assert_eq!(diagnostics.len(), 1, "parsing stops at the first error");
        assert_eq!(diagnostics[0].code, Code::Expected);
    }

    #[test]
    fn a_missing_import_has_a_code() {
        let diagnostics = check_one("import nowhere; proc main() { }");
        assert_eq!(diagnostics[0].code, Code::ModuleNotFound);
    }

    #[test]
    fn codes_are_found_by_their_text() {
        assert_eq!(find_code("E0344"), Some(Code::UseAfterMove));
        assert_eq!(find_code("e0344"), Some(Code::UseAfterMove));
        assert_eq!(find_code("E9999"), None);
    }
}
