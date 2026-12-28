//! The tools given input that is broken, huge or odd: `gruv mcp`, `gruv lsp` and the commands
//! `check`, `c` and `signature`.
//!
//! Each one has to answer, or fail with a message, and never panic or hang. Every exchange has
//! a time limit, so a tool that hangs fails its test instead of the whole run.

#![cfg(unix)]

#[cfg(test)]
mod tests {
    use std::{
        env,
        ffi::OsStr,
        fs,
        io::{Read, Write},
        os::unix::ffi::OsStrExt,
        path::{Path, PathBuf},
        process::{self, Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    use serde_json::{Value, json};

    const LIMIT: Duration = Duration::from_secs(60);

    /// What a run of `gruv` wrote, and how it ended.
    struct Exchange {
        code: Option<i32>,
        stdout: Vec<u8>,
        stderr: String,
    }

    /// Runs `gruv` with `args`, writes `input` to it, closes its input, and waits for it for
    /// at most [`LIMIT`].
    fn exchange(args: &[&OsStr], input: Vec<u8>) -> Exchange {
        let mut child = Command::new(env!("CARGO_BIN_EXE_gruv"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        // the tool may stop reading before the end of the input, and then the write fails
        let writer = thread::spawn(move || stdin.write_all(&input).ok());
        let stdout_reader = thread::spawn(move || {
            let mut bytes = Vec::new();
            stdout.read_to_end(&mut bytes).unwrap();
            bytes
        });
        let stderr_reader = thread::spawn(move || {
            let mut bytes = Vec::new();
            stderr.read_to_end(&mut bytes).unwrap();
            bytes
        });
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if start.elapsed() > LIMIT {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("`gruv {args:?}` did not end within {LIMIT:?}");
            }
            thread::sleep(Duration::from_millis(10));
        };
        writer.join().unwrap();
        let stderr = String::from_utf8_lossy(&stderr_reader.join().unwrap()).into_owned();
        assert!(!stderr.contains("panicked"), "the tool panicked: {stderr}");
        Exchange {
            code: status.code(),
            stdout: stdout_reader.join().unwrap(),
            stderr,
        }
    }

    fn folder(name: &str) -> PathBuf {
        let folder =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("robust-{name}-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    // ----- gruv mcp -----

    /// The answers to `input`, one JSON message per line, and how the server ended.
    fn mcp(input: Vec<u8>) -> (Vec<Value>, Exchange) {
        let run = exchange(&[OsStr::new("mcp")], input);
        let answers = run
            .stdout
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).unwrap())
            .collect();
        (answers, run)
    }

    fn as_lines(messages: &[Value]) -> Vec<u8> {
        messages
            .iter()
            .flat_map(|message| format!("{message}\n").into_bytes())
            .collect()
    }

    fn ping(id: u32) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "ping"})
    }

