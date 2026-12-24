//! The protocol: what the client sends, what the server keeps, and what it answers.

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, Write},
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    result,
};

use serde_json::{Value, json};

use super::{
    Result, frame,
    index::{Index, Span},
    text::{self, Spot},
    uri,
};
use crate::{
    ast::Position,
    code::Code,
    driver,
    query::{self, Diagnostic, Source},
};

/// What a request answers: the result, or the code and text of an error.
type Answer = result::Result<Value, (i64, String)>;

const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const PARSE_ERROR: i64 = -32700;
const NOT_INITIALIZED: i64 = -32002;

/// How far the client has got.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Phase {
    #[default]
    Starting,
    Running,
    ShuttingDown,
}

/// What to do after a message.
#[derive(Debug, PartialEq, Eq)]
enum Flow {
    Continue,
    /// `exit`, with whether the server was shut down first.
    Exit(bool),
}

/// An open file, as the editor has it.
#[derive(Debug)]
struct Document {
    text: String,
    version: Value,
}

/// The state of one connection.
///
/// Invariants, after every message: `indexes` and `published` only have keys that are in
/// `documents`, and a request is only answered while the phase is `Running`.
#[derive(Debug, Default)]
pub(super) struct Server {
    phase: Phase,
    /// The open files, by path.
    documents: HashMap<PathBuf, Document>,
    /// For each open file, the names of the last program that parsed with it.
    indexes: HashMap<PathBuf, Index>,
    /// For each open file, the diagnostics last sent, so that the same ones are not sent twice.
    published: HashMap<PathBuf, Vec<Value>>,
}

impl Server {
    /// Reads messages until `exit` or the end of the input, and writes the answers.
    pub(super) fn serve(
        &mut self,
        input: &mut impl BufRead,
        output: &mut impl Write,
    ) -> Result<bool> {
        while let Some(read) = frame::read(input)? {
            let mut sent = Vec::new();
            let flow = match read {
                Ok(message) => self.handle(&message, &mut sent),
                Err(error) => {
                    sent.push(failure(&Value::Null, PARSE_ERROR, &error));
                    Flow::Continue
                }
            };
            self.check_invariants();
            for message in &sent {
                frame::write(output, message)?;
            }
            if let Flow::Exit(clean) = flow {
                return Ok(clean);
            }
        }
        Ok(false)
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        let open = |path: &PathBuf| self.documents.contains_key(path);
        assert!(
            self.indexes.keys().all(open) && self.published.keys().all(open),
            "what is kept for a file is dropped with the file"
        );
    }

