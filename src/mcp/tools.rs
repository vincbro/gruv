//! The tools: what each one takes and gives, as text for an agent.
//!
//! Every tool is also a command, so a tool is a function from its arguments to text, and the
//! protocol in `rpc.rs` and the command line both call it.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::{Error, Result, book, examples, search};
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
                "imports": {
                    "type": "array",
                    "description": "The other files of the program, for `source`.",
                    "items": {
                        "type": "object",
                        "properties": {"name": {"type": "string"}, "text": {"type": "string"}},
                        "required": ["name", "text"],
                    },
                },
            }),
            &[],
        ),
        tool(
            "explain",
            "What an error code means, a program that gives it and the same program fixed.",
            &json!({"code": text("The error code, such as `E0344`.")}),
            &["code"],
        ),
    ]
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
        other => Err(Error::UnknownTool(other.to_owned())),
    }
}

fn optional_string<'a>(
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
    let diagnostics = match (
        optional_string(arguments, "source")?,
        optional_string(arguments, "path")?,
    ) {
        (Some(source), _) => check_source(source, arguments)?,
        (None, Some(path)) => driver::check(Path::new(path))?,
        (None, None) => return Err(Error::NothingToCheck),
    };
    Ok(diagnostics_json(&diagnostics))
}

fn check_source(source: &str, arguments: &Map<String, Value>) -> Result<Vec<Diagnostic>> {
    let name = optional_string(arguments, "name")?.unwrap_or(DEFAULT_NAME);
    let imports = match arguments.get("imports") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(files)) => files.iter().map(import).collect::<Result<_>>()?,
        Some(_) => return Err(Error::WrongType("imports", "a list of {name, text}")),
    };
    let sources: Vec<_> = imports
        .iter()
        .map(|(name, text)| Source { name, text })
        .collect();
    Ok(query::check_sources(
        Source { name, text: source },
        &sources,
    ))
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
    let report = json!({"ok": errors.is_empty(), "errors": errors});
    serde_json::to_string_pretty(&report).unwrap_or_else(|_| report.to_string())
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
        for block in book::primer().split("```gruv\n").skip(1) {
            let program = block.split("```").next().unwrap();
            let found = query::check_sources(
                Source {
                    name: "main",
                    text: program,
                },
                &[],
            );
            assert!(found.is_empty(), "{program}\n{found:?}");
            blocks += 1;
        }
        assert!(blocks >= 2);
    }

    #[test]
    fn check_returns_the_codes_as_json() {
        let source = "proc main() i32 { let a = 1; let b = a; return a.copy(); }";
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