    fn call(id: u32, tool: &str, arguments: &Value) -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": tool, "arguments": arguments},
        })
    }

    /// Whether the answer says that the request did not work: a protocol error, or a tool that
    /// reports an error.
    fn refused(answer: &Value) -> bool {
        answer["error"].is_object() || answer["result"]["isError"] == true
    }

    #[test]
    fn mcp_answers_malformed_json_and_goes_on() {
        let mut input = b"not json\n{\"jsonrpc\": \"2.0\", \"id\": 1, \"meth\n".to_vec();
        input.extend(as_lines(&[ping(2)]));
        let (answers, run) = mcp(input);
        assert_eq!(answers.len(), 3, "{answers:?}");
        assert_eq!(answers[0]["error"]["code"], -32700);
        assert_eq!(answers[0]["id"], Value::Null);
        assert_eq!(answers[1]["error"]["code"], -32700);
        assert_eq!(answers[2]["result"], json!({}), "the session went on");
        assert_eq!(run.code, Some(0));
    }

    #[test]
    fn mcp_ends_cleanly_on_empty_input_and_blank_lines() {
        let (answers, run) = mcp(Vec::new());
        assert!(answers.is_empty() && run.code == Some(0), "{}", run.stderr);
        let (answers, run) = mcp(b"\n\n   \n\r\n".to_vec());
        assert!(answers.is_empty() && run.code == Some(0), "{}", run.stderr);
    }

    #[test]
    fn mcp_ends_without_a_newline_on_the_last_message() {
        let (answers, run) = mcp(br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#.to_vec());
        assert_eq!(answers[0]["result"], json!({}));
        assert_eq!(run.code, Some(0));
    }

    #[test]
    fn mcp_refuses_unknown_methods_and_ignores_unknown_notifications() {
        let (answers, _) = mcp(as_lines(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "nothing/here"}),
            json!({"jsonrpc": "2.0", "method": "nothing/here"}),
            json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 9}}),
            ping(2),
        ]));
        assert_eq!(answers.len(), 2, "a notification gets no answer");
        assert_eq!(answers[0]["error"]["code"], -32601);
        assert_eq!(answers[1]["id"], 2);
    }

    #[test]
    fn mcp_refuses_what_is_not_a_request() {
        let (answers, _) = mcp(as_lines(&[
            json!([1, 2]),
            json!([ping(1)]),
            json!(5),
            json!("ping"),
            json!(null),
            json!({"jsonrpc": "2.0", "id": 1, "method": 5}),
            json!({"jsonrpc": "2.0", "id": 2}),
            ping(3),
        ]));
        assert_eq!(answers.len(), 8, "{answers:?}");
        for answer in &answers[..7] {
            assert!(answer["error"].is_object(), "{answer}");
        }
        assert_eq!(answers[7]["result"], json!({}));
    }

    #[test]
    fn mcp_answers_with_the_id_it_was_given() {
        let (answers, _) = mcp(as_lines(&[
            json!({"jsonrpc": "2.0", "id": "abc", "method": "ping"}),
            json!({"jsonrpc": "2.0", "id": 4_000_000_000_u64, "method": "ping"}),
            json!({"jsonrpc": "2.0", "id": -1, "method": "ping"}),
            json!({"jsonrpc": "2.0", "id": 1.5, "method": "ping"}),
            json!({"jsonrpc": "2.0", "id": null, "method": "ping"}),
        ]));
        let ids: Vec<_> = answers.iter().map(|answer| answer["id"].clone()).collect();
        assert_eq!(
            ids,
            [
                json!("abc"),
                json!(4_000_000_000_u64),
                json!(-1),
                json!(1.5),
                Value::Null
            ]
        );
    }

    #[test]
    fn mcp_answers_a_tool_call_before_initialize() {
        let (answers, _) = mcp(as_lines(&[
            call(1, "learn", &json!({})),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        ]));
        assert_eq!(answers[0]["result"]["isError"], false, "{}", answers[0]);
        assert!(answers[1]["result"]["tools"].is_array());
    }

    #[test]
    fn mcp_refuses_tool_calls_with_missing_and_wrong_typed_arguments() {
        let calls = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": "check"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": []}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {}}),
            json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": 7}}),
            json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "nope"}}),
            call(7, "check", &json!({})),
            call(8, "check", &Value::Null),
            call(9, "check", &json!([])),
            call(10, "check", &json!("proc main() {}")),
            call(11, "check", &json!({"source": 5})),
            call(12, "check", &json!({"source": null})),
            call(13, "check", &json!({"source": ["proc main() {}"]})),
            call(14, "check", &json!({"path": 5})),
            call(15, "check", &json!({"path": ""})),
            call(16, "check", &json!({"path": "/"})),
            call(17, "c", &json!({"source": "proc main() {}", "item": 5})),
            call(18, "c", &json!({"source": "proc main() {}", "lines": 5})),
            call(
                19,
                "c",
                &json!({"source": "proc main() {}", "lines": "x-y"}),
            ),
            call(20, "c", &json!({"source": "proc main() {}", "lines": "0"})),
            call(21, "c", &json!({"source": "proc main() {}", "lines": "-1"})),
            call(
                22,
                "c",
                &json!({"source": "proc main() {}", "lines": "5-2"}),
            ),
            call(
                24,
                "c",
                &json!({"source": "proc main() {}", "lines": "99999999999999999999"}),
            ),
            call(
                25,
                "signature",
                &json!({"source": "proc main() {}", "name": 5}),
            ),
            call(27, "explain", &json!({})),
            call(28, "explain", &json!({"code": 344})),
            call(29, "explain", &json!({"code": "E9999"})),
            call(30, "explain", &json!({"code": ""})),
            call(31, "learn", &json!({"topic": 5})),
            call(32, "learn", &json!({"topic": ""})),
            call(33, "search", &json!({})),
            call(34, "search", &json!({"query": 5})),
        ];
        let (answers, run) = mcp(as_lines(&calls));
        assert_eq!(answers.len(), calls.len(), "{}", run.stderr);
        for (call, answer) in calls.iter().zip(&answers) {
            assert!(refused(answer), "{call} was not refused: {answer}");
            assert_eq!(answer["id"], call["id"]);
        }
    }

    #[test]
    fn mcp_takes_a_search_for_nothing_and_extra_arguments() {
        let (answers, _) = mcp(as_lines(&[
            call(1, "search", &json!({"query": ""})),
            call(2, "learn", &json!({"unknown": 1, "topic": "moves"})),
            call(
                3,
                "check",
                &json!({"source": "proc main() {}", "extra": [1, 2]}),
            ),
            ping(4),
        ]));
        assert_eq!(answers.len(), 4);
        assert_eq!(answers[1]["result"]["isError"], false, "{}", answers[1]);
        assert_eq!(answers[2]["result"]["isError"], false, "{}", answers[2]);
    }

    #[test]
    fn mcp_check_c_and_signature_on_broken_empty_and_odd_source() {
        let sources = [
            "",
            "\n",
            "   \t\r\n",
            "proc",
            "proc main(",
            "proc main() {",
            "}}}}",
            "proc main() { let x = ; }",
            "proc main() { let x: @i32 = true; }",
            "struct { }",
            "struct S { a: @i32, a: @i32, }",
            "proc main() { while true { break; } continue; }",
            "import nothere;\nproc main() {}\n",
            "import main;\nproc main() {}\n",
            "import ;",
            "raw {\n#include <nope.h>\n}\nproc main() {}\n",
            "raw {",
            "proc main() { let s = \"abc; }",
            "proc main() {}\0\0",
            "\u{feff}proc main() {}",
            "proc main() { let s = \"😀\"; let é = 1; }",
            "proc main() {}\r\nproc main() {}\r\n",
            "// exit: 5\n",
        ];
        for tool in ["check", "c", "signature"] {
            let calls: Vec<Value> = sources
                .iter()
                .zip(1..)
                .map(|(source, id)| call(id, tool, &json!({"source": source})))
                .chain([ping(1000)])
                .collect();
            let (answers, run) = mcp(as_lines(&calls));
            assert_eq!(answers.len(), calls.len(), "{tool}: {}", run.stderr);
            for (source, answer) in sources.iter().zip(&answers) {
                let text = answer["result"]["content"][0]["text"].as_str();
                assert!(text.is_some(), "{tool} on {source:?}: {answer}");
            }
            assert_eq!(answers[sources.len()]["result"], json!({}), "alive after");
            assert_eq!(run.code, Some(0));
        }
    }

    #[test]
    fn mcp_check_on_a_path_that_is_missing_a_folder_or_imports_nothing() {
        let folder = folder("mcp-paths");
        fs::write(
            folder.join("main.gruv"),
            "import nothere;\nproc main() {}\n",
        )
        .unwrap();
        fs::write(
            folder.join("loop_a.gruv"),
            "import loop_b;\nproc main() {}\n",
        )
        .unwrap();
        fs::write(
            folder.join("loop_b.gruv"),
            "import loop_a;\npub proc f() {}\n",
        )
        .unwrap();
        let named = |name: &str| json!({"path": folder.join(name).to_str().unwrap()});
        let (answers, _) = mcp(as_lines(&[
            call(1, "check", &named("main.gruv")),
            call(2, "check", &named("loop_a.gruv")),
            call(3, "check", &named("absent.gruv")),
            call(4, "check", &json!({"path": folder.to_str().unwrap()})),
            call(5, "signature", &named("main.gruv")),
            call(6, "c", &named("loop_a.gruv")),
        ]));
        assert_eq!(answers.len(), 6);
        let report = |index: usize| -> Value {
            let text = answers[index]["result"]["content"][0]["text"].as_str();
            serde_json::from_str(text.unwrap()).unwrap()
        };
        assert_eq!(report(0)["errors"][0]["code"], "E0003");
        assert_eq!(report(1)["ok"], true, "files may import each other");
        assert!(refused(&answers[2]) && refused(&answers[3]));
        assert_eq!(report(4)["errors"][0]["code"], "E0003");
        assert_eq!(answers[5]["result"]["isError"], false, "{}", answers[5]);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn mcp_takes_huge_inputs() {
        let spaces = " ".repeat(5_000_000);
        let long_line = format!("proc main() {{ let x = 1; }}{spaces}\n");
        let many = "proc main() {}\n".repeat(100_000);
        let deep = format!(
            "proc main() @i32 {{ return {}1{}; }}",
            "(".repeat(200_000),
            ")".repeat(200_000)
        );
        let blocks = format!(
            "proc main() {{ {}{} }}",
            "if true { ".repeat(100_000),
            "} ".repeat(100_000)
        );
        let (answers, run) = mcp(as_lines(&[
            call(1, "check", &json!({"source": long_line})),
            call(2, "check", &json!({"source": many})),
            call(3, "check", &json!({"source": deep})),
            call(4, "c", &json!({"source": blocks})),
            call(5, "signature", &json!({"source": deep})),
            call(6, "search", &json!({"query": "x ".repeat(1000)})),
            call(7, "learn", &json!({"topic": "x".repeat(1_000_000)})),
            call(8, "explain", &json!({"code": "E".repeat(1_000_000)})),
            ping(9),
        ]));
        assert_eq!(answers.len(), 9, "{}", run.stderr);
        let text = |index: usize| answers[index]["result"]["content"][0]["text"].as_str();
        assert!(
            text(0).unwrap().contains("\"ok\": true"),
            "a long line is fine"
        );
        assert!(text(1).unwrap().contains("E0"), "duplicates are reported");
        assert!(text(2).unwrap().contains("E0203"), "too deep is an error");
        assert!(text(3).unwrap().contains("E0203"));
        assert!(text(4).unwrap().contains("E0203"));
        assert_eq!(answers[8]["result"], json!({}));
        for answer in &answers[5..8] {
            assert!(answer["result"].is_object(), "{}", answer.to_string().len());
        }
    }

    #[test]
    fn mcp_takes_an_unterminated_huge_line_and_ends() {
        let (answers, run) = mcp(vec![b'{'; 10_000_000]);
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0]["error"]["code"], -32700);
        assert_eq!(run.code, Some(0));
    }

    #[test]
    fn mcp_stops_with_a_message_on_input_that_is_not_utf8() {
        let mut input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"\xff\xfe\"}\n".to_vec();
        input.extend(as_lines(&[ping(2)]));
        let (answers, run) = mcp(input);
        assert!(answers.is_empty(), "{answers:?}");
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert!(run.stderr.contains("valid UTF-8"), "{}", run.stderr);
    }

    // ----- the commands -----

    fn command(args: &[&OsStr]) -> Exchange {
        exchange(args, Vec::new())
    }

    #[test]
    fn commands_report_a_path_that_is_not_utf8_missing_or_a_folder() {
        let folder = folder("bad-paths");
        let not_utf8 = OsStr::from_bytes(b"missing-\xff.gruv");
        let paths = [
            not_utf8,
            folder.as_os_str(),
            OsStr::new("/nonexistent/main.gruv"),
            OsStr::new("/dev/null"),
        ];
        for tool in ["check", "c", "signature"] {
            for path in paths {
                let run = command(&[OsStr::new(tool), path]);
                assert_eq!(run.code, Some(1), "{tool} {path:?}: {}", run.stderr);
                assert!(
                    run.stderr.contains("rror"),
                    "{tool} {path:?}: {}",
                    run.stderr
                );
            }
        }
        let run = command(&[OsStr::new("check"), OsStr::new("")]);
        assert_eq!(
            run.code,
            Some(2),
            "an empty path is no argument: {}",
            run.stderr
        );
        for flag in ["--json", "--item", "--lines"] {
            let run = command(&[OsStr::new("c"), OsStr::new(flag)]);
            assert_eq!(run.code, Some(2), "{flag} needs more: {}", run.stderr);
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn commands_report_broken_and_empty_files_and_imports_that_do_not_exist() {
        let folder = folder("broken-files");
        let cases: [(&str, &[u8], &str); 8] = [
            ("empty", b"", "E0301"),
            ("only_spaces", b"  \n\n", "E0301"),
            (
                "missing_import",
                b"import nothere;\nproc main() {}\n",
                "E0003",
            ),
            (
                "self_import",
                b"import self_import;\nproc main() {}\n",
                "E0003",
            ),
            ("nul", b"proc main() {}\0", "E0104"),
            ("bom", b"\xef\xbb\xbfproc main() {}", "E0104"),
            (
                "crlf",
                b"proc main() {\r\n    let x = nope;\r\n}\r\n",
                "E0307",
            ),
            ("unterminated", b"proc main() { let s = \"abc", "E01"),
        ];
        for (name, source, code) in cases {
            let file = folder.join(name).join("main.gruv");
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, source).unwrap();
            for tool in ["check", "c", "signature"] {
                let run = command(&[OsStr::new(tool), file.as_os_str()]);
                assert_eq!(run.code, Some(1), "{tool} {name}: {}", run.stderr);
                assert!(run.stderr.contains(code), "{tool} {name}: {}", run.stderr);
                assert!(run.stdout.is_empty(), "{tool} {name}: no output on errors");
            }
            let run = command(&[OsStr::new("check"), OsStr::new("--json"), file.as_os_str()]);
            let report: Value = serde_json::from_slice(&run.stdout).unwrap();
            assert_eq!(report["ok"], false, "{name}");
            assert!(
                report["errors"][0]["code"]
                    .as_str()
                    .unwrap()
                    .starts_with(code)
            );
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    // the tree-sitter grammar gate rejects a program that does not parse, so these two are
    // here and not in `tests/programs/`
    #[test]
    fn return_is_not_an_expression() {
        let folder = folder("return-in-expression");
        let file = folder.join("main.gruv");
        let programs = [
            "proc add(a: @i32, b: @i32) @i32 { return a + b; }\nproc main() @i32 {\n    let r = add(1, return 2);\n    return r.copy();\n}\n",
            "proc main() @i32 {\n    if 1 == return 3 {\n        return 1;\n    }\n    return 0;\n}\n",
        ];
        for program in programs {
            fs::write(&file, program).unwrap();
            let run = command(&[OsStr::new("check"), file.as_os_str()]);
            assert_eq!(run.code, Some(1), "{}", run.stderr);
            assert!(
                run.stderr
                    .contains("expected an expression, found `return`"),
                "{}",
                run.stderr
            );
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn commands_report_a_file_that_is_not_utf8() {
        let folder = folder("not-utf8-source");
        let file = folder.join("main.gruv");
        fs::write(&file, b"proc main() { let s = \"\xff\"; }\n").unwrap();
        for tool in ["check", "c", "signature"] {
            let run = command(&[OsStr::new(tool), file.as_os_str()]);
            assert_eq!(run.code, Some(1), "{tool}: {}", run.stderr);
            assert!(
                run.stderr.contains("could not read"),
                "{tool}: {}",
                run.stderr
            );
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn commands_take_a_huge_file() {
        let folder = folder("huge-file");
        let file = folder.join("main.gruv");
        let deep = format!(
            "proc main() @i32 {{ return {}1{}; }}",
            "(".repeat(200_000),
            ")".repeat(200_000)
        );
        fs::write(&file, deep).unwrap();
        for tool in ["check", "c", "signature"] {
            let run = command(&[OsStr::new(tool), file.as_os_str()]);
            assert_eq!(run.code, Some(1), "{tool}: {}", run.stderr);
            assert!(run.stderr.contains("E0203"), "{tool}: {}", run.stderr);
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    // ----- gruv lsp -----

    /// Messages framed as an editor sends them.
    fn framed(messages: &[Value]) -> Vec<u8> {
        messages
            .iter()
            .flat_map(|message| {
                let body = message.to_string();
                format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
            })
            .collect()
    }

    /// The messages of a server's output, split by their headers.
    fn unframe(mut bytes: &[u8]) -> Vec<Value> {
        let mut messages = Vec::new();
        while !bytes.is_empty() {
            let end = bytes
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
                .unwrap();
            let headers = String::from_utf8_lossy(&bytes[..end]).into_owned();
            let length: usize = headers
                .strip_prefix("Content-Length: ")
                .unwrap()
                .parse()
                .unwrap();
            let body = &bytes[end + 4..end + 4 + length];
            messages.push(serde_json::from_slice(body).unwrap());
            bytes = &bytes[end + 4 + length..];
        }
        messages
    }

    const URI: &str = "file:///nonexistent-gruv-robust/main.gruv";

    fn initialize() -> Value {
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"processId": null, "capabilities": {}, "rootUri": null}})
    }

    fn open(text: &str, version: u32) -> Value {
        let document = json!({"uri": URI, "languageId": "gruv", "version": version, "text": text});
        json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": document}})
    }

    fn close() -> Value {
        json!({"jsonrpc": "2.0", "method": "textDocument/didClose", "params": {"textDocument": {"uri": URI}}})
    }

    fn change(text: &str, version: u32) -> Value {
        json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {
            "textDocument": {"uri": URI, "version": version},
            "contentChanges": [{"text": text}]}})
    }

    fn at(id: u32, method: &str, line: i64, character: i64) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": {
            "textDocument": {"uri": URI}, "position": {"line": line, "character": character}}})
    }

    fn shutdown(id: u32) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "shutdown"})
    }

    fn exit() -> Value {
        json!({"jsonrpc": "2.0", "method": "exit"})
    }

    /// A session that starts with `initialize` and ends with `shutdown` and `exit`. Returns the
    /// messages after the answer to `initialize`, and fails unless the server ended cleanly.
    fn lsp_session(messages: &[Value]) -> Vec<Value> {
        let mut all = vec![initialize()];
        all.extend_from_slice(messages);
        all.push(shutdown(9999));
        all.push(exit());
        let run = exchange(&[OsStr::new("lsp")], framed(&all));
        assert_eq!(run.code, Some(0), "a clean end: {}", run.stderr);
        let mut answers = unframe(&run.stdout);
        assert_eq!(answers.remove(0)["id"], 1);
        let last = answers.pop().unwrap();
        assert_eq!(last["id"], 9999, "the session reached its shutdown");
        answers
    }

    fn answer_to(messages: &[Value], id: u32) -> &Value {
        messages.iter().find(|message| message["id"] == id).unwrap()
    }

    #[test]
    fn lsp_stops_with_a_message_on_broken_headers() {
        let cases: [(&str, &[u8]); 8] = [
            ("no header", b"hello world\r\n\r\n"),
            ("not a number", b"Content-Length: abc\r\n\r\n{}"),
            ("negative", b"Content-Length: -5\r\n\r\n{}"),
            ("only another header", b"Content-Type: x\r\n\r\n{}"),
            ("huge", b"Content-Length: 99999999999\r\n\r\n{}"),
            ("4 GB", b"Content-Length: 4000000000\r\n\r\n{}"),
            ("shorter body", b"Content-Length: 100\r\n\r\n{}"),
            ("only a newline", b"Content-Length: 2\n\n{}"),
        ];
        for (name, input) in cases {
            let run = exchange(&[OsStr::new("lsp")], input.to_vec());
            assert_eq!(run.code, Some(1), "{name}: {}", run.stderr);
        }
        let run = exchange(&[OsStr::new("lsp")], Vec::new());
        assert_eq!(run.code, Some(1), "an editor that went away without `exit`");
    }

    #[test]
    fn lsp_answers_a_body_that_is_not_json_and_goes_on() {
        let mut input = b"Content-Length: 5\r\n\r\n{nope".to_vec();
        input.extend(framed(&[initialize(), shutdown(2), exit()]));
        let run = exchange(&[OsStr::new("lsp")], input);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        let answers = unframe(&run.stdout);
        assert_eq!(answers[0]["error"]["code"], -32700);
        assert_eq!(answers[1]["id"], 1, "the next message was read");
    }

    #[test]
    fn lsp_takes_messages_that_are_not_objects_and_unknown_headers() {
        let mut input = framed(&[json!([1, 2]), json!(5), json!(null)]);
        let body = initialize().to_string();
        input.extend(
            format!(
                "Content-Type: x\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .bytes(),
        );
        input.extend(framed(&[shutdown(2), exit()]));
        let run = exchange(&[OsStr::new("lsp")], input);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        let answers = unframe(&run.stdout);
        assert!(
            answers
                .iter()
                .any(|message| message["id"] == 1 && message["result"].is_object())
        );
    }

    #[test]
    fn lsp_takes_changes_closes_and_requests_for_a_file_that_was_never_opened() {
        let answers = lsp_session(&[
            change("proc main() {}\n", 2),
            close(),
            at(2, "textDocument/hover", 0, 0),
            at(3, "textDocument/definition", 0, 0),
            open("proc main() {}\n", 1),
            at(4, "textDocument/hover", 0, 0),
        ]);
        for id in [2, 3] {
            assert!(
                refused_lsp(answer_to(&answers, id)),
                "{}",
                answer_to(&answers, id)
            );
        }
        assert!(answer_to(&answers, 4).get("error").is_none());
    }

    /// Whether the server said it has nothing to answer, by an error or an empty result.
    fn refused_lsp(answer: &Value) -> bool {
        answer["error"].is_object() || answer["result"].is_null()
    }

    #[test]
    fn lsp_answers_a_position_past_the_end_with_nothing() {
        let answers = lsp_session(&[
            open("proc main() {}\n", 1),
            at(2, "textDocument/hover", 500, 500),
            at(3, "textDocument/definition", 0, 99_999),
            at(4, "textDocument/hover", 4_294_967_295, 4_294_967_295),
            at(5, "textDocument/definition", 1, 0),
            at(6, "textDocument/hover", 0, 14),
            at(7, "textDocument/hover", -1, 0),
            at(8, "textDocument/hover", 0, -1),
            at(9, "textDocument/hover", i64::MAX, i64::MAX),
        ]);
        for id in 2..=6 {
            assert!(answer_to(&answers, id)["result"].is_null(), "{id}");
        }
        for id in 7..=9 {
            assert!(
                answer_to(&answers, id)["error"].is_object()
                    || answer_to(&answers, id)["result"].is_null(),
                "{id}"
            );
        }
    }

    #[test]
    fn lsp_reads_text_with_crlf_and_an_emoji_before_the_cursor() {
        let crlf = "proc main() @i32 {\r\n    let a = 1;\r\n    return a.copy();\r\n}\r\n";
        // line 1 has an emoji, which takes two units of UTF-16 each: `a` is at column 24
        let emoji =
            "proc main() @i32 {\n    let s = \"😀😀\"; let a = 1;\n    return a.copy();\n}\n";
        let answers = lsp_session(&[
            open(crlf, 1),
            at(2, "textDocument/hover", 2, 11),
            at(3, "textDocument/definition", 2, 11),
            change(emoji, 2),
            at(4, "textDocument/hover", 1, 24),
            at(5, "textDocument/definition", 2, 11),
            at(6, "textDocument/hover", 1, 14),
            at(7, "textDocument/hover", 1, 17),
        ]);
        let shown = answer_to(&answers, 2)["result"]["contents"]["value"]
            .as_str()
            .unwrap();
        assert!(shown.contains("let a"), "{shown}");
        assert_eq!(
            answer_to(&answers, 3)["result"]["range"]["start"],
            json!({"line": 1, "character": 8})
        );
        let shown = answer_to(&answers, 4)["result"]["contents"]["value"]
            .as_str()
            .unwrap();
        assert!(shown.contains("let a"), "{shown}");
        assert_eq!(
            answer_to(&answers, 5)["result"]["range"]["start"],
            json!({"line": 1, "character": 24})
        );
        for id in [6, 7] {
            assert!(answer_to(&answers, id).get("error").is_none(), "{id}");
        }
    }

    #[test]
    fn lsp_publishes_every_error_with_the_columns_of_a_crlf_file() {
        let text = "proc first() {\r\n    let x = nope;\r\n}\r\nproc main() {\r\n    let y: @i32 = true;\r\n}\r\n";
        let answers = lsp_session(&[open(text, 1)]);
        let published = answers
            .iter()
            .find(|message| message["method"] == "textDocument/publishDiagnostics")
            .unwrap();
        let errors = published["params"]["diagnostics"].as_array().unwrap();
        assert_eq!(errors.len(), 2, "{published}");
        assert_eq!(errors[0]["range"]["start"]["line"], 1);
        assert_eq!(errors[1]["range"]["start"]["line"], 4);
    }

    #[test]
    fn lsp_takes_rapid_opens_and_closes() {
        let mut messages = Vec::new();
        for version in 0..300 {
            messages.push(open("proc main() {}\n", version));
            messages.push(change("proc main() { let x = nope; }\n", version + 1));
            messages.push(close());
        }
        messages.push(open("proc main() {}\n", 1000));
        messages.push(at(2, "textDocument/hover", 0, 6));
        let answers = lsp_session(&messages);
        let published = answers
            .iter()
            .filter(|message| message["method"] == "textDocument/publishDiagnostics")
            .count();
        assert!(published >= 300, "{published}");
        assert!(answer_to(&answers, 2)["result"]["contents"].is_object());
    }

    #[test]
    fn lsp_takes_files_that_have_odd_addresses_and_odd_changes() {
        let odd = |uri: &str| {
            let document =
                json!({"uri": uri, "languageId": "gruv", "version": 1, "text": "proc main() {}"});
            json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": document}})
        };
        let ranged = json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {
            "textDocument": {"uri": URI, "version": 2},
            "contentChanges": [{"range": {"start": {"line": 0, "character": 0},
                "end": {"line": 0, "character": 4}}, "text": "func"}]}});
        let empty = json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {
            "textDocument": {"uri": URI, "version": 3}, "contentChanges": []}});
        let wrong = json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": 5});
        let answers = lsp_session(&[
            odd("not a uri"),
            odd("http://example.com/main.gruv"),
            odd("file:///tmp/%ff%fe/main.gruv"),
            odd("file://"),
            odd(""),
            open("proc main() {}\n", 1),
            ranged,
            empty,
            wrong,
            at(2, "textDocument/hover", 0, 6),
            json!({"jsonrpc": "2.0", "id": 3, "method": "textDocument/hover", "params": 5}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "textDocument/hover", "params": {"textDocument": {"uri": 5}}}),
            json!({"jsonrpc": "2.0", "id": 5, "method": "textDocument/nothing"}),
        ]);
        assert!(answer_to(&answers, 3)["error"].is_object());
        assert!(answer_to(&answers, 4)["error"].is_object());
        assert_eq!(answer_to(&answers, 5)["error"]["code"], -32601);
        assert!(
            answer_to(&answers, 2).get("id").is_some(),
            "the session still answers"
        );
    }

    #[test]
    fn lsp_takes_a_second_initialize_and_a_request_after_shutdown() {
        let input = framed(&[
            initialize(),
            initialize(),
            shutdown(2),
            shutdown(3),
            at(4, "textDocument/hover", 0, 0),
            exit(),
        ]);
        let run = exchange(&[OsStr::new("lsp")], input);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        let answers = unframe(&run.stdout);
        assert!(
            answers[1]["error"].is_object(),
            "a second initialize: {}",
            answers[1]
        );
        assert!(answers[2]["result"].is_null() && answers[2].get("error").is_none());
        assert!(
            answers[3]["error"].is_object(),
            "a second shutdown: {}",
            answers[3]
        );
        assert!(
            answers[4]["error"].is_object(),
            "a request after it: {}",
            answers[4]
        );
    }

    #[test]
    fn lsp_takes_a_huge_document() {
        let source = format!("proc main() {{ let x = 1; }}{}\n", " ".repeat(5_000_000));
        let deep = format!(
            "proc main() @i32 {{ return {}1{}; }}",
            "(".repeat(200_000),
            ")".repeat(200_000)
        );
        let answers = lsp_session(&[
            open(&source, 1),
            at(2, "textDocument/hover", 0, 6),
            change(&deep, 2),
            at(3, "textDocument/hover", 0, 6),
        ]);
        let published: Vec<_> = answers
            .iter()
            .filter(|message| message["method"] == "textDocument/publishDiagnostics")
            .collect();
        assert_eq!(published.len(), 2);
        assert_eq!(published[1]["params"]["diagnostics"][0]["code"], "E0203");
    }

    #[test]
    fn lsp_is_not_confused_by_a_binary_body() {
        let body: &[u8] = b"\xff\xfe\x00\x01{";
        let mut input = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        input.extend_from_slice(body);
        input.extend(framed(&[initialize(), shutdown(2), exit()]));
        let run = exchange(&[OsStr::new("lsp")], input);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        let answers = unframe(&run.stdout);
        assert_eq!(answers[0]["error"]["code"], -32700);
    }
}
