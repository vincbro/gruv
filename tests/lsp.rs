//! `gruv lsp` driven through pipes the way an editor does: a session on two files.

#![cfg(unix)]

#[cfg(test)]
mod tests {
    use std::{
        env, fs,
        io::{BufRead, BufReader, Read, Write},
        iter,
        path::{Path, PathBuf},
        process::{self, Child, ChildStdin, ChildStdout, Command, Stdio},
    };

    use serde_json::{Value, json};

    struct Client {
        child: Child,
        stdin: ChildStdin,
        stdout: BufReader<ChildStdout>,
    }

    impl Client {
        fn start() -> Self {
            let mut child = Command::new(env!("CARGO_BIN_EXE_gruv"))
                .arg("lsp")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let stdin = child.stdin.take().unwrap();
            let stdout = BufReader::new(child.stdout.take().unwrap());
            Self {
                child,
                stdin,
                stdout,
            }
        }

        fn send(&mut self, message: &Value) {
            let body = message.to_string();
            write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            self.stdin.flush().unwrap();
        }

        /// The length in the headers of the next message.
        fn length(&mut self) -> usize {
            let mut length = 0;
            let mut line = String::new();
            while self.stdout.read_line(&mut line).unwrap() > 0 && line.trim_end() != "" {
                let header = line.trim_end().strip_prefix("Content-Length: ");
                length = header.map_or(length, |value| value.parse().unwrap());
                line.clear();
            }
            length
        }

        fn receive(&mut self) -> Value {
            let mut body = vec![0; self.length()];
            self.stdout.read_exact(&mut body).unwrap();
            serde_json::from_slice(&body).unwrap()
        }

        /// The answer to a request, skipping the notifications before it.
        fn request(&mut self, id: u32, method: &str, params: &Value) -> Value {
            self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
            iter::repeat_with(|| self.receive())
                .find(|message| message["id"] == id)
                .unwrap()
        }

        fn notify(&mut self, method: &str, params: &Value) {
            self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
        }

        /// The next diagnostics that are published.
        fn diagnostics(&mut self) -> Value {
            let published = iter::repeat_with(|| self.receive())
                .find(|message| message["method"] == "textDocument/publishDiagnostics");
            published.unwrap()["params"].clone()
        }

        /// The answer to a hover or definition at a line and a column in UTF-16 units.
        fn at(&mut self, id: u32, method: &str, file: &Path, line: u32, character: u32) -> Value {
            let params = json!({
                "textDocument": {"uri": uri(file)},
                "position": {"line": line, "character": character},
            });
            self.request(id, method, &params)["result"].clone()
        }

        fn open(&mut self, file: &Path, version: u32, text: &str) {
            let document =
                json!({"uri": uri(file), "languageId": "gruv", "version": version, "text": text});
            self.notify("textDocument/didOpen", &json!({"textDocument": document}));
        }

        fn change(&mut self, file: &Path, version: u32, text: &str) {
            self.notify(
                "textDocument/didChange",
                &json!({
                    "textDocument": {"uri": uri(file), "version": version},
                    "contentChanges": [{"text": text}],
                }),
            );
        }
    }

    fn uri(path: &Path) -> String {
        format!("file://{}", path.display())
    }

