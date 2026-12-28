//! The compiler as a library: ask it about source text and get the answer as data.
//!
//! [`check_sources`] takes the text of a program, with no files on disk, and returns every
//! error it has as a [`Diagnostic`]: a stable [`Code`], the message, where it is, and the
//! places that led to it. The command line goes through the same code, so what a tool is
//! told is what a person reads.

mod diff;
mod inspect;

use std::{
    fmt::{self, Write},
    path::{Path, PathBuf},
};

pub(crate) use diff::{Change, diff};
pub(crate) use inspect::{Due, Inspection, Moved, ProcFact, Target, VariableFact, inspect};

use crate::{
    ast::{Position, Visibility},
    check::{
        self, Declarations,
        ir::{self, Lines, Mode},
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
    /// What the checker knew in each proc, for each module of `modules`, if it was asked to
    /// record it; otherwise empty.
    pub(crate) facts: Vec<Vec<check::ProcFacts>>,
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
    analyze_recording(loaded, false)
}

/// Checks the parsed files as [`analyze`] does, and keeps what the checker knew at each
/// statement when `record` is set.
fn analyze_recording(loaded: &[Loaded], record: bool) -> Result<Analysis, Vec<Diagnostic>> {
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
    let mut checked = Vec::with_capacity(loaded.len());
    let mut diagnostics = Vec::new();
    let mut facts = Vec::new();
    for file in loaded {
        let (found, recorded) = if record {
            check::procs_with_facts(&file.name, &file.module, &declarations)
        } else {
            (
                check::procs(&file.name, &file.module, &declarations),
                Vec::new(),
            )
        };
        facts.push(recorded);
        match found {
            Ok(procs) => checked.push(Some(procs.into_vec())),
            Err(errors) => {
                diagnostics.extend(errors.iter().map(|error| from_check(&file.path, error)));
                checked.push(None);
            }
        }
    }
    let instances = check::instances(&declarations).unwrap_or_else(|errors| {
        for (name, error) in &errors {
            let path = loaded
                .iter()
                .find(|file| file.name == *name)
                .map_or(&entry.path, |file| &file.path);
            diagnostics.push(from_check(path, error));
        }
        Vec::new()
    });
    for (name, proc) in instances {
        let home = loaded.iter().position(|file| file.name == name);
        if let Some(procs) = home.and_then(|index| checked[index].as_mut()) {
            procs.push(proc);
        }
    }
    if diagnostics.is_empty() {
        let modules = loaded
            .iter()
            .zip(checked)
            .filter_map(|(file, procs)| Some(module(file, procs?.into())))
            .collect();
        Ok(Analysis {
            modules,
            declarations,
            facts,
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

/// Whether the item called `part` in the C is the one `asked` for: an instance of a generic
/// item, `first<i32>`, is asked for as `first`.
fn names_item(part: &str, asked: &str) -> bool {
    part == asked
        || part
            .strip_prefix(asked)
            .is_some_and(|rest| rest.starts_with('<'))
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
    let types = analysis.declarations.types();
    let emitted = emit::emit(first, rest, types.view());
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
            Selection::Item(name) => part.kind != PartKind::Raw && names_item(&part.name, name),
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

/// How a proc takes one of its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParamSignature {
    pub(crate) name: Box<str>,
    /// The type as it is written, such as `Point` or `c::char`.
    pub(crate) ty: Box<str>,
    pub(crate) mode: Mode,
}

/// A proc as a caller sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProcSignature {
    pub(crate) module: Box<str>,
    pub(crate) name: Box<str>,
    pub(crate) visibility: Visibility,
    /// Whether it is a `raw` function, whose body is C that the compiler does not check.
    pub(crate) raw: bool,
    /// The names of its type parameters, if it is generic.
    pub(crate) generics: Box<[Box<str>]>,
    /// The struct it is a method of: the struct of its own file that its first parameter is.
    pub(crate) method_of: Option<Box<str>>,
    pub(crate) params: Box<[ParamSignature]>,
    pub(crate) returns: Option<Box<str>>,
    pub(crate) file: Box<str>,
    pub(crate) lines: Lines,
}

/// A field of a struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FieldSignature {
    pub(crate) name: Box<str>,
    pub(crate) ty: Box<str>,
    /// Whether the field was declared `@mut`, so it can be written to.
    pub(crate) mutable: bool,
}

/// A struct as a caller sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StructSignature {
    pub(crate) module: Box<str>,
    pub(crate) name: Box<str>,
    /// The names of its type parameters, if it is generic.
    pub(crate) generics: Box<[Box<str>]>,
    pub(crate) visibility: Visibility,
    /// Whether it is `open`, so other files can build it and read its fields.
    pub(crate) open: bool,
    /// Whether it `has Copy`.
    pub(crate) copy: bool,
    pub(crate) fields: Box<[FieldSignature]>,
    pub(crate) file: Box<str>,
    pub(crate) lines: Lines,
}

/// One variant of an enum, and the types of the data it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VariantSignature {
    pub(crate) name: Box<str>,
    pub(crate) data: Box<[Box<str>]>,
}

/// An enum as a caller sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EnumSignature {
    pub(crate) module: Box<str>,
    pub(crate) name: Box<str>,
    /// The names of its type parameters, if it is generic.
    pub(crate) generics: Box<[Box<str>]>,
    pub(crate) visibility: Visibility,
    /// Whether it `has Copy`.
    pub(crate) copy: bool,
    pub(crate) variants: Box<[VariantSignature]>,
    pub(crate) file: Box<str>,
    pub(crate) lines: Lines,
}

