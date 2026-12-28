//! The tools: what each one takes and gives, as text for an agent.
//!
//! Every tool is also a command, so a tool is a function from its arguments to text, and the
//! protocol in `rpc.rs` and the command line both call it.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::{Error, Result, book, c, diff, examples, inspect, search, signature};
use crate::{
    driver,
    query::{self, Diagnostic, Source},
};

/// The module name that source text is given when the caller names none.
const DEFAULT_NAME: &str = "main";

/// The tools the server offers, as the protocol lists them.
pub(crate) fn list() -> Vec<Value> {
    vec![
        tool(
            "learn",
            "How to write Gruv. Call this first. With no `topic` it returns a short primer for \
             someone who knows Rust and C: the ownership marks, procs, structs, raw, and the \
             mistakes to expect, and it lists the topics. With a `topic` it returns that chapter \
             of the book, with examples that compile.",
            &json!({"topic": text("A topic name or number from the list, such as `borrows`.")}),
            &[],
        ),
        tool(
            "search",
            "Find where the book and the error codes talk about something. Returns the best \
             matching paragraphs, each with the topic to read or the error code to explain.",
            &json!({"query": text("Words to look for, such as `moved in a loop` or `E0344`.")}),
            &["query"],
        ),
        tool(
            "check",
            "Check a Gruv program and return every error as JSON: its code, message, location, \
             and the places that led to it (where a moved value was moved). Give `source`, the \
             text of the entry file, or `path`, a file on disk, whose imports are the `.gruv` \
             files in its folder. With `source`, `imports` are the other files, and `name` is \
             the entry's module name (default `main`).",
            &json!({
                "source": text("The text of the entry file."),
                "name": text("The module name of `source`, default `main`."),
                "path": text("The path of a .gruv file, instead of `source`."),
                "imports": imports_property(),
            }),
            &[],
        ),
        tool(
            "explain",
            "What an error code means, a program that gives it and the same program fixed.",
            &json!({"code": text("The error code, such as `E0344`.")}),
            &["code"],
        ),
        tool(
            "c",
            "The C that Gruv generates, for the whole file, for the items on some `lines`, or \
             for one `item`, with a `// from file.gruv:LINES` line before each part, and for \
             each part the Gruv and C line ranges. Only whole functions, structs and `raw` \
             items come out. Inputs are as for `check`. A program that does not pass `check` \
             gets its errors and no C.",
            &json!({
                "source": text("The text of the entry file."),
                "name": text("The module name of `source`, default `main`."),
                "path": text("The path of a .gruv file, instead of `source`."),
                "imports": imports_property(),
                "lines": text("Lines of the entry file, such as `3-9` or `4`."),
                "item": text("The name of a function or struct, instead of `lines`."),
            }),
            &[],
        ),
        tool(
            "signature",
            "How procs take their values (`@` own, `@mut`, `&` borrow, `&mut`) with their \
             types, what they return, whether they are `pub` or `raw`, and where they are; and \
             the fields of structs, whether they are `open`, and what they `has`. With a \
             `name` (`proc` or `module::proc`, or a struct) only that one, in any file; \
             without, everything in the entry file. Give `source` or `path` as for `check`.",
            &json!({
                "source": text("The text of the entry file."),
                "module": text("The module name of `source`, default `main`."),
                "path": text("The path of a .gruv file, instead of `source`."),
                "imports": imports_property(),
                "name": text("A proc or struct name, or `module::name`."),
            }),
            &[],
        ),
        tool(
            "inspect",
            "What the compiler knows at a `line` of the entry file (with a `column`, if the line \
             has several statements) or about a `name`. For a line: the variables in scope with \
             their type, how each is held (`own`, `own_mut`, `borrow`, `borrow_mut`), whether \
             it can be reassigned or written to, where it is declared, whether it is moved \
             before and after that statement (on every path, on some path, or not) and where, \
             and its last use. For a name: the variable (in each proc that has one), the proc \
             with its signature, what it calls and what calls it, or the struct with its \
             fields and abilities. A program with errors gets the errors at or before the \
             line. Give `source` or `path` as for `check`.",
            &json!({
                "source": text("The text of the entry file."),
                "module": text("The module name of `source`, default `main`."),
                "path": text("The path of a .gruv file, instead of `source`."),
                "imports": imports_property(),
                "line": json!({"type": "integer", "description": "A line of the entry file, from 1."}),
                "column": json!({"type": "integer", "description": "A column on that line, from 1."}),
                "name": text("A variable, proc or struct name, or `module::name`, instead of `line`."),
            }),
            &[],
        ),
        diff_tool(),
    ]
}

