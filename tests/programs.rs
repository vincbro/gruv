//! Compiles every file in `tests/programs/`, and every example in `book.md`, with the real
//! `gruv` binary.
//!
//! A program is a single file, or a folder that starts in its `main.gruv`. The first line
//! of the file it starts in says what should happen:
//! `// exit: 5`, `// prints: <the line it writes>`, `// panic: <part of the message>` or
//! `// error: <part of the message>`.
//!
//! An example in the book is a code block fenced as `gruv`, and it starts with the same line.
//! Blocks fenced any other way are fragments and are not compiled.

#[cfg(test)]
mod tests {
    use std::{
        env, fs,
        path::{Path, PathBuf},
        process::{self, Command},
        thread,
    };

    fn expectation(path: &Path) -> (String, String) {
        let source = fs::read_to_string(path).unwrap();
        let header = source.lines().next().unwrap_or_default();
        let parsed = header
            .strip_prefix("// ")
            .and_then(|header| header.split_once(": "));
        let (kind, expected) = parsed.unwrap_or(("missing", "an expectation on the first line"));
        (kind.to_owned(), expected.to_owned())
    }

    /// Returns what went wrong, or `None` if the program did what its first line says.
    fn failure(path: &Path) -> Option<String> {
        failure_with(path, None)
    }

    /// Like [`failure`], with the C compiler `compiler` in place of the default.
    fn failure_with(path: &Path, compiler: Option<&str>) -> Option<String> {
        let (kind, expected) = expectation(path);
        let mut command = Command::new(env!("CARGO_BIN_EXE_gruv"));
        if let Some(compiler) = compiler {
            command.env("CC", compiler);
        }
        let output = command.arg("run").arg(path).output();
        let output = match output {
            Ok(output) => output,
            Err(err) => return Some(format!("could not start gruv: {err}")),
        };
        let code = output.status.code();
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let passed = match kind.as_str() {
            "exit" => code == expected.parse().ok() && stderr.is_empty(),
            "prints" => code == Some(0) && stdout == format!("{expected}\n") && stderr.is_empty(),
            "panic" => code == Some(101) && stderr.starts_with(&format!("panic: {expected}")),
            "error" => code == Some(1) && stderr.contains(&expected),
            _ => false,
        };
        let name = path.display();
        (!passed).then(|| format!("{name}: wanted {kind} {expected}, got {code:?}\n{stderr}"))
    }

    /// Like [`failure`], with `compiler` and named in the message.
    fn failure_under(path: &Path, compiler: &str) -> Option<String> {
        failure_with(path, Some(compiler)).map(|why| format!("{compiler}: {why}"))
    }