    fn handle(&mut self, message: &Value, sent: &mut Vec<Value>) -> Flow {
        let Some(method) = message["method"].as_str() else {
            // an answer to a request of ours: there are none
            return Flow::Continue;
        };
        let params = &message["params"];
        let Some(id) = message.get("id").filter(|id| !id.is_null()) else {
            return self.notify(method, params, sent);
        };
        let answer = self.request(method, params);
        sent.push(match answer {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, text)) => failure(id, code, &text),
        });
        Flow::Continue
    }

    fn request(&mut self, method: &str, params: &Value) -> Answer {
        match (method, self.phase) {
            ("initialize", Phase::Starting) => {
                self.phase = Phase::Running;
                Ok(initialize())
            }
            ("initialize", _) => Err((INVALID_REQUEST, "the server is already initialized".into())),
            (_, Phase::Starting) => Err((NOT_INITIALIZED, "the server is not initialized".into())),
            (_, Phase::ShuttingDown) => {
                Err((INVALID_REQUEST, "the server is shutting down".into()))
            }
            ("shutdown", Phase::Running) => {
                self.phase = Phase::ShuttingDown;
                Ok(Value::Null)
            }
            ("textDocument/hover", Phase::Running) => self.hover(params),
            ("textDocument/definition", Phase::Running) => self.definition(params),
            _ => Err((
                METHOD_NOT_FOUND,
                format!("the server does not do `{method}`"),
            )),
        }
    }

    fn notify(&mut self, method: &str, params: &Value, sent: &mut Vec<Value>) -> Flow {
        match method {
            "exit" => return Flow::Exit(self.phase == Phase::ShuttingDown),
            _ if self.phase != Phase::Running => {}
            "textDocument/didOpen" => self.open(params, sent),
            "textDocument/didChange" => self.change(params, sent),
            "textDocument/didClose" => self.close(params, sent),
            _ => {}
        }
        Flow::Continue
    }

    fn open(&mut self, params: &Value, sent: &mut Vec<Value>) {
        let item = &params["textDocument"];
        let (Some(path), Some(text)) = (gruv_path(item), item["text"].as_str()) else {
            return;
        };
        let version = item["version"].clone();
        self.documents.insert(
            path,
            Document {
                text: text.to_owned(),
                version,
            },
        );
        self.refresh(sent);
    }

    fn change(&mut self, params: &Value, sent: &mut Vec<Value>) {
        let Some(path) = gruv_path(&params["textDocument"]) else {
            return;
        };
        // the whole text is what was asked for, so the last change is the text
        let text = params["contentChanges"]
            .as_array()
            .and_then(|changes| {
                changes
                    .iter()
                    .rev()
                    .find(|change| change.get("range").is_none())
            })
            .and_then(|change| change["text"].as_str());
        let (Some(text), Some(document)) = (text, self.documents.get_mut(&path)) else {
            return;
        };
        text.clone_into(&mut document.text);
        document.version = params["textDocument"]["version"].clone();
        self.refresh(sent);
    }

    fn close(&mut self, params: &Value, sent: &mut Vec<Value>) {
        let Some(path) = gruv_path(&params["textDocument"]) else {
            return;
        };
        if self.documents.remove(&path).is_some() {
            self.indexes.remove(&path);
            self.published.remove(&path);
            sent.push(publish(&path, &Value::Null, &[]));
            self.refresh(sent);
        }
    }

    /// Checks every open file again, and publishes the ones whose errors changed: a change in
    /// one file can change the errors of the others.
    fn refresh(&mut self, sent: &mut Vec<Value>) {
        let mut paths: Vec<_> = self.documents.keys().cloned().collect();
        paths.sort();
        for path in paths {
            let (diagnostics, index) = self.analyze(&path);
            if let Some(index) = index {
                self.indexes.insert(path.clone(), index);
            }
            if self.published.get(&path) != Some(&diagnostics) {
                let version = &self.documents[&path].version;
                sent.push(publish(&path, version, &diagnostics));
                self.published.insert(path, diagnostics);
            }
        }
    }

    /// The errors of the open file at `path`, and the names of the program if it parses.
    fn analyze(&self, path: &Path) -> (Vec<Value>, Option<Index>) {
        let sources = self.sources(path);
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| analyze(path, &sources)));
        // the compiler is not meant to panic, but an editor should not lose the session if it does
        outcome.unwrap_or_default()
    }

    /// The `.gruv` files next to `path`, by module name: the open ones as the editor has
    /// them, the others as they are on disk.
    fn sources(&self, path: &Path) -> HashMap<String, String> {
        let mut sources = HashMap::new();
        let folder = folder_of(path);
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let found = entry.path();
            if found.extension().is_some_and(|ext| ext == "gruv")
                && let (Some(name), Ok(text)) = (found.file_stem(), fs::read_to_string(&found))
            {
                sources.insert(name.to_string_lossy().into_owned(), text);
            }
        }
        for (open, document) in &self.documents {
            if folder_of(open) == folder
                && let Some(name) = open.file_stem()
            {
                sources.insert(name.to_string_lossy().into_owned(), document.text.clone());
            }
        }
        sources
    }

    fn hover(&self, params: &Value) -> Answer {
        let (path, cursor, document) = self.cursor(params)?;
        let Some(index) = self.indexes.get(&path) else {
            return Ok(Value::Null);
        };
        let line = text::line_of(&document.text, cursor.line);
        let Some((contents, word)) = index.hover(&stem_of(&path), cursor, line) else {
            return Ok(Value::Null);
        };
        let range = range(
            &document.text,
            Position {
                line: cursor.line,
                col: word.start,
            },
            word.end,
        );
        Ok(json!({"contents": {"kind": "markdown", "value": contents}, "range": range}))
    }

    fn definition(&self, params: &Value) -> Answer {
        let (path, cursor, document) = self.cursor(params)?;
        let Some(index) = self.indexes.get(&path) else {
            return Ok(Value::Null);
        };
        let line = text::line_of(&document.text, cursor.line);
        let found = index
            .definition(&stem_of(&path), cursor, line)
            .and_then(|span| location(&path, index, &span));
        Ok(found.unwrap_or(Value::Null))
    }

    /// The file and the place in it that a request is about.
    fn cursor(
        &self,
        params: &Value,
    ) -> result::Result<(PathBuf, Position, &Document), (i64, String)> {
        let bad = || {
            (
                INVALID_PARAMS,
                "the request has no file and position".to_owned(),
            )
        };
        let path = gruv_path(&params["textDocument"]).ok_or_else(bad)?;
        let line = params["position"]["line"].as_u64().ok_or_else(bad)?;
        let character = params["position"]["character"].as_u64().ok_or_else(bad)?;
        let document = self.documents.get(&path).ok_or_else(bad)?;
        let spot = Spot {
            line: u32::try_from(line).unwrap_or(u32::MAX),
            character: u32::try_from(character).unwrap_or(u32::MAX),
        };
        Ok((path, text::from_spot(&document.text, spot), document))
    }
}