/// The description of `diff`.
fn diff_tool() -> Value {
    tool(
        "diff",
        "What a change did to the guarantees of a program, so that an error cannot be \
         made to go away unnoticed. Compares an `old` and a `new` program, which both have \
         to pass `check` (otherwise you get the errors of the old one, or of the new one, \
         and no diff). Returns the changes, each with its `kind`, `item`, `file`, `line` \
         and `detail`: raw_added, raw_removed, copy_added, copy_removed, func_became_proc, \
         proc_became_func, freeze_added, freeze_removed, leak_added, leak_removed, try_added, try_removed, param_changed, signature_changed, \
         item_added, item_removed, visibility_changed. Empty for code that only changed \
         in layout or comments.",
        &json!({
            "old": program_property("The old program."),
            "new": program_property("The new program."),
            "old_path": text("The path of the old entry file, instead of `old`."),
            "new_path": text("The path of the new entry file, instead of `new`."),
        }),
        &[],
    )
}

/// A program given as text, for `diff`.
fn program_property(about: &str) -> Value {
    json!({
        "type": "object",
        "description": about,
        "properties": {
            "source": text("The text of the entry file."),
            "name": text("The module name of `source`, default `main`."),
            "imports": imports_property(),
        },
        "required": ["source"],
    })
}

/// The `imports` property that the tools that take a program share.
fn imports_property() -> Value {
    json!({
        "type": "array",
        "description": "The other files of the program, for `source`.",
        "items": {
            "type": "object",
            "properties": {"name": {"type": "string"}, "text": {"type": "string"}},
            "required": ["name", "text"],
        },
    })
}

/// The description of one tool in the protocol's form.
fn tool(name: &str, description: &str, properties: &Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required},
    })
}

/// A property of a tool that is a string.
fn text(about: &str) -> Value {
    json!({"type": "string", "description": about})
}

/// Runs the tool `name` and returns its answer as text.
pub(crate) fn call(name: &str, arguments: &Map<String, Value>) -> Result<String> {
    match name {
        "learn" => learn(optional_string(arguments, "topic")?),
        "search" => Ok(search_text(required_string(arguments, "query")?)),
        "check" => check(arguments),
        "explain" => explain(required_string(arguments, "code")?),
        "c" => c::call(arguments),
        "signature" => signature::call(arguments),
        "inspect" => inspect::call(arguments),
        "diff" => diff::call(arguments),
        other => Err(Error::UnknownTool(other.to_owned())),
    }
}

pub(super) fn optional_string<'a>(
    arguments: &'a Map<String, Value>,
    key: &'static str,
) -> Result<Option<&'a str>> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(Error::WrongType(key, "a string")),
    }
}

fn required_string<'a>(arguments: &'a Map<String, Value>, key: &'static str) -> Result<&'a str> {
    optional_string(arguments, key)?.ok_or(Error::Missing(key))
}

/// The primer with the list of topics, or one topic.
pub(crate) fn learn(topic: Option<&str>) -> Result<String> {
    let Some(name) = topic else {
        let listed = book::topics()
            .iter()
            .map(|topic| format!("- `{}`: {}\n", topic.name, topic.title));
        let intro = "\n\n## Topics\n\nCall `learn` with a `topic` to read one, with examples:\n\n";
        let parts = [book::primer().trim_end().to_owned(), intro.to_owned()];
        return Ok(parts.into_iter().chain(listed).collect());
    };
    let found = book::find(name).ok_or_else(|| Error::UnknownTopic {
        name: name.to_owned(),
        topics: topic_names(),
    })?;
    Ok(found.text.clone())
}

