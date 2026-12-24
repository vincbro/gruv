//! The `diff` tool: what a change did to the guarantees of a program.

use std::result;

use serde_json::{Map, Value, json};

use super::{Error, Result, tools};
use crate::{
    driver::{self, Program},
    query::{self, Change, Diagnostic},
};

/// What changed between the programs that `arguments` name, as JSON text, or the errors of
/// the one that does not check, as `check` gives them.
pub(super) fn call(arguments: &Map<String, Value>) -> Result<String> {
    let old = program(arguments, "old")?;
    let new = program(arguments, "new")?;
    let answer = query::diff((old.entry(), &old.imports()), (new.entry(), &new.imports()));
    Ok(json_of(&answer))
}

/// The program on one side: an object `{source, imports, name}` under `side`, or a file at
/// `side_path`.
fn program(arguments: &Map<String, Value>, side: &'static str) -> Result<Program> {
    let path_key = if side == "old" {
        "old_path"
    } else {
        "new_path"
    };
    let given = match arguments.get(side) {
        None | Some(Value::Null) => None,
        Some(Value::Object(object)) => Some(object.clone()),
        Some(_) => return Err(Error::WrongType(side, "an object with `source`")),
    };
    let given = match (given, tools::optional_string(arguments, path_key)?) {
        (Some(_), Some(_)) => return Err(Error::BothSides(side)),
        (Some(object), None) => object,
        (None, Some(path)) => Map::from_iter([("path".to_owned(), json!(path))]),
        (None, None) => return Err(Error::NoSide(side)),
    };
    tools::with_program(&given, "name", Program::from_sources, driver::read_program)
}

/// The answer as JSON text: the changes, or the errors.
pub(crate) fn json_of(answer: &result::Result<Vec<Change>, Vec<Diagnostic>>) -> String {
    match answer {
        Ok(changes) => tools::pretty(&json!({
            "ok": true,
            "changes": changes.iter().map(change).collect::<Vec<_>>(),
        })),
        Err(diagnostics) => tools::diagnostics_json(diagnostics),
    }
}

fn change(change: &Change) -> Value {
    json!({
        "kind": change.kind.as_str(),
        "item": change.item,
        "file": &*change.file,
        "line": change.line,
        "detail": change.detail,
    })
}

/// The changes as a person reads them, one per line.
pub(crate) fn text_of(changes: &[Change]) -> String {
    if changes.is_empty() {
        return "no changes to the guarantees\n".to_owned();
    }
    let lines: Vec<_> = changes.iter().map(ToString::to_string).collect();
    lines.join("\n") + "\n"
}