fn initialize() -> Value {
    json!({
        "capabilities": {
            "textDocumentSync": {"openClose": true, "change": 1},
            "hoverProvider": true,
            "definitionProvider": true,
        },
        "serverInfo": {"name": "gruv", "version": env!("CARGO_PKG_VERSION")},
    })
}

fn failure(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The path of a `.gruv` file that a `{uri}` names.
fn gruv_path(document: &Value) -> Option<PathBuf> {
    let path = uri::to_path(document["uri"].as_str()?)?;
    path.extension()
        .is_some_and(|ext| ext == "gruv")
        .then_some(path)
}

fn folder_of(path: &Path) -> &Path {
    path.parent().unwrap_or_else(|| Path::new("."))
}

fn stem_of(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn publish(path: &Path, version: &Value, diagnostics: &[Value]) -> Value {
    let mut params = json!({"uri": uri::from_path(path), "diagnostics": diagnostics});
    if !version.is_null() {
        params["version"] = version.clone();
    }
    json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": params})
}

/// A range from `start` to the column `end_col` of its line.
fn range(text: &str, start: Position, end_col: u32) -> Value {
    let from = text::to_spot(text, start);
    let to = text::to_spot(
        text,
        Position {
            line: start.line,
            col: end_col,
        },
    );
    json!({
        "start": {"line": from.line, "character": from.character},
        "end": {"line": to.line, "character": to.character},
    })
}

fn location(path: &Path, index: &Index, span: &Span) -> Option<Value> {
    let text = index.text(&span.file)?;
    let target = folder_of(path).join(format!("{}.gruv", span.file));
    Some(json!({
        "uri": uri::from_path(&target),
        "range": range(text, span.start, span.end_col),
    }))
}

/// Checks the file at `path`, and parses the program for its names.
fn analyze(path: &Path, sources: &HashMap<String, String>) -> (Vec<Value>, Option<Index>) {
    let stem = stem_of(path);
    let entry = entry_of(&stem, sources);
    let imports: Vec<_> = sources
        .iter()
        .filter(|(name, _)| **name != entry)
        .map(|(name, text)| Source { name, text })
        .collect();
    let Some(entry_text) = sources.get(&entry) else {
        return (Vec::new(), None);
    };
    let entry_source = Source {
        name: &entry,
        text: entry_text,
    };
    let file = format!("{stem}.gruv");
    let diagnostics = query::check_sources(entry_source, &imports)
        .iter()
        // a file that is not `main` and is checked on its own has no `main` to blame
        .filter(|found| {
            *found.location.file == *file && !(found.code == Code::NoMain && stem != "main")
        })
        .map(|found| diagnostic(found, path, sources))
        .collect();
    let index = query::load_sources(entry_source, &imports)
        .ok()
        .map(|loaded| Index::new(loaded, sources));
    (diagnostics, index)
}

/// The module that a program starts in, for the file of module `stem`: itself if it has a
/// `main`, and otherwise `main` if that reaches it.
fn entry_of(stem: &str, sources: &HashMap<String, String>) -> String {
    let own = Path::new(stem).with_extension("gruv");
    let has_main = sources.get(stem).is_some_and(|text| {
        driver::parse_file(stem, &own, text).map_or(true, |loaded| {
            loaded.module.procs.iter().any(|item| &*item.name == "main")
        })
    });
    if has_main || stem == "main" {
        return stem.to_owned();
    }
    let Some(main_text) = sources.get("main") else {
        return stem.to_owned();
    };
    let imports: Vec<_> = sources
        .iter()
        .filter(|(name, _)| *name != "main")
        .map(|(name, text)| Source { name, text })
        .collect();
    let reaches = query::load_sources(
        Source {
            name: "main",
            text: main_text,
        },
        &imports,
    )
    .is_ok_and(|loaded| loaded.iter().any(|file| &*file.name == stem));
    if reaches { "main" } else { stem }.to_owned()
}

fn diagnostic(found: &Diagnostic, path: &Path, sources: &HashMap<String, String>) -> Value {
    let text = sources.get(&stem_of(path)).map_or("", String::as_str);
    let at = found.location.position;
    let line = text::line_of(text, at.line);
    let related: Vec<_> = found
        .chain
        .iter()
        .filter_map(|link| {
            let name = link.location.file.strip_suffix(".gruv")?;
            let linked = sources.get(name)?;
            let target = folder_of(path).join(&*link.location.file);
            let position = link.location.position;
            let end = text::end_of_word(text::line_of(linked, position.line), position.col);
            Some(json!({
                "location": {"uri": uri::from_path(&target), "range": range(linked, position, end)},
                "message": link.note,
            }))
        })
        .collect();
    json!({
        "range": range(text, at, text::end_of_word(line, at.col)),
        "severity": 1,
        "code": found.code.as_str(),
        "source": "gruv",
        "message": found.message,
        "relatedInformation": related,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "file:///nowhere/gruv-lsp-test/main.gruv";

    fn message(method: &str, params: &Value) -> Value {
        json!({"jsonrpc": "2.0", "method": method, "params": params})
    }

    fn text_of(text: &str, version: u32) -> Value {
        json!({"textDocument": {"uri": FILE, "version": version, "text": text},
               "contentChanges": [{"text": text}]})
    }

    /// Sends the messages in one input and returns what the server wrote and how it ended.
    fn run(messages: &[Value]) -> (Vec<Value>, bool) {
        let mut input = Vec::new();
        for found in messages {
            frame::write(&mut input, found).unwrap();
        }
        let mut output = Vec::new();
        let clean = Server::default()
            .serve(&mut input.as_slice(), &mut output)
            .unwrap();
        let mut answers = Vec::new();
        let mut rest = output.as_slice();
        while let Some(Ok(found)) = frame::read(&mut rest).unwrap() {
            answers.push(found);
        }
        (answers, clean)
    }

    #[test]
    fn any_order_of_edits_closes_and_bad_messages_keeps_the_server_going() {
        let broken = "proc main() { let x = ; }";
        let fine = "proc main() { }";
        let cursor =
            json!({"textDocument": {"uri": FILE}, "position": {"line": 9, "character": 99}});
        let (answers, clean) = run(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            message("textDocument/didChange", &text_of(fine, 1)),
            message(
                "textDocument/didClose",
                &json!({"textDocument": {"uri": FILE}}),
            ),
            message("textDocument/didOpen", &text_of(broken, 1)),
            message(
                "textDocument/didChange",
                &json!({"textDocument": {"uri": FILE}, "contentChanges": []}),
            ),
            message("textDocument/didChange", &text_of(fine, 2)),
            message(
                "textDocument/didOpen",
                &json!({"textDocument": {"uri": "untitled:x"}}),
            ),
            json!({"jsonrpc": "2.0", "id": 2, "method": "textDocument/hover", "params": cursor}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "textDocument/definition", "params": {}}),
            message(
                "textDocument/didClose",
                &json!({"textDocument": {"uri": FILE}}),
            ),
            json!({"jsonrpc": "2.0", "id": 4, "method": "shutdown"}),
            message("exit", &Value::Null),
        ]);
        assert!(clean, "shutdown then exit");
        let ids: Vec<_> = answers
            .iter()
            .filter_map(|found| found["id"].as_u64())
            .collect();
        assert_eq!(ids, [1, 2, 3, 4], "every request is answered");
        assert!(
            answers[2..]
                .iter()
                .any(|found| found["error"]["code"] == INVALID_PARAMS)
        );
    }
}