    fn folder(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("gruv-lsp-{name}-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    const PLAYER: &str = "pub struct Player { hp: @mut i32, }\n\
                          pub proc spawn(hp: @i32) @Player {\n    return Player { hp: hp };\n}\n";
    /// Line 2 has an emoji, which takes two UTF-16 units, before the error: the error is at
    /// `missing`, which is at column 52 of characters and 53 of units.
    const BROKEN: &str = "import player;\nproc main() @i32 {\n    let s = \"😀é\"; let p = player::spawn(1); let n = missing;\n    let q = s.copy();\n    return 0;\n}\n";

    #[test]
    fn an_editor_gets_errors_hover_and_definitions_and_shuts_the_server_down() {
        let folder = folder("session");
        let (main, player) = (folder.join("main.gruv"), folder.join("player.gruv"));
        fs::write(&player, PLAYER).unwrap();
        fs::write(&main, "proc main() @i32 { return 0; }\n").unwrap();
        let mut client = Client::start();
        let params = json!({"processId": null, "capabilities": {}, "rootUri": null});
        let init = client.request(1, "initialize", &params);
        let capabilities = &init["result"]["capabilities"];
        assert_eq!(capabilities["hoverProvider"], true);
        assert_eq!(capabilities["definitionProvider"], true);
        assert_eq!(
            capabilities["textDocumentSync"]["change"], 1,
            "full text sync"
        );
        client.notify("initialized", &json!({}));

        client.open(&main, 1, BROKEN);
        let published = client.diagnostics();
        assert_eq!(published["uri"], uri(&main));
        assert_eq!(published["version"], 1);
        let errors = published["diagnostics"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{published}");
        assert_eq!(errors[0]["code"], "E0307");
        assert_eq!(errors[0]["source"], "gruv");
        assert_eq!(errors[0]["severity"], 1);
        assert_eq!(
            errors[0]["range"]["start"],
            json!({"line": 2, "character": 53})
        );
        assert_eq!(
            errors[0]["range"]["end"],
            json!({"line": 2, "character": 60})
        );

        hover_and_definition(&mut client, &main, &player);

        client.change(&main, 2, &BROKEN.replace("return 0;", "return"));
        let published = client.diagnostics();
        assert_eq!(published["diagnostics"][0]["code"], "E0201", "{published}");
        let kept = client.at(20, "textDocument/definition", &main, 2, 36);
        assert_eq!(kept["uri"], uri(&player), "the last good analysis is kept");

        client.change(&main, 3, &BROKEN.replace("missing", "1"));
        let published = client.diagnostics();
        assert_eq!(published["diagnostics"], json!([]), "{published}");
        assert_eq!(published["version"], 3);

        client.open(&player, 1, &PLAYER.replace("hp: hp", "hp: nope"));
        let published = client.diagnostics();
        assert_eq!(published["uri"], uri(&player));
        assert_eq!(published["diagnostics"][0]["code"], "E0307", "{published}");
        let params = json!({"textDocument": {"uri": uri(&player)}});
        client.notify("textDocument/didClose", &params);
        assert_eq!(client.diagnostics()["diagnostics"], json!([]));

        let unknown = client.request(8, "workspace/nothing", &json!({}));
        assert_eq!(unknown["error"]["code"], -32601);
        let shutdown = client.request(9, "shutdown", &Value::Null);
        assert!(shutdown["result"].is_null());
        assert!(shutdown.get("error").is_none());
        client.notify("exit", &Value::Null);
        assert!(client.child.wait().unwrap().success(), "a clean end");
        fs::remove_dir_all(&folder).unwrap();
    }

    fn hover_and_definition(client: &mut Client, main: &Path, player: &Path) {
        let hover = client.at(2, "textDocument/hover", main, 3, 12);
        let shown = hover["contents"]["value"].as_str().unwrap();
        assert!(shown.contains("let s: &c::char"), "{shown}");
        let hover = client.at(3, "textDocument/hover", main, 2, 36);
        let shown = hover["contents"]["value"].as_str().unwrap();
        assert!(
            shown.contains("pub proc spawn(hp: @i32) @Player"),
            "{shown}"
        );

        let across = client.at(4, "textDocument/definition", main, 2, 36);
        assert_eq!(across["uri"], uri(player));
        assert_eq!(across["range"]["start"], json!({"line": 1, "character": 9}));
        let local = client.at(5, "textDocument/definition", main, 3, 12);
        assert_eq!(local["uri"], uri(main));
        assert_eq!(local["range"]["start"], json!({"line": 2, "character": 8}));

        let module = client.at(6, "textDocument/hover", main, 0, 7);
        assert!(module.is_object(), "the module name has a hover");
        let nothing = client.at(10, "textDocument/hover", main, 4, 0);
        assert!(nothing.is_null(), "no name, no hover");
    }

    /// Line 3 forgets `p`, and line 8 frees `q` in a `defer`.
    const OWNERS: &str = "raw {\n    #include <stdlib.h>\n}\nraw alloc(n: @usize) @*c::void {\n    return malloc(n);\n}\nproc main() {\n    let p = alloc(4);\n    let q = alloc(4);\n    defer @q.free();\n}\n";

    #[test]
    fn a_forgotten_owner_is_a_diagnostic_and_a_deferred_name_has_a_definition() {
        let folder = folder("owners");
        let main = folder.join("main.gruv");
        fs::write(&main, "proc main() @i32 { return 0; }\n").unwrap();
        let mut client = Client::start();
        let params = json!({"processId": null, "capabilities": {}, "rootUri": null});
        client.request(1, "initialize", &params);
        client.notify("initialized", &json!({}));
        client.open(&main, 1, OWNERS);
        let published = client.diagnostics();
        let errors = published["diagnostics"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{published}");
        assert_eq!(errors[0]["code"], "E0400");
        assert!(
            errors[0]["message"]
                .as_str()
                .unwrap()
                .contains("`p` owns memory")
        );
        let definition = client.at(2, "textDocument/definition", &main, 9, 11);
        assert_eq!(
            definition["range"]["start"]["line"], 8,
            "`q` is declared on line 9"
        );
        client.request(3, "shutdown", &Value::Null);
        client.notify("exit", &Value::Null);
        assert!(client.child.wait().unwrap().success());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn exit_without_shutdown_is_a_failure_and_a_request_before_initialize_is_refused() {
        let mut client = Client::start();
        let early = client.request(1, "textDocument/hover", &json!({}));
        assert_eq!(early["error"]["code"], -32002);
        client.notify("exit", &Value::Null);
        assert!(!client.child.wait().unwrap().success());
    }
}
