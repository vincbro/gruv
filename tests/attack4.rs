//! The attack programs of slice P3d, read by the tools.
//!
//! Every `attack4_` program in `tests/programs/` that compiles is given to `gruv signature`,
//! `gruv inspect` (at the line of every proc and func), `gruv c` and `gruv diff` (with itself):
//! each has to exit cleanly, never panic, never hang, and a program compared with itself has
//! no changes. Every generic proc, func, struct and enum of such a program is also asked for
//! by name, with `gruv c --item NAME` and `gruv signature FILE NAME`.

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

    /// The file each `attack4_` program starts in, for the programs that compile: the ones
    /// whose first line is not `// error: ..`.
    fn compiling_programs() -> Vec<PathBuf> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
        let mut found: Vec<PathBuf> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                let name = path.file_name().and_then(|name| name.to_str());
                name.is_some_and(|name| name.starts_with("attack4_"))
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

    /// The name of the generic item that `line` starts, if it does: `proc name<`, `func name<`,
    /// `struct name<` or `enum name<`, with or without `pub` and `open`.
    fn generic_item(line: &str) -> Option<String> {
        let line = line.strip_prefix("pub ").unwrap_or(line);
        let line = line.strip_prefix("open ").unwrap_or(line);
        let rest = ["proc ", "func ", "struct ", "enum "]
            .iter()
            .find_map(|keyword| line.strip_prefix(keyword))?;
        let (name, _) = rest.split_once('<')?;
        name.chars()
            .all(|c| c.is_alphanumeric() || c == '_')
            .then(|| name.to_owned())
    }

    /// The names of the generic items in `source`.
    fn generic_items(source: &str) -> Vec<String> {
        source.lines().filter_map(generic_item).collect()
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
            (arguments(&["signature"], path), "signature".to_owned()),
            (arguments(&["c"], path), "c".to_owned()),
        ];
        for line in item_lines(&source) {
            let mut args = arguments(&["inspect"], path);
            args.push(line.to_string());
            runs.push((args, format!("inspect {line}")));
        }
        for item in generic_items(&source) {
            runs.push((
                arguments(&["c", "--item", &item], path),
                format!("c --item {item}"),
            ));
            let mut args = arguments(&["signature"], path);
            args.push(item.clone());
            runs.push((args, format!("signature {item}")));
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
    fn the_tools_read_every_attack_program_that_compiles() {
        let programs = compiling_programs();
        assert!(programs.len() >= 40, "the attack programs were found");
        let failures: Vec<String> = thread::scope(|scope| {
            let running: Vec<_> = programs
                .iter()
                .map(|path| scope.spawn(|| tool_failures(path)))
                .collect();
            running
                .into_iter()
                .flat_map(|handle| handle.join().unwrap())
                .collect()
        });
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn the_generic_items_of_the_programs_are_found() {
        let source = "pub proc a<T>(x: T) T {\nstruct B<T> {\npub open struct C<A, B> {\nproc plain() {\nenum D<T> {\n";
        assert_eq!(generic_items(source), ["a", "B", "C", "D"]);
    }

    /// The programs that the parser stops, as (name, source, part of the message). The grammar
    /// gate parses every program of `tests/programs/`, so these are here.
    const PARSE_ERRORS: [(&str, &str, &str); 2] = [
        (
            "try_operator_is_not_built",
            "proc f() Maybe<i32> {\n    return Maybe::None;\n}\nproc g() Maybe<i32> {\n    let n = f()?;\n    return Maybe::Some(n);\n}\nproc main() i32 { return 0; }\n",
            "unexpected character '?'",
        ),
        (
            "try_operator_on_a_result",
            "proc f() Result<i32, i32> {\n    return Result::Ok(1);\n}\nproc main() i32 {\n    let n = f()?;\n    return 0;\n}\n",
            "unexpected character '?'",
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
        let folder = env::temp_dir().join(format!("gruv-attack4-{}", process::id()));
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
