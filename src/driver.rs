mod error;

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{self, Command, ExitStatus},
    result,
};

pub(crate) use error::{Error, Result};

use crate::{ast, emit, lexer, parser, query};

/// A file that is read and parsed.
#[derive(Debug)]
pub(crate) struct Loaded {
    pub(crate) name: Box<str>,
    pub(crate) path: Box<Path>,
    pub(crate) module: ast::Module,
}

/// Compiles the program that starts in the Gruv file at `path` to C files.
pub(crate) fn to_c(path: &Path) -> Result<Vec<emit::File>> {
    let loaded = load(path)?;
    let analysis = query::analyze(&loaded).map_err(Error::Diagnostics)?;
    let (entry, imported) = analysis
        .modules
        .split_first()
        .expect("loading always yields the entry module first");
    let types = analysis.declarations.types();
    Ok(emit::emit(entry, imported, types.view()).files)
}

/// A program as text: the entry file and the `.gruv` files in its folder.
pub(crate) struct Program {
    name: String,
    text: String,
    siblings: Vec<(String, String)>,
}

impl Program {
    /// A program given as text, with the other files it imports.
    pub(crate) fn from_sources(entry: query::Source<'_>, imports: &[query::Source<'_>]) -> Self {
        Self {
            name: entry.name.to_owned(),
            text: entry.text.to_owned(),
            siblings: imports
                .iter()
                .map(|source| (source.name.to_owned(), source.text.to_owned()))
                .collect(),
        }
    }

    pub(crate) fn entry(&self) -> query::Source<'_> {
        query::Source {
            name: &self.name,
            text: &self.text,
        }
    }

    pub(crate) fn imports(&self) -> Vec<query::Source<'_>> {
        self.siblings
            .iter()
            .map(|(name, text)| query::Source { name, text })
            .collect()
    }
}

/// Checks the Gruv file at `path` and returns all of its errors, none for a program that is
/// fine. The files that it imports are the `.gruv` files in its folder.
pub(crate) fn check(path: &Path) -> Result<Vec<query::Diagnostic>> {
    let program = read_program(path)?;
    Ok(query::check_sources(program.entry(), &program.imports()))
}

/// The C of the part of the program in the Gruv file at `path` that `selection` names, or
/// the errors of the program. The files that it imports are the `.gruv` files in its folder.
pub(crate) fn c_for(
    path: &Path,
    selection: &query::Selection<'_>,
) -> Result<result::Result<query::CCode, Vec<query::Diagnostic>>> {
    let program = read_program(path)?;
    Ok(query::c_for(program.entry(), &program.imports(), selection))
}

/// The signatures of the procs and structs of the Gruv file at `path`, or of the ones called
/// `name`, or the errors of the program. The files that it imports are the `.gruv` files in
/// its folder.
pub(crate) fn signatures(
    path: &Path,
    name: Option<&str>,
) -> Result<result::Result<query::Signatures, Vec<query::Diagnostic>>> {
    let program = read_program(path)?;
    Ok(query::signatures(program.entry(), &program.imports(), name))
}

/// What the compiler knows at `target` in the Gruv file at `path`, or the errors of the
/// program. The files that it imports are the `.gruv` files in its folder.
pub(crate) fn inspect(
    path: &Path,
    target: query::Target<'_>,
) -> Result<result::Result<query::Inspection, Vec<query::Diagnostic>>> {
    let program = read_program(path)?;
    Ok(query::inspect(program.entry(), &program.imports(), target))
}

/// What a change from the program in the Gruv file at `old` to the one in `new` did to the
/// guarantees, or the errors of the program that does not check. The files that each imports
/// are the `.gruv` files in its folder.
pub(crate) fn diff(
    old: &Path,
    new: &Path,
) -> Result<result::Result<Vec<query::Change>, Vec<query::Diagnostic>>> {
    let (old, new) = (read_program(old)?, read_program(new)?);
    Ok(query::diff(
        (old.entry(), &old.imports()),
        (new.entry(), &new.imports()),
    ))
}

pub(crate) fn read_program(path: &Path) -> Result<Program> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let folder = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let read_error = |err| Error::Read(folder.to_owned(), err);
    let mut texts = Vec::new();
    for entry in fs::read_dir(folder).map_err(read_error)? {
        let found = entry.map_err(read_error)?.path();
        let sibling = found.extension().is_some_and(|ext| ext == "gruv");
        let name = found
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned());
        if let (true, Some(name)) = (sibling && found != path, name) {
            let text = fs::read_to_string(&found).map_err(|err| Error::Read(found, err))?;
            texts.push((name, text));
        }
    }
    let text = fs::read_to_string(path).map_err(|err| Error::Read(path.to_owned(), err))?;
    Ok(Program {
        name: stem.into_owned(),
        text,
        siblings: texts,
    })
}

pub(crate) fn at(path: &Path, error: Error) -> Error {
    Error::At {
        path: path.to_owned(),
        error: error.into(),
    }
}

fn is_module_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !name.contains("__")
        && !name.ends_with('_')
        && name != "gruv"
        && name != "c"
}

/// Parses `source`, the text of the file at `path` that is the module `name`.
pub(crate) fn parse_file(name: &str, path: &Path, source: &str) -> Result<Loaded> {
    let tokens = lexer::lex(source).map_err(|err| at(path, err.into()))?;
    let module = parser::parse(&tokens).map_err(|err| at(path, err.into()))?;
    Ok(Loaded {
        name: name.into(),
        path: path.into(),
        module,
    })
}