fn topic_names() -> String {
    let names: Vec<_> = book::topics().iter().map(|topic| topic.name).collect();
    names.join(", ")
}

/// The matches for `query`, one per paragraph, with where to read more.
pub(crate) fn search_text(query: &str) -> String {
    let hits = search::search(query);
    if hits.is_empty() {
        return format!("Nothing matches `{query}`. Call `learn` for the topics.");
    }
    let found: Vec<String> = hits
        .into_iter()
        .map(|hit| {
            let how = if hit.source.starts_with('E') {
                format!("explain code={}", hit.source)
            } else if hit.source == "primer" {
                "learn".to_owned()
            } else {
                format!("learn topic={}", hit.source)
            };
            format!("[{how}]\n{}", hit.snippet)
        })
        .collect();
    found.join("\n\n")
}

/// The diagnostics of `arguments`, as JSON text.
fn check(arguments: &Map<String, Value>) -> Result<String> {
    let diagnostics = with_program(arguments, "name", query::check_sources, driver::check)?;
    Ok(diagnostics_json(&diagnostics))
}

/// Runs `on_source` on the program in `arguments` given as text, or `on_path` on the one given
/// as a path. The module name of the text is under `module_key`.
pub(super) fn with_program<T>(
    arguments: &Map<String, Value>,
    module_key: &'static str,
    on_source: impl FnOnce(Source<'_>, &[Source<'_>]) -> T,
    on_path: impl FnOnce(&Path) -> driver::Result<T>,
) -> Result<T> {
    let source = optional_string(arguments, "source")?;
    let path = optional_string(arguments, "path")?;
    let Some(text) = source else {
        let path = path.ok_or(Error::NothingToCheck)?;
        return Ok(on_path(Path::new(path))?);
    };
    let name = optional_string(arguments, module_key)?.unwrap_or(DEFAULT_NAME);
    let imports = match arguments.get("imports") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(files)) => files.iter().map(import).collect::<Result<_>>()?,
        Some(_) => return Err(Error::WrongType("imports", "a list of {name, text}")),
    };
    let sources: Vec<_> = imports
        .iter()
        .map(|(name, text)| Source { name, text })
        .collect();
    Ok(on_source(Source { name, text }, &sources))
}

fn import(file: &Value) -> Result<(&str, &str)> {
    let field = |key| file.get(key).and_then(Value::as_str);
    field("name")
        .zip(field("text"))
        .ok_or(Error::WrongType("imports", "a list of {name, text}"))
}

/// The errors as JSON text: whether the program is fine, and each error with its code,
/// message, place and chain.
pub(crate) fn diagnostics_json(diagnostics: &[Diagnostic]) -> String {
    let place = |location: &query::Location| {
        json!({
            "file": &*location.file,
            "line": location.position.line,
            "column": location.position.col,
        })
    };
    let errors: Vec<Value> = diagnostics
        .iter()
        .map(|diagnostic| {
            let chain: Vec<Value> = diagnostic
                .chain
                .iter()
                .map(|link| json!({"at": place(&link.location), "note": link.note}))
                .collect();
            json!({
                "code": diagnostic.code.as_str(),
                "message": diagnostic.message,
                "at": place(&diagnostic.location),
                "chain": chain,
            })
        })
        .collect();
    pretty(&json!({"ok": errors.is_empty(), "errors": errors}))
}

/// `value` as indented JSON text.
pub(super) fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