/// The procs, structs and enums that were asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Signatures {
    pub(crate) procs: Box<[ProcSignature]>,
    pub(crate) structs: Box<[StructSignature]>,
    pub(crate) enums: Box<[EnumSignature]>,
}

/// The signatures of a program that has no errors, or the errors it has. With no `name`
/// they are every proc and struct of the entry file. With one, `name` or `module::name`,
/// they are the procs and structs of that name in any file of the program.
pub(crate) fn signatures(
    entry: Source<'_>,
    imports: &[Source<'_>],
    name: Option<&str>,
) -> Result<Signatures, Vec<Diagnostic>> {
    let entry_file = file_name(entry.name);
    let loaded =
        load_sources(entry, imports).map_err(|error| diagnostics_of(&error, &entry_file))?;
    let analysis = analyze(&loaded)?;
    let declarations = &analysis.declarations;
    let (wanted_module, wanted) = match name.map(|name| name.split_once("::")) {
        Some(Some((module, name))) => (Some(module), Some(name)),
        Some(None) => (None, name),
        None => (Some(entry.name), None),
    };
    let wanted_here = |module: &str, name: &str| {
        wanted_module.is_none_or(|found| found == module)
            && wanted.is_none_or(|found| found == name)
    };
    let mut procs = Vec::new();
    let mut structs = Vec::new();
    let mut enums = Vec::new();
    for module in &analysis.modules {
        for proc in module
            .procs
            .iter()
            .filter(|proc| proc.args.is_empty() && wanted_here(&module.name, &proc.name))
        {
            procs.push(proc_signature(proc, &module.name, declarations));
        }
    }
    for item in declarations.written_structs() {
        if wanted_here(&item.module, &item.name) {
            structs.push(struct_signature(&item, declarations));
        }
    }
    for item in declarations.written_enums() {
        if wanted_here(&item.module, &item.name) {
            enums.push(enum_signature(&item, declarations));
        }
    }
    if procs.is_empty() && structs.is_empty() && enums.is_empty() {
        let start = Position { line: 1, col: 1 };
        let message = name.map_or_else(
            || "the file has no procs, structs or enums".to_owned(),
            |name| format!("there is no function, struct or enum called `{name}`"),
        );
        return Err(vec![simple(Code::NoSuchItem, &entry_file, start, &message)]);
    }
    Ok(Signatures {
        procs: procs.into(),
        structs: structs.into(),
        enums: enums.into(),
    })
}

/// How `proc`, a proc of the module `module`, takes and returns its values.
fn proc_signature(proc: &ir::Proc, module: &str, declarations: &Declarations) -> ProcSignature {
    let params: Vec<_> = proc
        .params
        .iter()
        .map(|param| ParamSignature {
            name: source_name(&param.local).into(),
            ty: declarations.name_of(param.ty).into(),
            mode: param.mode,
        })
        .collect();
    let method_of = proc.params.first().and_then(|param| {
        let (owner, name) = match param.ty {
            ir::Type::Struct(id) => {
                let owner = declarations.struct_def(id);
                (owner.module.clone(), owner.name.clone())
            }
            ir::Type::Enum(id) => {
                let owner = declarations.enum_def(id);
                (owner.module.clone(), owner.name.clone())
            }
            _ => return None,
        };
        (&*owner == module).then_some(name)
    });
    ProcSignature {
        module: module.into(),
        name: proc.name.clone(),
        visibility: proc.visibility,
        raw: matches!(proc.body, ir::Body::Raw(_)),
        generics: proc.generics.clone(),
        method_of,
        params: params.into(),
        returns: proc.returns.map(|ty| declarations.name_of(ty).into()),
        file: format!("{module}.gruv").into(),
        lines: proc.lines,
    }
}

fn struct_signature(item: &ir::Struct, declarations: &Declarations) -> StructSignature {
    StructSignature {
        module: item.module.clone(),
        name: item.name.clone(),
        generics: parameter_names(&item.args, declarations),
        visibility: item.visibility,
        open: item.open,
        copy: item.copy,
        fields: item
            .fields
            .iter()
            .map(|field| FieldSignature {
                name: field.name.clone(),
                ty: declarations.name_of(field.ty).into(),
                mutable: field.mutable,
            })
            .collect(),
        file: format!("{}.gruv", item.module).into(),
        lines: item.lines,
    }
}

fn enum_signature(item: &ir::Enum, declarations: &Declarations) -> EnumSignature {
    EnumSignature {
        module: item.module.clone(),
        name: item.name.clone(),
        generics: parameter_names(&item.args, declarations),
        visibility: item.visibility,
        copy: item.copy,
        variants: item
            .variants
            .iter()
            .map(|variant| VariantSignature {
                name: variant.name.clone(),
                data: variant
                    .data
                    .iter()
                    .map(|ty| declarations.name_of(*ty).into())
                    .collect(),
            })
            .collect(),
        file: format!("{}.gruv", item.module).into(),
        lines: item.lines,
    }
}

/// The names of the type parameters of a generic type, which stands for itself in `args`.
fn parameter_names(args: &[ir::Type], declarations: &Declarations) -> Box<[Box<str>]> {
    args.iter()
        .map(|arg| declarations.name_of(*arg).into())
        .collect()
}

/// The name a variable was written with: the checker numbers each one, as `v0_p`.
fn source_name(local: &str) -> &str {
    local
        .strip_prefix('v')
        .and_then(|rest| rest.split_once('_'))
        .filter(|(number, _)| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
        .map_or(local, |(_, name)| name)
}

/// `A-B`, or `A` for one line, as the lines of a file.
pub(crate) fn parse_lines(text: &str) -> Result<(u32, u32), String> {
    let (first, last) = text.split_once('-').unwrap_or((text, text));
    let number = |digits: &str| {
        digits
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|line| *line > 0)
            .ok_or_else(|| format!("`{digits}` is not a line number"))
    };
    let (first, last) = (number(first)?, number(last)?);
    if first > last {
        return Err(format!("{first} is after {last}"));
    }
    Ok((first, last))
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
    fn a_module_used_with_a_dot_says_to_use_two_colons() {
        let imported = check_sources(
            Source {
                name: "main",
                text: "import shapes;\nproc main() @i32 { return shapes.area(); }",
            },
            &[Source {
                name: "shapes",
                text: "pub proc area() @i32 { return 1; }",
            }],
        );
        assert_eq!(imported[0].code.as_str(), "E0307");
        assert!(
            imported[0].message.starts_with("unknown variable `shapes`"),
            "the first part is unchanged: {}",
            imported[0].message
        );
        assert!(
            imported[0].message.contains("`shapes::item`"),
            "{}",
            imported[0].message
        );

        let not_imported = check_one("proc main() @i32 { return shapes.area(); }");
        assert_eq!(not_imported[0].code.as_str(), "E0307");
        assert!(
            not_imported[0].message.contains("import shapes;"),
            "{}",
            not_imported[0].message
        );

        let field = check_one("proc main() @i32 { return shapes.width; }");
        assert!(
            field[0].message.contains("`shapes::item`"),
            "{}",
            field[0].message
        );

        let plain = check_one("proc main() @i32 { return nothing; }");
        assert_eq!(
            plain[0].message, "unknown variable `nothing`",
            "a name that is not before a dot gets no hint"
        );
    }

    #[test]
    fn two_broken_procs_give_two_errors_with_codes() {
        let diagnostics = check_one(
            "proc first() { let x = nothing; }
             proc second() { let y: @i32 = true; }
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
struct P { x: @i32 }

proc twice(a: @i32) @i32 {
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

    const GENERIC: &str = "\
struct Pair<A, B> {
    first: A,
    second: B,
}

proc wrap<A, B>(a: @A, b: @B) @Pair<A, B> {
    return Pair { first: @a, second: @b };
}

proc main() @i32 {
    let p = wrap(1, true);
    let q = wrap(true, 2);
    return 0;
}";

    #[test]
    fn the_c_of_a_generic_item_is_every_instance_of_it() {
        let code = c_for(
            Source {
                name: "main",
                text: GENERIC,
            },
            &[],
            &Selection::Item("wrap"),
        )
        .unwrap();
        assert_eq!(names(&code), ["wrap<i32, bool>", "wrap<bool, i32>"]);
        assert!(code.parts[0].text.contains("g_main__wrap_Li32_bool_R"));
        let pairs = c_for(
            Source {
                name: "main",
                text: GENERIC,
            },
            &[],
            &Selection::Item("Pair"),
        )
        .unwrap();
        assert_eq!(names(&pairs), ["Pair<i32, bool>", "Pair<bool, i32>"]);
        assert!(pairs.parts[0].text.contains("gs_main__Pair_Li32_bool_R"));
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
            text: "proc main() { let x: @i32 = true; }",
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

    const SHAPES: &str = "import util;\npub open struct Point {
    x: @mut i32,
    y: @i32,
}
Point has Copy;

struct Counter { n: @mut u32 }

pub proc sum(p: &Point) @i32 {
    return p.x + p.y;
}

proc bump(c: &mut Counter, by: @u32) {
    c.n = c.n + by;
}

proc finish(c: @Counter) @u32 {
    return c.n.copy();
}

raw show(n: @i32) {
    printf(\"%d\\n\", n);
}

proc main() @i32 {
    return 0;
}";

    fn signatures_of(name: Option<&str>) -> Result<Signatures, Vec<Diagnostic>> {
        let source = Source {
            name: "main",
            text: SHAPES,
        };
        let other = Source {
            name: "util",
            text: "pub proc sum(a: @i32, b: @i32) @i32 { return a + b; }",
        };
        signatures(source, &[other], name)
    }

    #[test]
    fn signatures_say_how_each_proc_takes_and_returns_its_values() {
        let found = signatures_of(None).unwrap();
        let names: Vec<_> = found.procs.iter().map(|proc| &*proc.name).collect();
        assert_eq!(names, ["sum", "bump", "finish", "show", "main"]);
        let sum = &found.procs[0];
        assert_eq!(sum.visibility, Visibility::Public);
        assert_eq!(sum.method_of.as_deref(), Some("Point"));
        assert_eq!(sum.returns.as_deref(), Some("i32"));
        assert_eq!(
            sum.lines,
            Lines {
                first: 10,
                last: 12
            }
        );
        assert_eq!(
            *sum.params,
            [ParamSignature {
                name: "p".into(),
                ty: "Point".into(),
                mode: Mode::Ref
            }]
        );
        let bump = &found.procs[1];
        let modes: Vec<_> = bump.params.iter().map(|param| param.mode).collect();
        assert_eq!(modes, [Mode::RefMut, Mode::Own]);
        assert_eq!(bump.returns, None);
        assert_eq!(found.procs[2].params[0].mode, Mode::Own);
        assert!(
            !found.procs[0].raw && found.procs[3].raw,
            "only `show` is raw"
        );
        assert_eq!(found.procs[3].method_of, None, "a number is no receiver");
    }

    #[test]
    fn signatures_say_what_a_struct_holds() {
        let found = signatures_of(None).unwrap();
        let [point, counter] = &*found.structs else {
            panic!("two structs: {:?}", found.structs);
        };
        assert!(point.open && point.copy);
        assert_eq!(point.visibility, Visibility::Public);
        let held: Vec<_> = point.fields.iter().map(|f| (&*f.name, f.mutable)).collect();
        assert_eq!(held, [("x", true), ("y", false)]);
        assert!(!counter.open && !counter.copy);
        assert_eq!(counter.visibility, Visibility::Private);
        assert_eq!(counter.lines, Lines { first: 8, last: 8 });
    }

    #[test]
    fn signatures_by_name_reach_other_files() {
        let both = signatures_of(Some("sum")).unwrap();
        let modules: Vec<_> = both.procs.iter().map(|proc| &*proc.module).collect();
        assert_eq!(modules, ["main", "util"]);
        let util = signatures_of(Some("util::sum")).unwrap();
        assert_eq!(util.procs.len(), 1);
        assert_eq!(&*util.procs[0].file, "util.gruv");
        assert_eq!(util.procs[0].params.len(), 2);
        let strukt = signatures_of(Some("Counter")).unwrap();
        assert!(strukt.procs.is_empty() && strukt.structs.len() == 1);
        let missing = signatures_of(Some("nope")).unwrap_err();
        assert_eq!(missing[0].code, Code::NoSuchItem);
    }

    #[test]
    fn signatures_are_only_for_a_program_without_errors() {
        let broken = Source {
            name: "main",
            text: "proc main() { let x: @i32 = true; }",
        };
        let errors = signatures(broken, &[], None).unwrap_err();
        assert_eq!(errors[0].code, Code::Mismatch);
    }

    #[test]
    fn codes_are_found_by_their_text() {
        assert_eq!(find_code("E0344"), Some(Code::UseAfterMove));
        assert_eq!(find_code("e0344"), Some(Code::UseAfterMove));
        assert_eq!(find_code("E9999"), None);
    }

    const ENUMS: &str = "\
pub enum Shape {
    Circle(@i32),
    Rect(@i32, @i32),
    Empty,
}
Shape has Copy;

pub func area(shape: &Shape) @i32 {
    match shape {
        Shape::Circle(r) => { return r.copy(); }
        Shape::Rect(w, h) => { return w.copy() * h.copy(); }
        Shape::Empty => { return 0; }
    }
}

proc main() @i32 {
    return 0;
}";

    #[test]
    fn signatures_say_what_an_enum_holds() {
        let source = Source {
            name: "main",
            text: ENUMS,
        };
        let found = signatures(source, &[], None).unwrap();
        let [shape] = &*found.enums else {
            panic!("one enum, got {:?}", found.enums);
        };
        assert_eq!(shape.visibility, Visibility::Public);
        assert!(shape.copy);
        let variants: Vec<_> = shape
            .variants
            .iter()
            .map(|variant| (&*variant.name, variant.data.len()))
            .collect();
        assert_eq!(variants, [("Circle", 1), ("Rect", 2), ("Empty", 0)]);
        assert_eq!(&*shape.variants[1].data[1], "i32");
        assert_eq!(shape.lines, Lines { first: 1, last: 5 });
        assert_eq!(
            found.procs[0].method_of.as_deref(),
            Some("Shape"),
            "a proc that takes an enum first is its method"
        );
        let named = signatures(source, &[], Some("Shape")).unwrap();
        assert_eq!(named.enums.len(), 1, "an enum is found by its name");
    }

    #[test]
    fn the_c_of_an_enum_is_a_tag_and_a_union() {
        let source = Source {
            name: "main",
            text: ENUMS,
        };
        let code = c_for(source, &[], &Selection::Item("Shape")).unwrap();
        let [part] = &code.parts[..] else {
            panic!("one part, got {code:?}");
        };
        assert_eq!(part.kind, PartKind::Enum);
        assert_eq!(part.gruv_lines, Lines { first: 1, last: 5 });
        assert!(
            part.text.contains(
                "enum { gt_main__Shape__Circle, gt_main__Shape__Rect, gt_main__Shape__Empty } tag;"
            ),
            "{}",
            part.text
        );
        assert!(
            part.text
                .contains("struct { int32_t _0; int32_t _1; } Rect;"),
            "{}",
            part.text
        );
    }
}
