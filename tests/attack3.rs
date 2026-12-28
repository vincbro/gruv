//! The attack programs of slice P3c, read by the tools, and the attacks that stop at the parser.
//!
//! Every `attack3_` program in `tests/programs/` that compiles is also given to `gruv
//! signature`, `gruv inspect`, `gruv c` and `gruv diff` (with itself): each has to exit
//! cleanly, never panic, never hang, and a program compared with itself has no changes. The
//! programs that the parser stops are here too, since the grammar gate in `just grammar` parses
//! every program of `tests/programs/`, and these are broken on purpose.

#![cfg(unix)]

#[cfg(test)]
mod tests {
    use std::{
        env, fs,
        path::{Path, PathBuf},
        process::{self, Command, Output},
        sync::mpsc,
        thread,
        time::Duration,
    };

    const LIMIT: Duration = Duration::from_secs(60);

    /// Runs `gruv` with `args`, and fails the test if it takes longer than [`LIMIT`].
    fn gruv(args: Vec<String>) -> Output {
        let (sender, receiver) = mpsc::channel();
        let command = args.join(" ");
        thread::spawn(move || {
            let output = Command::new(env!("CARGO_BIN_EXE_gruv"))
                .args(&args)
                .output()
                .unwrap();
            // the receiver is gone once the test has given up on a command that took too long
            drop(sender.send(output));
        });
        let output = receiver
            .recv_timeout(LIMIT)
            .unwrap_or_else(|_| panic!("`gruv {command}` did not end within {LIMIT:?}"));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stderr.contains("panicked"),
            "`gruv {command}` panicked: {stderr}"
        );
        output
    }

    /// The file each `attack3_` program starts in, for the programs that compile: the ones
    /// whose first line is not `// error: ..`.
    fn compiling_programs() -> Vec<PathBuf> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
        let mut found: Vec<PathBuf> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                let name = path.file_name().and_then(|name| name.to_str());
                name.is_some_and(|name| name.starts_with("attack3_"))
            })
            .map(|path| {
                if path.is_dir() {
                    path.join("main.gruv")
                } else {
                    path
                }
            })
            .filter(|path| {
                let source = fs::read_to_string(path).unwrap();
                !source.starts_with("// error:")
            })
            .collect();
        found.sort();
        found
    }

    /// The lines on which a `proc` or a `func` starts, counted from 1.
    fn item_lines(source: &str) -> Vec<usize> {
        let starts = ["proc ", "func ", "pub proc ", "pub func "];
        source
            .lines()
            .enumerate()
            .filter(|(_, line)| starts.iter().any(|start| line.starts_with(start)))
            .map(|(index, _)| index + 1)
            .collect()
    }

    /// The arguments `words`, then `path`.
    fn arguments(words: &[&str], path: &Path) -> Vec<String> {
        let mut args: Vec<String> = words.iter().map(|&word| word.to_owned()).collect();
        args.push(path.display().to_string());
        args
    }

    /// What goes wrong when the tools read the program that starts in `path`.
    fn tool_failures(path: &Path) -> Vec<String> {
        let name = path.display();
        let source = fs::read_to_string(path).unwrap();
        let mut runs = vec![
            (arguments(&["signature"], path), "signature"),
            (arguments(&["c"], path), "c"),
        ];
        for line in item_lines(&source) {
            let mut args = arguments(&["inspect"], path);
            args.push(line.to_string());
            runs.push((args, "inspect"));
        }
        let mut failures: Vec<String> = runs
            .into_iter()
            .filter_map(|(args, tool)| {
                let output = gruv(args);
                let stderr = String::from_utf8_lossy(&output.stderr);
                (!output.status.success())
                    .then(|| format!("{name}: `gruv {tool}` failed: {stderr}"))
            })
            .collect();
        let mut args = arguments(&["diff"], path);
        args.push(path.display().to_string());
        let output = gruv(args);
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() || stdout.trim() != "no changes to the guarantees" {
            failures.push(format!("{name}: a program differs from itself: {stdout}"));
        }
        failures
    }

    #[test]
    fn the_tools_read_every_program_that_compiles() {
        let programs = compiling_programs();
        assert!(programs.len() >= 15, "the attack programs were found");
        let failures: Vec<String> = programs
            .iter()
            .flat_map(|path| tool_failures(path))
            .collect();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The programs that the parser stops, as (name, source, part of the message).
    const PARSE_ERRORS: [(&str, &str, &str); 6] = [
        (
            "a_while_that_asks_if_it_is_a_variant",
            "enum E { A(@i32), C, }\nproc main() @i32 {\n    let a = E::A(1);\n    while &a is E::A(n) {\n        return 1;\n    }\n    return 0;\n}\n",
            "expected `{`, found `is`",
        ),
        (
            "has_copy_on_a_name_of_another_file",
            "import shapes;\n\nshapes::Shape has Copy;\n\nproc main() @i32 { return 0; }\n",
            "found `shapes`",
        ),
        (
            "two_is_joined_by_and",
            "enum E { A(@i32), C, }\nproc main() @i32 {\n    let a = E::A(1);\n    let b = E::A(2);\n    if &a is E::A(n) && &b is E::A(m) { return 1; }\n    return 0;\n}\n",
            "expected `{`, found `&&`",
        ),
        (
            "is_in_parentheses",
            "enum E { A(@i32), C, }\nproc main() @i32 {\n    let a = E::A(1);\n    if (&a is E::A(n)) { return 1; }\n    return 0;\n}\n",
            "expected `)`, found `is`",
        ),
        (
            "is_negated",
            "enum E { A(@i32), C, }\nproc main() @i32 {\n    let a = E::A(1);\n    if !(&a is E::A(n)) { return 1; }\n    return 0;\n}\n",
            "expected `)`, found `is`",
        ),
        (
            "is_as_a_value",
            "enum E { A(@i32), C, }\nproc main() @i32 {\n    let a = E::A(1);\n    let b = &a is E::A(n);\n    return 0;\n}\n",
            "expected `;`, found `is`",
        ),
    ];

    /// What goes wrong when `gruv` `tool` reads `source`, which the parser has to stop.
    fn parse_failure(folder: &Path, tool: &str, case: (&str, &str, &str)) -> Option<String> {
        let (name, source, expected) = case;
        let path = folder.join(format!("{name}.gruv"));
        fs::write(&path, source).unwrap();
        let output = gruv(arguments(&[tool], &path));
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stopped = output.status.code() == Some(1) && stderr.contains(expected);
        (!stopped).then(|| format!("{name}: `gruv {tool}` wanted {expected}: {stderr}"))
    }

    #[test]
    fn what_the_parser_stops_is_an_error_and_not_a_panic() {
        let folder = env::temp_dir().join(format!("gruv-attack3-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let failures: Vec<String> = PARSE_ERRORS
            .into_iter()
            .flat_map(|case| ["check", "run"].map(|tool| parse_failure(&folder, tool, case)))
            .flatten()
            .collect();
        fs::remove_dir_all(&folder).unwrap();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
