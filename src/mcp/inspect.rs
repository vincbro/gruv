//! The `inspect` tool: what the compiler knows at a line of a program, or about a name.

use std::result;

use serde_json::{Map, Value, json};

use super::{Error, Result, signature, tools};
use crate::{
    ast::Position,
    check::{Disposal, Held},
    driver,
    query::{self, Diagnostic, Due, Inspection, Moved, ProcFact, Target, VariableFact},
};

/// What `arguments` ask about, as JSON text, or the errors of the program as `check` gives
/// them.
pub(super) fn call(arguments: &Map<String, Value>) -> Result<String> {
    let line = optional_number(arguments, "line")?;
    let column = optional_number(arguments, "column")?;
    let name = tools::optional_string(arguments, "name")?;
    let target = match (line, name) {
        (Some(_), Some(_)) => return Err(Error::BothLineAndName),
        (Some(line), None) => Target::Line { line, column },
        (None, Some(name)) => Target::Name(name),
        (None, None) => return Err(Error::NothingToInspect),
    };
    if column.is_some() && line.is_none() {
        return Err(Error::NothingToInspect);
    }
    let answer = tools::with_program(
        arguments,
        "module",
        |entry, imports| query::inspect(entry, imports, target),
        |path| driver::inspect(path, target),
    )?;
    Ok(json_of(&answer))
}

/// A positive whole number argument, if there is one.
fn optional_number(arguments: &Map<String, Value>, key: &'static str) -> Result<Option<u32>> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .and_then(|number| u32::try_from(number).ok())
            .filter(|number| *number > 0)
            .map(Some)
            .ok_or(Error::WrongType(key, "a whole number from 1")),
    }
}

/// The answer as JSON text: what was found, or the errors.
pub(crate) fn json_of(answer: &result::Result<Inspection, Vec<Diagnostic>>) -> String {
    match answer {
        Ok(found) => tools::pretty(&json!({
            "ok": true,
            "proc": found.proc.as_deref(),
            "statement": found.statement.map(place),
            "variables": found.variables.iter().map(variable).collect::<Vec<_>>(),
            "procs": found.procs.iter().map(proc).collect::<Vec<_>>(),
            "structs": found.structs.iter().map(signature::struct_json).collect::<Vec<_>>(),
            "enums": found.enums.iter().map(signature::enum_json).collect::<Vec<_>>(),
        })),
        Err(diagnostics) => tools::diagnostics_json(diagnostics),
    }
}

fn place(position: Position) -> Value {
    json!({"line": position.line, "column": position.col})
}

fn moved(moved: Moved) -> Value {
    match moved {
        Moved::No => json!({"state": "no"}),
        Moved::SomePath(at) => json!({"state": "some_path", "at": place(at)}),
        Moved::EveryPath(at) => json!({"state": "every_path", "at": place(at)}),
    }
}

fn due(due: Due) -> Value {
    match due {
        Due::No => json!({"state": "no"}),
        Due::SomePath(last) => json!({"state": "some_path", "last_use": place(last)}),
        Due::EveryPath(last) => json!({"state": "every_path", "last_use": place(last)}),
    }
}

/// What a variable is, as far as being moved goes. What it still owes, a `free`, a move or a
/// `leak`, is `due`.
fn owner(held: Held, state: Moved) -> &'static str {
    match (held, state) {
        (Held::Borrow | Held::BorrowMut, _) => "borrowed, not owned",
        (_, Moved::EveryPath(_)) => "moved",
        (_, Moved::SomePath(_)) => "moved on some path",
        (_, Moved::No) => "still owned",
    }
}

fn variable(variable: &VariableFact) -> Value {
    let how = match variable.held {
        Held::Own => "own",
        Held::OwnMut => "own_mut",
        Held::Borrow => "borrow",
        Held::BorrowMut => "borrow_mut",
        Held::Frozen => "frozen",
    };
    json!({
        "name": &*variable.name,
        "proc": &*variable.proc,
        "file": &*variable.file,
        "type": &*variable.ty,
        "how": how,
        "reassignable": variable.reassignable,
        "writable": variable.writable,
        "parameter": variable.param,
        "declared": place(variable.declared),
        "moved": moved(variable.moved),
        "moved_after": moved(variable.moved_after),
        "owner": owner(variable.held, variable.moved),
        "disposal": variable.disposal.map(|how| match how {
            Disposal::Moved => "moved",
            Disposal::Freed => "freed",
            Disposal::Leaked => "leaked",
        }),
        "due": due(variable.due),
        "due_after": due(variable.due_after),
        "last_use": variable.last_use.map(place),
    })
}

fn proc(fact: &ProcFact) -> Value {
    let mut value = signature::proc_json(&fact.signature);
    value["calls"] = json!(fact.calls.iter().map(|name| &**name).collect::<Vec<_>>());
    value["called_by"] = json!(
        fact.called_by
            .iter()
            .map(|name| &**name)
            .collect::<Vec<_>>()
    );
    value
}