/// Reads the entry file and everything it imports, directly or not. The entry is first.
fn load(path: &Path) -> Result<Vec<Loaded>> {
    let source = fs::read_to_string(path).map_err(|err| Error::Read(path.to_owned(), err))?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    check_module_name(&stem)?;
    let entry = parse_file(&stem, path, &source)?;
    load_imports(entry, load_import)
}

/// The entry file and everything it imports, directly or not, with the entry first.
/// `find` gets each import of a file that is not loaded yet.
pub(crate) fn load_imports(
    entry: Loaded,
    mut find: impl FnMut(&Loaded, &ast::Import) -> Result<Loaded>,
) -> Result<Vec<Loaded>> {
    let mut loaded = vec![entry];
    let mut next = 0;
    while let Some(file) = loaded.get(next) {
        let found = unloaded_imports(file, &loaded, &mut find)?;
        loaded.extend(found);
        next += 1;
    }
    Ok(loaded)
}

fn unloaded_imports(
    file: &Loaded,
    loaded: &[Loaded],
    find: &mut impl FnMut(&Loaded, &ast::Import) -> Result<Loaded>,
) -> Result<Vec<Loaded>> {
    let mut found: Vec<Loaded> = Vec::new();
    for import in &file.module.imports {
        let known = loaded
            .iter()
            .chain(&found)
            .any(|other| other.name == import.name);
        if !known {
            found.push(find(file, import)?);
        }
    }
    Ok(found)
}

/// Fails if `import` does not name a module.
pub(crate) fn check_import_name(importer: &Loaded, import: &ast::Import) -> Result<()> {
    if is_module_name(&import.name) {
        return Ok(());
    }
    let error = Error::ImportName(import.position, import.name.clone());
    Err(at(&importer.path, error))
}

/// Fails if `name`, from a file name, cannot be a module name.
pub(crate) fn check_module_name(name: &str) -> Result<()> {
    if is_module_name(name) {
        Ok(())
    } else {
        Err(Error::ModuleName(name.into()))
    }
}

fn load_import(importer: &Loaded, import: &ast::Import) -> Result<Loaded> {
    check_import_name(importer, import)?;
    let name = import.name.clone();
    let path = importer.path.with_file_name(format!("{name}.gruv"));
    if !exists_with_this_case(&path)? {
        let error = Error::ModuleNotFound(import.position, name);
        return Err(at(&importer.path, error));
    }
    let source = fs::read_to_string(&path).map_err(|err| Error::Read(path.clone(), err))?;
    parse_file(&name, &path, &source)
}

/// Unlike opening the file, this does not find `Player.gruv` when asked for `player.gruv`
/// on a file system that ignores case.
fn exists_with_this_case(path: &Path) -> Result<bool> {
    let folder = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let read_error = |err| Error::Read(folder.to_owned(), err);
    for entry in fs::read_dir(folder).map_err(read_error)? {
        if Some(entry.map_err(read_error)?.file_name().as_os_str()) == path.file_name() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Compiles the program that starts in the Gruv file at `path`, writing the C files and
/// the executable into `folder`. Returns the path of the executable.
pub(crate) fn build(path: &Path, folder: &Path) -> Result<PathBuf> {
    let files = to_c(path)?;
    fs::create_dir_all(folder).map_err(|err| Error::Write(folder.to_owned(), err))?;
    let compiler = env::var("CC").unwrap_or_else(|_| "cc".to_owned());
    let mut command = Command::new(&compiler);
    command.arg("-std=c23");
    for file in files {
        let destination = folder.join(&*file.name);
        fs::write(&destination, &*file.contents)
            .map_err(|err| Error::Write(destination.clone(), err))?;
        if destination
            .extension()
            .is_some_and(|extension| extension == "c")
        {
            command.arg(destination);
        }
    }
    let executable = folder.join(path.file_stem().unwrap_or_default());
    let result = command
        .arg("-o")
        .arg(&executable)
        .output()
        .map_err(|err| Error::CompilerMissing(compiler, err))?;
    if !result.status.success() {
        return Err(Error::CompilerFailed(
            String::from_utf8_lossy(&result.stderr).into_owned(),
        ));
    }
    Ok(executable)
}

/// Builds the program that starts in the Gruv file at `path` in a temporary folder and runs it.
pub(crate) fn run(path: &Path) -> Result<ExitStatus> {
    let folder = env::temp_dir().join(format!("gruv-run-{}", process::id()));
    let status = build(path, &folder).and_then(|program| {
        Command::new(&program)
            .status()
            .map_err(|err| Error::Run(program.clone(), err))
    });
    // best effort: a leftover temp folder should not hide how the program went
    drop(fs::remove_dir_all(&folder));
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_names() {
        let cases = [
            ("player", true, "lowercase letters"),
            ("player2", true, "digits after the first letter"),
            ("game_state", true, "single underscores"),
            ("", false, "a name can't be empty"),
            ("Player", false, "no uppercase at the start"),
            ("gameState", false, "no uppercase in the middle"),
            ("2player", false, "starts with a letter"),
            ("_player", false, "doesn't start with an underscore"),
            (
                "player_",
                false,
                "`player_` and `__` would be ambiguous in C",
            ),
            ("game__state", false, "`__` separates module from proc in C"),
            ("game-state", false, "no dashes"),
            ("foo.c", false, "no dots"),
            ("spelare_\u{e5}", false, "ascii only"),
            ("gruv", false, "reserved for the runtime"),
            ("c", false, "reserved for C interop"),
        ];
        for (name, valid, why) in cases {
            assert_eq!(is_module_name(name), valid, "{name}: {why}");
        }
    }
}
