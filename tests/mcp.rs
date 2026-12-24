//! `gruv mcp` driven through pipes the way an agent's client does, and the tools as commands.

#![cfg(unix)]

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        path::Path,
        process::{Command, Stdio},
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
        let source = "proc main() i32 {\n    let a = 3;\n    let b = a;\n    return a.copy();\n}\n";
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
        assert_eq!(names, ["learn", "search", "check", "explain"]);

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
                      proc eat(p: @P) i32 { return p.x.copy(); }\n\
                      proc main() i32 {\n    let p = P { x: 1 };\n    let a = eat(@p);\n    return p.x.copy();\n}\n";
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

    #[test]
    fn check_prints_json_on_request() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs/no_main.gruv");
        let (ok, stdout, _) = run(&["check", "--json", file.to_str().unwrap()]);
        assert!(!ok);
        let report: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(report["errors"][0]["code"], "E0301");
    }
}
