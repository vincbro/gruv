//! `gruv diff` and the `diff` tool: what a change did to the guarantees, through the command
//! and through the pipe an agent's client uses.

#![cfg(unix)]

#[cfg(test)]
mod tests {
    use std::{
        env, fs,
        io::{BufRead, BufReader, Write},
        path::{Path, PathBuf},
        process::{self, Command, Stdio},
    };

    use serde_json::{Value, json};

    fn gruv() -> Command {
        Command::new(env!("CARGO_BIN_EXE_gruv"))
    }

    /// A folder of its own for the files of one test.
    fn folder(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("gruv-diff-{name}-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn write(folder: &Path, name: &str, text: &str) -> PathBuf {
        let path = folder.join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn run(args: &[&Path]) -> (bool, String, String) {
        let output = gruv().arg("diff").args(args).output().unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn run_json(old: &Path, new: &Path) -> Value {
        let output = gruv()
            .args(["diff", "--json"])
            .args([old, new])
            .output()
            .unwrap();
        serde_json::from_slice(&output.stdout).unwrap()
    }

    const OLD: &str = "struct P { x: @i32 }

func add(a: @i32, b: @i32) @i32 {
    return a + b;
}

proc poke(p: &P) {
}

proc main() @i32 {
    return 0;
}
";

    const NEW: &str = "struct P { x: @mut i32 }

proc add(a: @i32, b: @i32) @i32 {
    return a.copy() + b.copy();
}

proc poke(p: &mut P) {
}

raw show(n: @i32) {
    printf(\"%d\\n\", n);
}

proc main() @i32 {
    return 0;
}
";

    #[test]
    fn the_command_lists_the_changes_one_to_a_line() {
        let dir = folder("text");
        let (old, new) = (write(&dir, "old.gruv", OLD), write(&dir, "new.gruv", NEW));
        let (ok, stdout, stderr) = run(&[&old, &new]);
        assert!(ok && stderr.is_empty(), "{stderr}");
        let lines: Vec<_> = stdout.lines().collect();
        assert_eq!(
            lines,
            [
                "new.gruv:1: signature_changed new::P: field `x`: `@mut` false -> true",
                "new.gruv:3: copy_added new::add: `.copy()` calls: 0 -> 2",
                "new.gruv:3: func_became_proc new::add: func -> proc",
                "new.gruv:7: param_changed new::poke: parameter 1: `&` P -> `&mut` P",
                "new.gruv:10: item_added new::show: raw function",
                "new.gruv:10: raw_added new::show: a raw function: its C is not checked",
            ],
            "{stdout}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    const OWNING_OLD: &str = "raw {
    #include <stdlib.h>
}

raw alloc(n: @usize) @*c::void {
    return malloc(n);
}

proc main() {
    let p = alloc(4);
    @p.free();
}
";

    #[test]
    fn a_free_that_became_a_leak_is_reported_and_undone() {
        let dir = folder("leak");
        let leaking = OWNING_OLD.replace("@p.free()", "@p.leak()");
        let freed = write(&dir, "freed.gruv", OWNING_OLD);
        let leaked = write(&dir, "leaked.gruv", &leaking);
        let (ok, stdout, stderr) = run(&[&freed, &leaked]);
        assert!(ok && stderr.is_empty(), "{stderr}");
        assert_eq!(
            stdout.lines().collect::<Vec<_>>(),
            ["leaked.gruv:9: leak_added leaked::main: `.leak()` calls: 0 -> 1"],
            "{stdout}"
        );
        let (_, back, _) = run(&[&leaked, &freed]);
        assert_eq!(
            back.lines().collect::<Vec<_>>(),
            ["freed.gruv:9: leak_removed freed::main: `.leak()` calls: 1 -> 0"],
            "{back}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_command_prints_the_same_as_json_with_a_flag() {
        let dir = folder("json");
        let (old, new) = (write(&dir, "old.gruv", OLD), write(&dir, "new.gruv", NEW));
        let report = run_json(&old, &new);
        assert_eq!(report["ok"], true);
        let kinds: Vec<_> = report["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|change| change["kind"].as_str().unwrap())
            .collect();
        assert_eq!(
            kinds,
            [
                "signature_changed",
                "copy_added",
                "func_became_proc",
                "param_changed",
                "item_added",
                "raw_added",
            ]
        );
        let first = &report["changes"][2];
        assert_eq!(first["item"], "new::add");
        assert_eq!(first["file"], "new.gruv");
        assert_eq!(first["line"], 3);
        assert_eq!(first["detail"], "func -> proc");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_generic_proc_is_one_item_however_often_it_is_called() {
        let dir = folder("generic");
        let old = "proc keep<T>(a: @T) @T {
    return @a;
}

proc main() @i32 {
    return keep(1);
}
";
        let new = "proc keep<T>(a: @T) @T {
    return @a;
}

proc main() @i32 {
    let b = keep(true);
    return keep(1);
}
";
        let (old, new) = (write(&dir, "old.gruv", old), write(&dir, "new.gruv", new));
        let (ok, stdout, stderr) = run(&[&old, &new]);
        assert!(ok && stderr.is_empty(), "{stderr}");
        assert_eq!(stdout.trim(), "no changes to the guarantees", "{stdout}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unchanged_code_gives_no_changes() {
        let dir = folder("same");
        let old = write(&dir, "old.gruv", OLD);
        let spaced = format!("// the same\n\n{}", OLD.replace("    ", "\t"));
        let new = write(&dir, "old2.gruv", &spaced);
        let (ok, stdout, _) = run(&[&old, &new]);
        assert!(ok);
        assert_eq!(stdout, "no changes to the guarantees\n");
        let (ok, stdout, _) = run(&[&old, &old]);
        assert!(ok && stdout == "no changes to the guarantees\n");
        assert_eq!(run_json(&old, &new)["changes"], json!([]));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_program_with_errors_gets_its_errors_and_no_diff() {
        let dir = folder("broken");
        let good = write(&dir, "good.gruv", OLD);
        let bad = write(&dir, "bad.gruv", "proc main() { let x: @i32 = true; }\n");
        for (old, new) in [(&good, &bad), (&bad, &good)] {
            let (ok, stdout, stderr) = run(&[old, new]);
            assert!(!ok && stdout.is_empty());
            assert!(stderr.contains("error[E0312]"), "{stderr}");
            let report = run_json(old, new);
            assert_eq!(report["ok"], false);
            assert!(report.get("changes").is_none());
        }
        let (ok, _, stderr) = run(&[&good, &dir.join("missing.gruv")]);
        assert!(!ok && !stderr.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The entry file of each program in `tests/programs/`.
    fn programs() -> Vec<PathBuf> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
        let mut found: Vec<_> = fs::read_dir(folder)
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

    #[test]
    fn a_program_compared_with_itself_has_no_changes() {
        let mut checked = 0;
        for program in programs() {
            let output = gruv()
                .arg("diff")
                .args([&program, &program])
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            if output.status.success() {
                assert_eq!(
                    stdout,
                    "no changes to the guarantees\n",
                    "{}",
                    program.display()
                );
                checked += 1;
                continue;
            }
            let check = gruv().arg("check").arg(&program).output().unwrap();
            assert!(
                !check.status.success(),
                "diff failed on a program that checks: {}\n{}",
                program.display(),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        assert!(checked >= 100, "only {checked} programs check");
    }

    /// The kind that says the same of the change undone.
    fn opposite(kind: &str) -> &str {
        match kind {
            "raw_added" => "raw_removed",
            "raw_removed" => "raw_added",
            "copy_added" => "copy_removed",
            "copy_removed" => "copy_added",
            "freeze_added" => "freeze_removed",
            "freeze_removed" => "freeze_added",
            "leak_added" => "leak_removed",
            "leak_removed" => "leak_added",
            "try_added" => "try_removed",
            "try_removed" => "try_added",
            "func_became_proc" => "proc_became_func",
            "proc_became_func" => "func_became_proc",
            "item_added" => "item_removed",
            "item_removed" => "item_added",
            other => other,
        }
    }

    /// The kind and name of each change, without the module that is the name of the file.
    fn shapes(report: &Value) -> Vec<(String, String)> {
        let mut found: Vec<_> = report["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|change| {
                let item = change["item"].as_str().unwrap();
                let name = item.split_once("::").unwrap().1;
                (change["kind"].as_str().unwrap().to_owned(), name.to_owned())
            })
            .collect();
        found.sort();
        found
    }

    #[test]
    fn a_change_and_its_undoing_are_opposites() {
        let dir = folder("opposite");
        let (old, new) = (write(&dir, "old.gruv", OLD), write(&dir, "new.gruv", NEW));
        let mut forth: Vec<_> = shapes(&run_json(&old, &new))
            .into_iter()
            .map(|(kind, name)| (opposite(&kind).to_owned(), name))
            .collect();
        forth.sort();
        let back = shapes(&run_json(&new, &old));
        assert_eq!(forth.len(), 6);
        assert_eq!(forth, back);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Sends each message on its own line, closes the input and returns the answers.
    fn session(messages: &[Value]) -> Vec<Value> {
        let mut child = gruv()
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        for message in messages {
            writeln!(stdin, "{message}").unwrap();
        }
        drop(stdin);
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let answers = stdout
            .lines()
            .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
            .collect();
        assert!(child.wait().unwrap().success());
        answers
    }

    fn call(id: u32, arguments: &Value) -> Value {
        json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": "diff", "arguments": arguments},
        })
    }

    fn report(answer: &Value) -> Value {
        assert_eq!(answer["result"]["isError"], false, "{answer}");
        serde_json::from_str(answer["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn the_tool_takes_source_with_imports_or_paths() {
        let dir = folder("tool");
        let (old, new) = (write(&dir, "old.gruv", OLD), write(&dir, "new.gruv", NEW));
        let util_old = "pub func one() @i32 { return 1; }";
        let util_new = "pub proc one() @i32 { return 1; }";
        let main = "import util;\nproc main() @i32 { return util::one(); }\n";
        let answers = session(&[
            call(
                1,
                &json!({
                    "old": {"source": main, "imports": [{"name": "util", "text": util_old}]},
                    "new": {"source": main, "imports": [{"name": "util", "text": util_new}]},
                }),
            ),
            call(2, &json!({"old_path": old, "new_path": new})),
            call(
                3,
                &json!({"old": {"source": OLD, "name": "app"}, "new_path": old}),
            ),
            call(
                4,
                &json!({"old": {"source": "proc main() { let x: @i32 = true; }"}, "new": {"source": OLD}}),
            ),
        ]);
        let first = report(&answers[0]);
        assert_eq!(first["ok"], true);
        assert_eq!(first["changes"].as_array().unwrap().len(), 1);
        assert_eq!(first["changes"][0]["kind"], "func_became_proc");
        assert_eq!(first["changes"][0]["item"], "util::one");
        assert_eq!(first["changes"][0]["file"], "util.gruv");
        assert_eq!(first["changes"][0]["line"], 1);
        let second = report(&answers[1]);
        assert_eq!(second["changes"].as_array().unwrap().len(), 6);
        assert_eq!(second["changes"], run_json(&old, &new)["changes"]);
        // the module name of `source` is its `name`, and the path's is its file name
        let third = report(&answers[2]);
        assert_eq!(third["changes"], json!([]));
        let fourth = report(&answers[3]);
        assert_eq!(fourth["ok"], false);
        assert_eq!(fourth["errors"][0]["code"], "E0312");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_tool_is_listed_and_refuses_what_it_cannot_read() {
        let answers = session(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            call(2, &json!({})),
            call(3, &json!({"old": {"source": OLD}})),
            call(
                4,
                &json!({"old": {"source": OLD}, "old_path": "x.gruv", "new_path": "y"}),
            ),
            call(5, &json!({"old": 3, "new": {"source": OLD}})),
        ]);
        let tools = answers[0]["result"]["tools"].as_array().unwrap();
        let diff = tools.iter().find(|tool| tool["name"] == "diff").unwrap();
        assert!(diff["inputSchema"]["properties"]["old"].is_object());
        assert!(diff["inputSchema"]["properties"]["new_path"].is_object());
        for (answer, said) in [
            (&answers[1], "give `old`"),
            (&answers[2], "give `new`"),
            (&answers[3], "not both"),
            (&answers[4], "`old` has to be"),
        ] {
            assert_eq!(answer["result"]["isError"], true, "{answer}");
            let text = answer["result"]["content"][0]["text"].as_str().unwrap();
            assert!(text.contains(said), "{text}");
        }
    }
}
