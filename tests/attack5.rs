//! The attack programs of slice P3e (ownership), read by the tools.
//!
//! Every `attack5_` program in `tests/programs/` that compiles is given to `gruv signature`,
//! `gruv inspect` (at the line of every proc and func), `gruv c` and `gruv diff` (with itself):
//! each has to exit cleanly, never panic, never hang, and a program compared with itself has
//! no changes. What `inspect` says about each variable has to include what it owes (`due`)
//! and how it was disposed of (`disposal`), and the disposal of an owner is checked on programs
//! that free, leak and move.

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

    use serde_json::Value;

    const LIMIT: Duration = Duration::from_secs(60);

    /// Runs `gruv` with `args`, and fails the test if it takes longer than [`LIMIT`] or panics.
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

    /// The file each `attack5_` program starts in, for the programs that compile: the ones
    /// whose first line is not `// error: ..`.
    fn compiling_programs() -> Vec<PathBuf> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
        let mut found: Vec<PathBuf> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                let name = path.file_name().and_then(|name| name.to_str());
                name.is_some_and(|name| name.starts_with("attack5_"))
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
            .all(|letter| letter.is_alphanumeric() || letter == '_')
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

    /// What is wrong with the variables that `inspect` reports: each has to say what it owes and
    /// how it was disposed of, even when the answer is "nothing".
    fn variable_failures(report: &str, name: &str, tool: &str) -> Vec<String> {
        let Ok(json) = serde_json::from_str::<Value>(report) else {
            return vec![format!(
                "{name}: `gruv {tool}` did not write JSON: {report}"
            )];
        };
        let variables = json["variables"].as_array().cloned().unwrap_or_default();
        variables
            .iter()
            .flat_map(|variable| {
                let missing = missing_fields(variable);
                missing
                    .into_iter()
                    .map(|field| format!("{name}: `gruv {tool}` has no `{field}` in {variable}"))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// The fields that `variable` has to say and does not.
    fn missing_fields(variable: &Value) -> Vec<&'static str> {
        ["due", "due_after", "disposal"]
            .into_iter()
            .filter(|field| variable.get(field).is_none())
            .collect()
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
        let mut failures = Vec::new();
        for (args, tool) in runs {
            let output = gruv(args);
            let stderr = String::from_utf8_lossy(&output.stderr);
            // a generic item that nothing instantiates has no C, and `c --item` says so
            let unbuilt = tool.starts_with("c --item")
                && output.status.code() == Some(1)
                && stderr.contains("there is no function or struct called");
            if unbuilt {
                continue;
            }
            if !output.status.success() {
                failures.push(format!("{name}: `gruv {tool}` failed: {stderr}"));
            } else if tool.starts_with("inspect") {
                let stdout = String::from_utf8_lossy(&output.stdout);
                failures.extend(variable_failures(&stdout, &name.to_string(), &tool));
            }
        }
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
        assert!(programs.len() >= 80, "the attack programs were found");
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

    /// A program with four owners, one disposed of each way, and a line at its end.
    const DISPOSALS: &str = "\
raw {
    #include <stdlib.h>
}

raw alloc(n: @usize) @*c::void {
    return calloc(n, 1);
}

raw close(p: @*c::void) {
    free(p);
}

proc main() {
    let freed = alloc(4);
    let leaked = alloc(4);
    let moved = alloc(4);
    let owed = alloc(4);
    let count = 1;
    @freed.free();
    @leaked.leak();
    close(@moved);
    @owed.free();
}
";

    /// The line in [`DISPOSALS`] of the statement that frees `owed`.
    const LAST_LINE: usize = 22;

    /// The line in [`DISPOSALS`] of the statement that declares `count`, where the four owners
    /// are all still owned.
    const OWED_LINE: usize = 18;

    /// Asks `gruv inspect` about `source` at `line` and returns the variables it names.
    fn inspected(folder: &Path, source: &str, line: usize) -> Vec<Value> {
        let path = folder.join("disposals.gruv");
        fs::write(&path, source).unwrap();
        let mut args = arguments(&["inspect"], &path);
        args.push(line.to_string());
        let output = gruv(args);
        assert!(output.status.success(), "inspect worked on the program");
        let json: Value = serde_json::from_slice(&output.stdout).unwrap();
        json["variables"].as_array().cloned().unwrap_or_default()
    }

    /// The variable called `name` among `variables`.
    fn named<'variables>(variables: &'variables [Value], name: &str) -> &'variables Value {
        variables
            .iter()
            .find(|variable| variable["name"] == name)
            .unwrap_or_else(|| panic!("`inspect` names `{name}`"))
    }

    #[test]
    fn inspect_says_how_each_owner_was_disposed_of() {
        let folder = env::temp_dir().join(format!("gruv-attack5-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let variables = inspected(&folder, DISPOSALS, LAST_LINE);
        let disposal = |name: &str| named(&variables, name)["disposal"].clone();
        assert_eq!(disposal("freed"), "freed", "a free is a free");
        assert_eq!(disposal("leaked"), "leaked", "a leak is a leak");
        assert_eq!(disposal("moved"), "moved", "a move into a call is a move");
        assert_eq!(disposal("owed"), "freed", "the last statement frees it");
        assert!(disposal("count").is_null(), "a number is never disposed of");
        let before = inspected(&folder, DISPOSALS, OWED_LINE);
        let owes = |name: &str| named(&before, name)["due"]["state"].clone();
        assert_eq!(owes("freed"), "every_path", "an owner owes a disposal");
        assert_eq!(owes("count"), "no", "a number owes none");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn diff_says_when_a_free_becomes_a_leak() {
        let folder = env::temp_dir().join(format!("gruv-attack5-diff-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let before = folder.join("before.gruv");
        let after = folder.join("after.gruv");
        fs::write(&before, DISPOSALS).unwrap();
        fs::write(&after, DISPOSALS.replace("@owed.free()", "@owed.leak()")).unwrap();
        let output = gruv(vec![
            "diff".to_owned(),
            before.display().to_string(),
            after.display().to_string(),
        ]);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "diff worked on the programs");
        assert!(
            stdout.contains("leak_added"),
            "a new leak is reported: {stdout}"
        );
        fs::remove_dir_all(&folder).unwrap();
    }
}