    fn programs() -> Vec<PathBuf> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
        fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .map(|path| {
                if path.is_dir() {
                    path.join("main.gruv")
                } else {
                    path
                }
            })
            .collect()
    }

    // one test and a thread per program: `gruv run` names its temp folder after its process
    #[test]
    fn programs_do_what_their_first_line_says() {
        let programs = programs();
        assert!(!programs.is_empty(), "the programs folder was found");
        let failures: Vec<String> = thread::scope(|scope| {
            let running: Vec<_> = programs
                .iter()
                .map(|path| scope.spawn(|| failure(path)))
                .collect();
            running
                .into_iter()
                .filter_map(|handle| handle.join().unwrap())
                .collect()
        });
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The C compilers on this machine, one for each kind: `cc`, `clang` and `gcc` can be
    /// the same program, and a `gcc` may be only a name for clang.
    fn c_compilers() -> Vec<String> {
        let names = ["cc", "clang", "gcc"]
            .into_iter()
            .map(str::to_owned)
            .chain((9..=20).map(|version| format!("gcc-{version}")));
        let mut seen = Vec::new();
        let mut found = Vec::new();
        for name in names {
            let Ok(output) = Command::new(&name).arg("--version").output() else {
                continue;
            };
            let version = String::from_utf8_lossy(&output.stdout).into_owned();
            if output.status.success() && !seen.contains(&version) {
                seen.push(version);
                found.push(name);
            }
        }
        found
    }

    // C does not say in which order the operands of a call, an operator or a struct literal
    // run, and which order a compiler picks is up to it: so the programs that print from their
    // operands run with every compiler that is here
    #[test]
    fn order_programs_hold_with_every_c_compiler() {
        let compilers = c_compilers();
        assert!(!compilers.is_empty(), "a C compiler is needed for any test");
        let ordered: Vec<PathBuf> = programs()
            .into_iter()
            .filter(|path| {
                let name = path.file_name().and_then(|name| name.to_str());
                name.is_some_and(|name| name.starts_with("order_"))
            })
            .collect();
        assert!(!ordered.is_empty(), "the order programs were found");
        let failures: Vec<String> = thread::scope(|scope| {
            let running: Vec<_> = compilers
                .iter()
                .flat_map(|compiler| ordered.iter().map(move |path| (compiler, path)))
                .map(|(compiler, path)| scope.spawn(move || failure_under(path, compiler)))
                .collect();
            running
                .into_iter()
                .filter_map(|handle| handle.join().unwrap())
                .collect()
        });
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The runnable examples of the book, as (line in the book, source).
    fn book_examples() -> Vec<(usize, String)> {
        let book = Path::new(env!("CARGO_MANIFEST_DIR")).join("book.md");
        let text = fs::read_to_string(book).unwrap();
        let mut examples = Vec::new();
        let mut current: Option<(usize, String)> = None;
        for (index, line) in text.lines().enumerate() {
            match (&mut current, line) {
                (None, "```gruv") => current = Some((index + 2, String::new())),
                (Some(_), "```") => examples.extend(current.take()),
                (Some((_, source)), code) => {
                    source.push_str(code);
                    source.push('\n');
                }
                (None, _) => {}
            }
        }
        examples
    }

    #[test]
    fn book_examples_do_what_their_first_line_says() {
        let folder = env::temp_dir().join(format!("gruv-book-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let examples = book_examples();
        assert!(!examples.is_empty(), "the book has examples");
        let failures: Vec<String> = thread::scope(|scope| {
            let running: Vec<_> = examples
                .iter()
                .map(|(line, source)| {
                    let path = folder.join(format!("book_line_{line}.gruv"));
                    fs::write(&path, source).unwrap();
                    scope.spawn(move || failure(&path))
                })
                .collect();
            running
                .into_iter()
                .filter_map(|handle| handle.join().unwrap())
                .collect()
        });
        fs::remove_dir_all(&folder).unwrap();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// Every program of `examples/`: a file, or a folder that starts in its `main.gruv`.
    fn examples() -> Vec<PathBuf> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let mut found: Vec<PathBuf> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .map(|path| {
                if path.is_dir() {
                    path.join("main.gruv")
                } else {
                    path
                }
            })
            .collect();
        found.sort();
        found
    }

    /// What is wrong with an example, if anything: it does what its first line says, or, if it
    /// says nothing, it runs without the compiler or the program saying anything.
    fn example_failure(path: &Path) -> Option<String> {
        let header = fs::read_to_string(path).unwrap();
        if header.starts_with("// exit: ") || header.starts_with("// prints: ") {
            return failure(path);
        }
        let output = Command::new(env!("CARGO_BIN_EXE_gruv"))
            .arg("run")
            .arg(path)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        let clean = output.status.code() != Some(1) && stderr.is_empty();
        (!clean).then(|| format!("{}: {stderr}", path.display()))
    }

    // `just check-memory` runs this test with the sanitizers and with `leaks`, so every
    // example is checked for memory errors and leaks too. An example that says what it does
    // is held to it. One that does not has to compile and run without the C compiler, a
    // sanitizer or a panic saying anything.
    #[test]
    fn every_example_runs_clean() {
        let examples = examples();
        assert!(examples.len() >= 6, "the examples were found");
        let failures: Vec<String> = thread::scope(|scope| {
            let running: Vec<_> = examples
                .iter()
                .map(|path| scope.spawn(move || example_failure(path)))
                .collect();
            running
                .into_iter()
                .filter_map(|handle| handle.join().unwrap())
                .collect()
        });
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn the_shapes_example_does_what_its_first_line_says() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/shapes.gruv");
        assert_eq!(failure(&path), None, "the example runs");
    }

    #[test]
    fn the_generics_example_does_what_its_first_line_says() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/generics.gruv");
        assert_eq!(failure(&path), None, "the example runs");
    }
}