/// What a code means, with a program that gives it and the same program fixed.
pub(crate) fn explain(text: &str) -> Result<String> {
    let code = query::find_code(text).ok_or_else(|| Error::UnknownCode(text.to_owned()))?;
    let mut parts = vec![format!("{}: {}\n", code.as_str(), code.meaning())];
    let Some(example) = examples::find(code) else {
        parts.push("\nThere is no example for this code.\n".to_owned());
        return Ok(parts.concat());
    };
    if let Some(reason) = &example.none {
        parts.push(format!("\nNo example: {reason}\n"));
    }
    if let Some(wrong) = &example.wrong {
        parts.push(format!("\nWrong:\n\n{}", wrong.show()));
        let says = wrong.check().into_iter().next();
        parts.extend(says.map(|first| format!("\nThe compiler says: {}\n", first.message)));
    }
    if let Some(right) = &example.right {
        parts.push(format!("\nRight:\n\n{}", right.show()));
    }
    Ok(parts.concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(value: &Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn learn_without_a_topic_gives_the_primer_and_the_topics() {
        let text = learn(None).unwrap();
        assert!(text.contains("Ownership"));
        assert!(text.contains("- `borrows`: 8. Lending with `&`"));
        assert!(text.contains("- `flags`"));
    }

    #[test]
    fn learn_with_an_unknown_topic_lists_the_topics() {
        let message = learn(Some("zzz")).unwrap_err().to_string();
        assert!(
            message.contains("borrows") && message.contains("raw"),
            "{message}"
        );
    }

    #[test]
    fn primer_examples_are_programs_that_check() {
        let mut blocks = 0;
        let mut files: Vec<(String, String)> = Vec::new();
        for block in book::primer().split("```gruv\n").skip(1) {
            let program = block.split("```").next().unwrap();
            // `// file NAME.gruv` on the first line: a module that the next program imports
            if let Some(name) = program
                .strip_prefix("// file ")
                .and_then(|rest| rest.lines().next())
                .and_then(|line| line.strip_suffix(".gruv"))
            {
                files.push((name.to_owned(), program.to_owned()));
                continue;
            }
            let imports: Vec<_> = files
                .iter()
                .map(|(name, text)| Source { name, text })
                .collect();
            let found = query::check_sources(
                Source {
                    name: "main",
                    text: program,
                },
                &imports,
            );
            assert!(found.is_empty(), "{program}\n{found:?}");
            blocks += 1;
        }
        assert!(blocks >= 3);
        assert!(
            !files.is_empty(),
            "the primer shows a file that is imported"
        );
    }

    #[test]
    fn primer_diff_example_gives_the_changes_it_shows() {
        let block = |marker: &str| {
            book::primer()
                .split("```")
                .find(|block| block.contains(marker))
                .and_then(|block| block.split_once('\n'))
                .map(|(_, text)| text)
                .unwrap()
        };
        let source = |text| Source { name: "main", text };
        let changes = query::diff(
            (source(block("// before")), &[]),
            (source(block("// after")), &[]),
        )
        .unwrap();
        let shown = diff::text_of(&changes);
        assert_eq!(shown, block("main.gruv:2: copy_added"));
    }

    #[test]
    fn primer_teaches_the_module_path_and_the_number_patterns() {
        let primer = book::primer();
        for needed in [
            "shapes::item",
            "never `.`",
            "return n.copy();",
            "x = x + 1;",
            "`E0417`",
            "ok: no errors in FILE",
            "## Mistakes to expect",
        ] {
            assert!(primer.contains(needed), "the primer says `{needed}`");
        }
    }

    #[test]
    fn check_returns_the_codes_as_json() {
        let source = "proc main() @i32 { let a = 1; let b = a; return a.copy(); }";
        let text = check(&args(&json!({"source": source}))).unwrap();
        let report: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(report["ok"], false);
        assert_eq!(report["errors"][0]["code"], "E0341");
        assert_eq!(report["errors"][0]["at"]["line"], 1);
    }

    #[test]
    fn check_accepts_imports_and_a_good_program_is_ok() {
        let arguments = args(&json!({
            "source": "import a;\nproc main() { a::f(); }",
            "imports": [{"name": "a", "text": "pub proc f() {}"}],
        }));
        let report: Value = serde_json::from_str(&check(&arguments).unwrap()).unwrap();
        assert_eq!(report["ok"], true);
        assert_eq!(report["errors"], json!([]));
    }

    #[test]
    fn check_says_what_is_missing_or_wrong() {
        assert!(matches!(
            check(&args(&json!({}))),
            Err(Error::NothingToCheck)
        ));
        let bad = args(&json!({"source": 3}));
        assert!(matches!(check(&bad), Err(Error::WrongType("source", _))));
    }

    const TWO: &str = "proc twice(a: @i32) @i32 {\n    return a * 2;\n}\n\nproc main() { }\n";

    fn json_call(tool: &str, value: &Value) -> Value {
        serde_json::from_str(&call(tool, &args(value)).unwrap()).unwrap()
    }

    #[test]
    fn c_returns_the_c_and_the_line_ranges_of_each_part() {
        let report = json_call("c", &json!({"source": TWO, "lines": "2"}));
        assert_eq!(report["ok"], true);
        let c = report["c"].as_str().unwrap();
        assert!(c.starts_with("// from main.gruv:1-3\n"), "{c}");
        let parts = report["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0]["name"], "twice");
        assert_eq!(parts[0]["kind"], "proc");
        assert_eq!(parts[0]["gruv"]["first"], 1);
        assert_eq!(parts[0]["gruv"]["last"], 3);
        assert_eq!(parts[0]["c"]["file"], "main.c");
        assert!(parts[0]["c"]["last"].as_u64() >= parts[0]["c"]["first"].as_u64());
        let by_item = json_call("c", &json!({"source": TWO, "item": "twice"}));
        assert_eq!(by_item["parts"], report["parts"]);
        let whole = json_call("c", &json!({"source": TWO}));
        assert_eq!(whole["parts"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn c_of_a_program_with_errors_is_its_diagnostics() {
        let report = json_call(
            "c",
            &json!({"source": "proc main() { let x: @i32 = true; }"}),
        );
        assert_eq!(report["ok"], false);
        assert_eq!(report["errors"][0]["code"], "E0312");
        assert!(report.get("c").is_none() && report.get("parts").is_none());
        let nothing = json_call("c", &json!({"source": TWO, "item": "nope"}));
        assert_eq!(nothing["errors"][0]["code"], "E0009");
    }

    #[test]
    fn c_says_what_is_wrong_with_its_inputs() {
        let both = json!({"source": TWO, "lines": "1", "item": "twice"});
        assert!(matches!(
            call("c", &args(&both)),
            Err(Error::BothLinesAndItem)
        ));
        for lines in ["x", "5-2", "0"] {
            let bad = args(&json!({"source": TWO, "lines": lines}));
            assert!(
                matches!(call("c", &bad), Err(Error::BadLines(_))),
                "{lines}"
            );
        }
        assert!(matches!(call("c", &Map::new()), Err(Error::NothingToCheck)));
    }

    #[test]
    fn signature_returns_procs_and_structs_as_json() {
        let source = "struct P { x: @i32 }\n\nproc get(p: &P) @i32 { return p.x.copy(); }\nproc main() { }\n";
        let all = json_call("signature", &json!({"source": source}));
        assert_eq!(all["ok"], true);
        assert_eq!(all["procs"].as_array().unwrap().len(), 2);
        let get = &all["procs"][0];
        assert_eq!(get["name"], "get");
        assert_eq!(get["visibility"], "private");
        assert_eq!(get["method_of"], "P");
        assert_eq!(get["params"][0]["how"], "borrow");
        assert_eq!(get["params"][0]["name"], "p");
        assert_eq!(get["line"], 3);
        assert_eq!(all["structs"][0]["fields"][0]["held"], "own");
        let one = json_call("signature", &json!({"source": source, "name": "main::get"}));
        assert_eq!(one["procs"].as_array().unwrap().len(), 1);
        assert_eq!(one["structs"], json!([]));
        let named = json_call(
            "signature",
            &json!({"source": source, "module": "app", "name": "app::get"}),
        );
        assert_eq!(named["procs"][0]["module"], "app");
    }

    #[test]
    fn signature_of_a_program_with_errors_is_its_diagnostics() {
        let report = json_call(
            "signature",
            &json!({"source": "proc main() { let x = nothing; }"}),
        );
        assert_eq!(report["ok"], false);
        assert_eq!(report["errors"][0]["code"], "E0307");
        assert!(matches!(
            call("signature", &Map::new()),
            Err(Error::NothingToCheck)
        ));
    }

    const MOVED: &str = "struct P { x: @i32 }\n\nproc eat(p: @P) {\n}\n\nproc main() {\n    let a = P { x: 1 };\n    eat(@a);\n    let n = 1;\n}\n";

    #[test]
    fn inspect_a_line_says_what_is_moved_there() {
        let report = json_call("inspect", &json!({"source": MOVED, "line": 9}));
        assert_eq!(report["ok"], true);
        assert_eq!(report["proc"], "main");
        let first = &report["variables"][0];
        assert_eq!(first["name"], "a");
        assert_eq!(first["type"], "P");
        assert_eq!(first["how"], "own");
        assert_eq!(first["moved"]["state"], "every_path");
        assert_eq!(first["moved"]["at"]["line"], 8);
        assert_eq!(first["owner"], "moved");
        assert_eq!(first["declared"]["line"], 7);
        assert_eq!(report["variables"][1]["name"], "n");
        let before = json_call("inspect", &json!({"source": MOVED, "line": 8}));
        assert_eq!(before["variables"][0]["moved"]["state"], "no");
        assert_eq!(before["variables"][0]["moved_after"]["state"], "every_path");
        assert_eq!(before["variables"][0]["owner"], "still owned");
    }

    const OWNED: &str = "raw {\n    #include <stdlib.h>\n}\n\nraw alloc(n: @usize) @*c::void {\n    return malloc(n);\n}\n\nproc main() {\n    let p = alloc(4);\n    let n = 1;\n    @p.free();\n    let m = 2;\n    let q = alloc(4);\n    @q.leak();\n}\n";

    #[test]
    fn inspect_says_what_is_still_due_to_be_freed_moved_or_leaked() {
        let report = json_call("inspect", &json!({"source": OWNED, "line": 11}));
        let owner = &report["variables"][0];
        assert_eq!(owner["name"], "p");
        assert_eq!(owner["due"]["state"], "every_path", "{report}");
        assert_eq!(owner["due"]["last_use"]["line"], 10);
        assert_eq!(owner["due_after"]["state"], "every_path");
        assert_eq!(
            report["variables"][1]["due"]["state"], "no",
            "a number owes nothing"
        );
        let freed = json_call("inspect", &json!({"source": OWNED, "line": 13}));
        let owner = &freed["variables"][0];
        assert_eq!(owner["due"]["state"], "no");
        assert_eq!(owner["moved"]["state"], "every_path");
        assert_eq!(owner["disposal"], "freed");
        let leaked = json_call("inspect", &json!({"source": OWNED, "line": 15}));
        assert_eq!(leaked["variables"][3]["name"], "q");
        assert_eq!(leaked["variables"][3]["due"]["state"], "every_path");
        assert_eq!(leaked["variables"][3]["due_after"]["state"], "no");
        assert_eq!(leaked["variables"][3]["disposal"], "leaked");
    }

    const TRIED: &str = "proc half(n: @i32) @Result<@i32, @i32> {\n    return Result::Ok(n / 2);\n}\n\nproc run() @Result<@i32, @i32> {\n    let a = half(8)?;\n    let b = half(a.copy())? {\n        out 0;\n    };\n    return Result::Ok(b.copy());\n}\n\nproc main() {\n}\n";

    #[test]
    fn inspect_shows_what_is_declared_by_a_question_mark_and_its_handler() {
        let report = json_call("inspect", &json!({"source": TRIED, "line": 10}));
        assert_eq!(report["ok"], true, "{report}");
        assert_eq!(report["proc"], "run");
        let names: Vec<&str> = report["variables"]
            .as_array()
            .unwrap()
            .iter()
            .map(|variable| variable["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["a", "b"], "the values of the two `?`");
        assert_eq!(report["variables"][0]["type"], "i32");
        let calls = json_call("inspect", &json!({"source": TRIED, "name": "half"}));
        assert_eq!(calls["procs"][0]["called_by"][0], "main::run", "{calls}");
        let run = json_call("inspect", &json!({"source": TRIED, "name": "run"}));
        assert_eq!(run["procs"][0]["calls"][0], "main::half", "{run}");
    }

    #[test]
    fn c_of_a_question_mark_returns_the_failure_from_the_proc() {
        let report = json_call("c", &json!({"source": TRIED, "item": "run"}));
        assert_eq!(report["ok"], true, "{report}");
        let c = report["c"].as_str().unwrap();
        assert!(c.contains("_try = "), "the value is kept: {c}");
        assert!(c.contains(".tag == "), "its variant is looked at: {c}");
        assert!(c.contains("return (("), "the failure is returned: {c}");
        assert!(c.contains("goto "), "`out` leaves the handler block: {c}");
    }

    #[test]
    fn inspect_a_name_gives_the_proc_and_its_callers() {
        let report = json_call("inspect", &json!({"source": MOVED, "name": "eat"}));
        assert_eq!(report["procs"][0]["name"], "eat");
        assert_eq!(report["procs"][0]["called_by"], json!(["main::main"]));
        assert_eq!(report["procs"][0]["params"][0]["how"], "own");
        let item = json_call("inspect", &json!({"source": MOVED, "name": "P"}));
        assert_eq!(item["structs"][0]["fields"][0]["name"], "x");
    }

    #[test]
    fn inspect_with_errors_gives_diagnostics_and_bad_input_is_refused() {
        let broken = "proc main() {\n    let x: @i32 = true;\n}\n";
        let report = json_call("inspect", &json!({"source": broken, "line": 2}));
        assert_eq!(report["ok"], false);
        assert_eq!(report["errors"][0]["code"], "E0312");
        let outside = json_call("inspect", &json!({"source": MOVED, "line": 1}));
        assert_eq!(outside["errors"][0]["code"], "E0009");
        for arguments in [
            json!({"source": MOVED}),
            json!({"source": MOVED, "column": 3}),
        ] {
            let none = call("inspect", &args(&arguments));
            assert!(matches!(none, Err(Error::NothingToInspect)), "{arguments}");
        }
        let both = args(&json!({"source": MOVED, "line": 1, "name": "main"}));
        assert!(matches!(
            call("inspect", &both),
            Err(Error::BothLineAndName)
        ));
        for line in [json!(0), json!("3"), json!(-1)] {
            let bad = args(&json!({"source": MOVED, "line": line}));
            assert!(matches!(
                call("inspect", &bad),
                Err(Error::WrongType("line", _))
            ));
        }
    }

    #[test]
    fn explain_gives_the_meaning_and_both_programs() {
        let text = explain("e0344").unwrap();
        assert!(text.starts_with("E0344: "));
        assert!(text.contains("Wrong:") && text.contains("Right:"));
        assert!(text.contains("The compiler says: "));
    }

    #[test]
    fn explain_says_when_a_code_has_no_example() {
        let text = explain("E0006").unwrap();
        assert!(text.contains("No example: "), "{text}");
        assert!(matches!(explain("E9999"), Err(Error::UnknownCode(_))));
    }

    #[test]
    fn every_tool_in_the_list_can_be_called() {
        for tool in list() {
            let name = tool["name"].as_str().unwrap();
            let missing = call(name, &Map::new());
            assert!(!matches!(missing, Err(Error::UnknownTool(_))), "{name}");
        }
    }
}
