//! The compiler as a library: ask it about source text and get the answer as data.
//!
//! [`check_sources`] takes the text of a program, with no files on disk, and returns every
//! error it has as a [`Diagnostic`]: a stable [`Code`], the message, where it is, and the
//! places that led to it. The command line goes through the same code, so what a tool is
//! told is what a person reads.

use std::{
    fmt::{self, Write},
    path::{Path, PathBuf},
};

use crate::{
    ast::Position,
    check::{
        self, Declarations,
        ir::{self, Lines},
    },
    code::Code,
    driver::{self, Error, Loaded},
    emit::{self, PartKind},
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

pub(crate) fn load_sources(
    entry: Source<'_>,
    imports: &[Source<'_>],
) -> driver::Result<Vec<Loaded>> {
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

/// Which part of a program to get the C of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Selection<'a> {
    /// Everything in the entry file.
    Whole,
    /// The items of the entry file that touch these lines, whole: a line in the middle of a
    /// function gives the function.
    Lines { first: u32, last: u32 },
    /// The function or struct with this name, in any file of the program.
    Item(&'a str),
}

/// One item of a Gruv file, as the C it became.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CPart {
    pub(crate) kind: PartKind,
    /// The name of the function or struct, empty for a `raw` item.
    pub(crate) name: Box<str>,
    /// The Gruv file it came from, such as `main.gruv`.
    pub(crate) gruv_file: Box<str>,
    pub(crate) gruv_lines: Lines,
    /// The generated file it is in, such as `main.c`, or `gruv.h` for a struct.
    pub(crate) c_file: Box<str>,
    pub(crate) c_lines: Lines,
    /// The C text of the lines.
    pub(crate) text: String,
}

/// The C of the parts of a program that were asked for, in the order of their Gruv lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CCode {
    pub(crate) parts: Vec<CPart>,
}

impl CCode {
    /// The C with a `// from file.gruv:LINES` line in front of each part.
    pub(crate) fn render(&self) -> String {
        let mut out = String::new();
        for part in &self.parts {
            let Lines { first, last } = part.gruv_lines;
            let lines = if first == last {
                first.to_string()
            } else {
                format!("{first}-{last}")
            };
            let (file, text) = (&part.gruv_file, &part.text);
            writeln!(out, "// from {file}:{lines}\n{text}")
                .expect("writing to a String cannot fail");
        }
        out
    }
}

/// The C of the part of a program that `selection` names, for a program with no errors, or
/// the errors it has. The program is given as in [`check_sources`].
///
/// Only whole items come out. Prototypes, `#include` lines, the runtime and the `main` that
/// starts the program are not part of any item, and so are not returned.
pub(crate) fn c_for(
    entry: Source<'_>,
    imports: &[Source<'_>],
    selection: &Selection<'_>,
) -> Result<CCode, Vec<Diagnostic>> {
    let entry_file = file_name(entry.name);
    let loaded =
        load_sources(entry, imports).map_err(|error| diagnostics_of(&error, &entry_file))?;
    let analysis = analyze(&loaded)?;
    let (first, rest) = analysis
        .modules
        .split_first()
        .expect("loading always yields the entry module first");
    let emitted = emit::emit(first, rest, analysis.declarations.structs());
    let entry_path = entry_file.display().to_string();
    let mut parts: Vec<_> = emitted
        .parts
        .iter()
        .filter(|part| match selection {
            Selection::Whole => *part.gruv_file == *entry_path,
            Selection::Lines { first, last } => {
                *part.gruv_file == *entry_path
                    && part.gruv_lines.first <= *last
                    && part.gruv_lines.last >= *first
            }
            Selection::Item(name) => part.kind != PartKind::Raw && *part.name == **name,
        })
        .collect();
    let start = Position { line: 1, col: 1 };
    if parts.is_empty() {
        let (code, message) = match selection {
            Selection::Item(name) => (
                Code::NoSuchItem,
                format!("there is no function or struct called `{name}`"),
            ),
            Selection::Lines { first, last } => (
                Code::NothingInLines,
                format!("no function, struct or `raw` item is on lines {first}-{last}"),
            ),
            Selection::Whole => (Code::NothingInLines, "the file has no items".to_owned()),
        };
        return Err(vec![simple(code, &entry_file, start, &message)]);
    }
    parts.sort_by(|left, right| {
        (&left.gruv_file, left.gruv_lines.first).cmp(&(&right.gruv_file, right.gruv_lines.first))
    });
    let parts = parts
        .into_iter()
        .map(|part| {
            let contents = emitted
                .files
                .iter()
                .find(|file| *file.name == *part.c_file)
                .map_or("", |file| &*file.contents);
            let skip = usize::try_from(part.c_lines.first - 1).unwrap_or(usize::MAX);
            let count =
                usize::try_from(part.c_lines.last - part.c_lines.first + 1).unwrap_or(usize::MAX);
            let text: Vec<_> = contents.lines().skip(skip).take(count).collect();
            CPart {
                kind: part.kind,
                name: part.name.clone(),
                gruv_file: part.gruv_file.clone(),
                gruv_lines: part.gruv_lines,
                c_file: part.c_file.clone(),
                c_lines: part.c_lines,
                text: text.join("\n"),
            }
        })
        .collect();
    Ok(CCode { parts })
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

    const TWO_ITEMS: &str = "\
struct P { x: i32 }

proc twice(a: i32) i32 {
    return a * 2;
}

proc main() {
    let p = P { x: 1 };
}";

    fn c_of(selection: Selection<'_>) -> Result<CCode, Vec<Diagnostic>> {
        c_for(
            Source {
                name: "main",
                text: TWO_ITEMS,
            },
            &[],
            &selection,
        )
    }

    fn names(code: &CCode) -> Vec<&str> {
        code.parts.iter().map(|part| &*part.name).collect()
    }

    #[test]
    fn the_c_of_a_function_comes_by_its_lines_and_by_its_name() {
        let by_name = c_of(Selection::Item("twice")).unwrap();
        let [part] = &by_name.parts[..] else {
            panic!("one part, got {by_name:?}");
        };
        assert_eq!(part.gruv_lines, Lines { first: 3, last: 5 });
        assert_eq!(&*part.gruv_file, "main.gruv");
        assert_eq!(&*part.c_file, "main.c");
        assert!(
            part.text.starts_with("static int32_t g_main__twice("),
            "{}",
            part.text
        );
        assert!(
            part.text.ends_with('}'),
            "the whole function: {}",
            part.text
        );
        let by_lines = c_of(Selection::Lines { first: 4, last: 4 }).unwrap();
        assert_eq!(
            by_lines, by_name,
            "a line inside the function gives all of it"
        );
    }

    #[test]
    fn the_c_of_a_struct_is_its_definition() {
        let code = c_of(Selection::Item("P")).unwrap();
        let [part] = &code.parts[..] else {
            panic!("one part, got {code:?}");
        };
        assert_eq!(part.kind, PartKind::Struct);
        assert_eq!(part.gruv_lines, Lines { first: 1, last: 1 });
        assert_eq!(&*part.c_file, "gruv.h");
        assert_eq!(
            part.text,
            "typedef struct gs_main__P {\n    int32_t x;\n} gs_main__P;"
        );
    }

    #[test]
    fn a_range_that_touches_two_items_gives_both_whole() {
        let code = c_of(Selection::Lines { first: 5, last: 7 }).unwrap();
        assert_eq!(
            names(&code),
            ["twice", "main"],
            "in the order of the Gruv lines"
        );
        assert!(
            code.parts[1].text.contains("gs_main__P v0_p"),
            "{}",
            code.parts[1].text
        );
        let rendered = code.render();
        assert!(
            rendered.starts_with("// from main.gruv:3-5\nstatic "),
            "{rendered}"
        );
        assert!(rendered.contains("// from main.gruv:7-9\n"), "{rendered}");
        let whole = c_of(Selection::Whole).unwrap();
        assert_eq!(
            names(&whole),
            ["P", "twice", "main"],
            "the struct is in the header"
        );
    }

    #[test]
    fn c_is_only_for_a_program_without_errors() {
        let broken = Source {
            name: "main",
            text: "proc main() { let x: i32 = true; }",
        };
        let errors = c_for(broken, &[], &Selection::Whole).unwrap_err();
        assert_eq!(errors[0].code, Code::Mismatch);
    }

    #[test]
    fn asking_for_nothing_is_an_error_with_a_code() {
        let missing = c_of(Selection::Item("nope")).unwrap_err();
        assert_eq!(missing[0].code, Code::NoSuchItem);
        let blank = c_of(Selection::Lines { first: 2, last: 2 }).unwrap_err();
        assert_eq!(blank[0].code, Code::NothingInLines);
    }

    #[test]
    fn codes_are_found_by_their_text() {
        assert_eq!(find_code("E0344"), Some(Code::UseAfterMove));
        assert_eq!(find_code("e0344"), Some(Code::UseAfterMove));
        assert_eq!(find_code("E9999"), None);
    }
}
