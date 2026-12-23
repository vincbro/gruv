mod error;

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{self, Command, ExitStatus},
};

pub(crate) use error::{Error, Result};

use crate::{ast, check, emit, lexer, parser};

struct Loaded {
    name: Box<str>,
    path: Box<Path>,
    module: ast::Module,
}

/// Compiles the program that starts in the Gruv file at `path` to C files.
pub(crate) fn to_c(path: &Path) -> Result<Vec<emit::File>> {
    let loaded = load(path)?;
    let files: Vec<_> = loaded
        .iter()
        .map(|file| (&*file.name, &file.module))
        .collect();
    let declarations = check::declare(&files).map_err(|error| match error {
        check::Error::InFile(index, error) => at(&loaded[index].path, (*error).into()),
        other => at(&loaded[0].path, other.into()),
    })?;
    declarations
        .check_entry(&loaded[0].name)
        .map_err(|err| at(&loaded[0].path, err.into()))?;
    let modules = loaded
        .iter()
        .map(|file| checked(file, &declarations))
        .collect::<Result<Vec<_>>>()?;
    let (entry, imported) = modules
        .split_first()
        .expect("loading always yields the entry module first");
    Ok(emit::emit(entry, imported, declarations.structs()))
}

fn checked(file: &Loaded, declarations: &check::Declarations) -> Result<check::ir::Module> {
    let checked = check::procs(&file.name, &file.module, declarations)
        .map_err(|err| at(&file.path, err.into()))?;
    Ok(check::ir::Module {
        name: file.name.clone(),
        path: file.path.display().to_string().into(),
        imports: file
            .module
            .imports
            .iter()
            .map(|import| import.name.clone())
            .collect(),
        raws: file.module.raws.clone(),
        procs: checked,
    })
}

fn at(path: &Path, error: Error) -> Error {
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

fn parse_file(path: &Path, source: &str) -> Result<ast::Module> {
    let tokens = lexer::lex(source).map_err(|err| at(path, err.into()))?;
    parser::parse(&tokens).map_err(|err| at(path, err.into()))
}

/// Reads the entry file and everything it imports, directly or not. The entry is first.
fn load(path: &Path) -> Result<Vec<Loaded>> {
    let source = fs::read_to_string(path).map_err(|err| Error::Read(path.to_owned(), err))?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    if !is_module_name(&stem) {
        return Err(Error::ModuleName(stem.into()));
    }
    let entry = parse_file(path, &source)?;
    let mut loaded = vec![Loaded {
        name: stem.into(),
        path: path.into(),
        module: entry,
    }];
    let mut next = 0;
    while let Some(file) = loaded.get(next) {
        let found = unloaded_imports(file, &loaded)?;
        loaded.extend(found);
        next += 1;
    }
    Ok(loaded)
}

fn unloaded_imports(file: &Loaded, loaded: &[Loaded]) -> Result<Vec<Loaded>> {
    let mut found: Vec<Loaded> = Vec::new();
    for import in &file.module.imports {
        let known = loaded
            .iter()
            .chain(&found)
            .any(|other| other.name == import.name);
        if !known {
            found.push(load_import(file, import)?);
        }
    }
    Ok(found)
}

fn load_import(importer: &Loaded, import: &ast::Import) -> Result<Loaded> {
    let name = import.name.clone();
    if !is_module_name(&name) {
        return Err(at(&importer.path, Error::ImportName(import.position, name)));
    }
    let path = importer.path.with_file_name(format!("{name}.gruv"));
    if !exists_with_this_case(&path)? {
        let error = Error::ModuleNotFound(import.position, name);
        return Err(at(&importer.path, error));
    }
    let source = fs::read_to_string(&path).map_err(|err| Error::Read(path.clone(), err))?;
    let module = parse_file(&path, &source)?;
    Ok(Loaded {
        name,
        path: path.into(),
        module,
    })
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
