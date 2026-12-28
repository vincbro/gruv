//! `gruv mcp` driven through pipes the way an agent's client does, and the tools as commands.

#![cfg(unix)]

#[cfg(test)]
mod tests {
    use std::{
        env, fs,
        io::{BufRead, BufReader, Write},
        path::Path,
        process::{self, Command, Stdio},
    };

    use serde_json::{Value, json};

    fn gruv() -> Command {
        Command::new(env!("CARGO_BIN_EXE_gruv"))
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

    fn request(id: u32, method: &str, params: &Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
    }

    fn call(id: u32, tool: &str, arguments: &Value) -> Value {
        request(
            id,
            "tools/call",
            &json!({"name": tool, "arguments": arguments}),
        )
    }

    fn text(answer: &Value) -> &str {
        assert_eq!(answer["result"]["isError"], false, "{answer}");
        answer["result"]["content"][0]["text"].as_str().unwrap()
    }

    #[test]
    fn a_client_can_initialize_list_and_call_every_tool() {
        let source =
            "proc main() @i32 {\n    let a = 3;\n    let b = a;\n    return a.copy();\n}\n";
        let answers = session(&[
            request(
                1,
                "initialize",
                &json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "test", "version": "0"},
                }),
            ),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            request(2, "ping", &json!({})),
            request(3, "tools/list", &json!({})),
            call(4, "learn", &json!({})),
            call(5, "learn", &json!({"topic": "borrows"})),
            call(6, "search", &json!({"query": "moved in a loop"})),
            call(7, "check", &json!({"source": source})),
            call(8, "explain", &json!({"code": "E0344"})),
        ]);
        assert_eq!(answers.len(), 8, "the notification gets no answer");
        let ids: Vec<_> = answers
            .iter()
            .map(|answer| answer["id"].as_u64().unwrap())
            .collect();
        assert_eq!(ids, [1, 2, 3, 4, 5, 6, 7, 8]);

        let init = &answers[0]["result"];
        assert_eq!(init["protocolVersion"], "2025-06-18");
        assert!(init["capabilities"]["tools"].is_object());
        assert!(
            init["instructions"]
                .as_str()
                .unwrap()
                .contains("`learn` tool first")
        );
        assert_eq!(answers[1]["result"], json!({}));

        let tools = answers[2]["result"]["tools"].as_array().unwrap();
        let names: Vec<_> = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "learn",
                "search",
                "check",
                "explain",
                "c",
                "signature",
                "inspect",
                "diff"
            ]
        );

        assert!(text(&answers[3]).contains("## Topics"));
        assert!(text(&answers[4]).starts_with("## 8. Lending with"));
        assert!(text(&answers[5]).contains("learn topic=moves"));
        let report: Value = serde_json::from_str(text(&answers[6])).unwrap();
        assert_eq!(report["errors"][0]["code"], "E0341");
        assert_eq!(report["errors"][0]["at"]["line"], 3);
        assert!(text(&answers[7]).contains("Wrong:"));
    }

    #[test]
    fn a_use_after_move_reports_where_the_value_moved() {
        let source = "struct P { x: @i32, }\n\
                      proc eat(p: @P) @i32 { return p.x.copy(); }\n\
                      proc main() @i32 {\n    let p = P { x: 1 };\n    let a = eat(@p);\n    return p.x.copy();\n}\n";
        let answers = session(&[call(1, "check", &json!({"source": source}))]);
        let report: Value = serde_json::from_str(text(&answers[0])).unwrap();
        let error = &report["errors"][0];
        assert_eq!(error["code"], "E0344");
        assert_eq!(error["chain"][0]["at"]["line"], 5);
        assert!(
            error["chain"][0]["note"]
                .as_str()
                .unwrap()
                .contains("moved")
        );
    }

    #[test]
    fn a_tool_that_fails_says_why_and_the_session_goes_on() {
        let answers = session(&[
            call(1, "learn", &json!({"topic": "zzz"})),
            call(2, "nope", &json!({})),
            call(3, "ping", &json!({})),
            request(4, "ping", &json!({})),
        ]);
        assert_eq!(answers[0]["result"]["isError"], true);
        assert!(
            answers[0]["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("borrows")
        );
        assert!(answers[1]["error"].is_object());
        assert!(answers[2]["error"].is_object());
        assert_eq!(answers[3]["result"], json!({}));
    }

    fn run(args: &[&str]) -> (bool, String, String) {
        let output = gruv().args(args).output().unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    #[test]
    fn the_tools_are_commands() {
        let (ok, learn, _) = run(&["learn"]);
        assert!(ok && learn.contains("## Topics"));
        let (ok, topic, _) = run(&["learn", "moves"]);
        assert!(ok && topic.starts_with("## 9. "));
        let (ok, found, _) = run(&["search", "&mut", "write"]);
        assert!(ok && found.contains("[learn topic="), "{found}");
        let (ok, explained, _) = run(&["explain", "E0344"]);
        assert!(ok && explained.contains("Right:"), "{explained}");
        let (ok, _, stderr) = run(&["explain", "E9999"]);
        assert!(!ok && stderr.contains("there is no error code"), "{stderr}");
    }

    const SHAPES: &str = "struct Counter { n: @mut u32 }

proc bump(c: &mut Counter, by: @u32) {
    c.n = c.n + by;
}

raw show(n: @i32) {
    printf(\"%d\\n\", n);
}

proc main() @i32 {
    return 0;
}
";

    #[test]
    fn a_client_can_ask_for_c_and_signatures() {
        let broken = "proc main() { let x: @i32 = true; }";
        let answers = session(&[
            call(1, "c", &json!({"source": SHAPES, "item": "bump"})),
            call(2, "c", &json!({"source": SHAPES, "lines": "7-9"})),
            call(3, "c", &json!({"source": broken})),
            call(4, "signature", &json!({"source": SHAPES})),
            call(5, "signature", &json!({"source": SHAPES, "name": "show"})),
            call(6, "signature", &json!({"source": broken})),
        ]);
        let parsed =
            |index: usize| -> Value { serde_json::from_str(text(&answers[index])).unwrap() };
        let bump = parsed(0);
        assert_eq!(bump["parts"][0]["gruv"]["first"], 3);
        assert_eq!(bump["parts"][0]["gruv"]["last"], 5);
        assert!(
            bump["c"]
                .as_str()
                .unwrap()
                .starts_with("// from main.gruv:3-5\n")
        );
        let raw = parsed(1);
        assert_eq!(raw["parts"][0]["kind"], "proc");
        assert_eq!(raw["parts"][0]["name"], "show");
        let errors = parsed(2);
        assert_eq!(errors["ok"], false);
        assert_eq!(errors["errors"][0]["code"], "E0312");
        assert!(errors.get("c").is_none());
        let all = parsed(3);
        let names: Vec<_> = all["procs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|proc| proc["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["bump", "show", "main"]);
        assert_eq!(all["procs"][0]["params"][0]["mark"], "&mut");
        assert_eq!(all["procs"][0]["method_of"], "Counter");
        assert_eq!(all["procs"][1]["raw"], true);
        assert_eq!(all["structs"][0]["fields"][0]["held"], "mut");
        assert_eq!(parsed(4)["procs"][0]["returns"], Value::Null);
        assert_eq!(parsed(5)["errors"][0]["code"], "E0312");
    }

    const FROZEN: &str = "struct P { x: @i32, y: @i32, }
P has Copy;

func total(p: #P) @i32 {
    return p.x + p.y;
}

proc main() @i32 {
    let a = #P { x: 3, y: 4 };
    return total(a);
}
";

    const GENERIC: &str = "\
struct Pair<A, B> {
    first: A,
    second: B,
}

enum Opt<T> {
    Some(T),
    None,
}

proc wrap<A, B>(a: @A, b: @B) @Pair<A, B> {
    return Pair { first: @a, second: @b };
}

proc main() @i32 {
    let p = wrap(1, true);
    return 0;
}
";

    #[test]
    fn generic_items_are_reported_with_their_type_parameters() {
        let answers = session(&[
            call(1, "signature", &json!({"source": GENERIC})),
            call(2, "c", &json!({"source": GENERIC, "item": "wrap"})),
            call(3, "inspect", &json!({"source": GENERIC, "name": "wrap"})),
        ]);
        let signature: Value = serde_json::from_str(text(&answers[0])).unwrap();
        let names: Vec<_> = signature["procs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|proc| proc["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["wrap", "main"], "an instance is not listed");
        assert_eq!(signature["procs"][0]["generics"], json!(["A", "B"]));
        assert_eq!(signature["procs"][1]["generics"], json!([]));
        assert_eq!(signature["structs"][0]["generics"], json!(["A", "B"]));
        assert_eq!(signature["enums"][0]["generics"], json!(["T"]));
        assert!(text(&answers[1]).contains("g_main__wrap_Li32_bool_R"));
        let inspect: Value = serde_json::from_str(text(&answers[2])).unwrap();
        assert_eq!(inspect["procs"].as_array().unwrap().len(), 1);
        assert_eq!(inspect["procs"][0]["generics"], json!(["A", "B"]));
    }

    #[test]
    fn a_frozen_value_is_reported_as_frozen() {
        let answers = session(&[
            call(1, "signature", &json!({"source": FROZEN, "name": "total"})),
            call(2, "inspect", &json!({"source": FROZEN, "line": 10})),
        ]);
        let signature: Value = serde_json::from_str(text(&answers[0])).unwrap();
        let param = &signature["procs"][0]["params"][0];
        assert_eq!(param["how"], "frozen");
        assert_eq!(param["mark"], "#");
        let inspect: Value = serde_json::from_str(text(&answers[1])).unwrap();
        let frozen = &inspect["variables"][0];
        assert_eq!(frozen["name"], "a");
        assert_eq!(frozen["how"], "frozen");
        assert_eq!(frozen["writable"], false);
    }

    #[test]
    fn c_and_signature_work_on_a_path() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/fib.gruv");
        let path = file.to_str().unwrap();
        let answers = session(&[
            call(1, "c", &json!({"path": path, "item": "main"})),
            call(2, "signature", &json!({"path": path, "name": "main"})),
        ]);
        let c: Value = serde_json::from_str(text(&answers[0])).unwrap();
        assert_eq!(c["parts"][0]["gruv"]["file"], "fib.gruv");
        let signature: Value = serde_json::from_str(text(&answers[1])).unwrap();
        assert_eq!(signature["procs"][0]["file"], "fib.gruv");
    }

    #[test]
    fn c_and_signature_are_commands() {
        let folder = env::temp_dir().join(format!("gruv-mcp-tools-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("main.gruv");
        fs::write(&file, SHAPES).unwrap();
        let path = file.to_str().unwrap();

        let (ok, stdout, stderr) = run(&["c", "--json", "--item", "bump", path]);
        assert!(ok, "{stderr}");
        let c: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(c["parts"][0]["name"], "bump");
        let (ok, plain, _) = run(&["c", "--item", "bump", path]);
        assert!(
            ok && plain.starts_with("// from main.gruv:3-5\n"),
            "{plain}"
        );

        let (ok, stdout, stderr) = run(&["signature", path]);
        assert!(ok, "{stderr}");
        let all: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(all["procs"].as_array().unwrap().len(), 3);
        let (ok, stdout, _) = run(&["signature", path, "show"]);
        let one: Value = serde_json::from_str(&stdout).unwrap();
        assert!(ok && one["procs"][0]["raw"] == true, "{stdout}");
        let (ok, _, stderr) = run(&["signature", path, "nope"]);
        assert!(!ok && stderr.contains("error[E0009]"), "{stderr}");

        fs::write(&file, "proc main() { let x: @i32 = true; }").unwrap();
        let (ok, stdout, stderr) = run(&["signature", path]);
        assert!(
            !ok && stdout.is_empty() && stderr.contains("error[E0312]"),
            "{stderr}"
        );
        let (ok, stdout, _) = run(&["c", "--json", path]);
        let report: Value = serde_json::from_str(&stdout).unwrap();
        assert!(!ok && report["errors"][0]["code"] == "E0312");
        fs::remove_dir_all(&folder).unwrap();
    }

    const MOVES: &str = "struct P { x: @i32 }

proc eat(p: @P) {
}

proc main() {
    let a = P { x: 1 };
    if true {
        eat(@a);
    }
    let n = 1;
}
";

    #[test]
    fn a_client_can_inspect_a_line_and_a_name() {
        let answers = session(&[
            call(1, "inspect", &json!({"source": MOVES, "line": 11})),
            call(2, "inspect", &json!({"source": MOVES, "name": "eat"})),
            call(
                3,
                "inspect",
                &json!({"source": "proc main() { let x: @i32 = true; }", "line": 1}),
            ),
        ]);
        let parsed =
            |index: usize| -> Value { serde_json::from_str(text(&answers[index])).unwrap() };
        let line = parsed(0);
        assert_eq!(line["variables"][0]["moved"]["state"], "some_path");
        assert_eq!(line["variables"][0]["moved"]["at"]["line"], 9);
        assert_eq!(line["variables"][0]["owner"], "moved on some path");
        assert_eq!(parsed(1)["procs"][0]["called_by"], json!(["main::main"]));
        assert_eq!(parsed(2)["errors"][0]["code"], "E0312");
    }

    #[test]
    fn inspect_is_a_command() {
        let folder = env::temp_dir().join(format!("gruv-mcp-inspect-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("main.gruv");
        fs::write(&file, MOVES).unwrap();
        let path = file.to_str().unwrap();

        let (ok, stdout, stderr) = run(&["inspect", path, "11"]);
        assert!(ok, "{stderr}");
        let line: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(line["variables"][0]["moved"]["state"], "some_path");
        let (ok, stdout, _) = run(&["inspect", path, "11:5"]);
        assert!(ok && stdout.contains("\"statement\""), "{stdout}");
        let (ok, stdout, _) = run(&["inspect", path, "--name", "main"]);
        let named: Value = serde_json::from_str(&stdout).unwrap();
        assert!(
            ok && named["procs"][0]["calls"] == json!(["main::eat"]),
            "{stdout}"
        );
        let (ok, _, stderr) = run(&["inspect", path, "--name", "nope"]);
        assert!(!ok && stderr.contains("error[E0009]"), "{stderr}");
        let (ok, _, stderr) = run(&["inspect", path]);
        assert!(!ok && stderr.contains("<POSITION>"), "{stderr}");
        let (ok, _, stderr) = run(&["inspect", path, "0"]);
        assert!(!ok && stderr.contains("not a line"), "{stderr}");

        fs::write(&file, "proc main() {\n    let x: @i32 = true;\n}\n").unwrap();
        let (ok, stdout, stderr) = run(&["inspect", path, "2"]);
        assert!(
            !ok && stdout.is_empty() && stderr.contains("error[E0312]"),
            "{stderr}"
        );
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn check_prints_json_on_request() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs/no_main.gruv");
        let (ok, stdout, _) = run(&["check", "--json", file.to_str().unwrap()]);
        assert!(!ok);
        let report: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(report["errors"][0]["code"], "E0301");
    }
}
