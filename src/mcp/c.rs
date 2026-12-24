//! The `c` tool: the C that a part of a program became, with the Gruv lines it came from.

use std::result;

use serde_json::{Map, Value, json};

use super::{Error, Result, tools};
use crate::{
    driver,
    emit::PartKind,
    query::{self, CCode, CPart, Diagnostic, Selection},
};

/// The C that `arguments` ask for, as JSON text, or the errors of the program as `check` gives
/// them.
pub(super) fn call(arguments: &Map<String, Value>) -> Result<String> {
    let lines = tools::optional_string(arguments, "lines")?
        .map(query::parse_lines)
        .transpose()
        .map_err(Error::BadLines)?;
    let item = tools::optional_string(arguments, "item")?;
    let selection = match (lines, item) {
        (Some(_), Some(_)) => return Err(Error::BothLinesAndItem),
        (Some((first, last)), None) => Selection::Lines { first, last },
        (None, Some(name)) => Selection::Item(name),
        (None, None) => Selection::Whole,
    };
    let answer = tools::with_program(
        arguments,
        "name",
        |entry, imports| query::c_for(entry, imports, &selection),
        |path| driver::c_for(path, &selection),
    )?;
    Ok(json_of(&answer))
}

/// The answer as JSON text: the C and where each part came from, or the errors.
pub(crate) fn json_of(answer: &result::Result<CCode, Vec<Diagnostic>>) -> String {
    match answer {
        Ok(code) => tools::pretty(&json!({
            "ok": true,
            "c": code.render(),
            "parts": code.parts.iter().map(part).collect::<Vec<_>>(),
        })),
        Err(diagnostics) => tools::diagnostics_json(diagnostics),
    }
}

fn part(part: &CPart) -> Value {
    let kind = match part.kind {
        PartKind::Struct => "struct",
        PartKind::Enum => "enum",
        PartKind::Proc => "proc",
        PartKind::Raw => "raw",
    };
    json!({
        "kind": kind,
        "name": &*part.name,
        "gruv": {
            "file": &*part.gruv_file,
            "first": part.gruv_lines.first,
            "last": part.gruv_lines.last,
        },
        "c": {
            "file": &*part.c_file,
            "first": part.c_lines.first,
            "last": part.c_lines.last,
        },
        "text": part.text,
    })
}
