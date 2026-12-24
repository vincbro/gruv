//! The `signature` tool: how procs take and return their values, and what structs hold.

use std::result;

use serde_json::{Map, Value, json};

use super::{Result, tools};
use crate::{
    ast::Visibility,
    check::ir::Mode,
    driver,
    query::{
        self, Diagnostic, EnumSignature, FieldSignature, ParamSignature, ProcSignature, Signatures,
        StructSignature, VariantSignature,
    },
};

/// The signatures that `arguments` ask for, as JSON text, or the errors of the program as
/// `check` gives them.
pub(super) fn call(arguments: &Map<String, Value>) -> Result<String> {
    let name = tools::optional_string(arguments, "name")?;
    let answer = tools::with_program(
        arguments,
        "module",
        |entry, imports| query::signatures(entry, imports, name),
        |path| driver::signatures(path, name),
    )?;
    Ok(json_of(&answer))
}

/// The answer as JSON text: every proc and struct asked for, or the errors.
pub(crate) fn json_of(answer: &result::Result<Signatures, Vec<Diagnostic>>) -> String {
    match answer {
        Ok(found) => tools::pretty(&json!({
            "ok": true,
            "procs": found.procs.iter().map(proc_json).collect::<Vec<_>>(),
            "structs": found.structs.iter().map(struct_json).collect::<Vec<_>>(),
            "enums": found.enums.iter().map(enum_json).collect::<Vec<_>>(),
        })),
        Err(diagnostics) => tools::diagnostics_json(diagnostics),
    }
}

fn visibility(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Private => "private",
        Visibility::Public => "pub",
    }
}

pub(super) fn proc_json(proc: &ProcSignature) -> Value {
    json!({
        "name": &*proc.name,
        "generics": proc.generics,
        "module": &*proc.module,
        "visibility": visibility(proc.visibility),
        "raw": proc.raw,
        "method_of": proc.method_of.as_deref(),
        "params": proc.params.iter().map(param).collect::<Vec<_>>(),
        "returns": proc.returns,
        "file": &*proc.file,
        "line": proc.lines.first,
        "end_line": proc.lines.last,
    })
}

fn param(param: &ParamSignature) -> Value {
    let (how, mark) = match param.mode {
        Mode::Own => ("own", "@"),
        Mode::OwnMut => ("own_mut", "@mut"),
        Mode::Ref => ("borrow", "&"),
        Mode::RefMut => ("borrow_mut", "&mut"),
        Mode::Frozen => ("frozen", "#"),
    };
    json!({"name": &*param.name, "type": param.ty, "how": how, "mark": mark})
}

pub(super) fn struct_json(item: &StructSignature) -> Value {
    json!({
        "name": &*item.name,
        "generics": item.generics,
        "module": &*item.module,
        "visibility": visibility(item.visibility),
        "open": item.open,
        "abilities": if item.copy { vec!["Copy"] } else { Vec::new() },
        "fields": item.fields.iter().map(field).collect::<Vec<_>>(),
        "file": &*item.file,
        "line": item.lines.first,
        "end_line": item.lines.last,
    })
}

pub(super) fn enum_json(item: &EnumSignature) -> Value {
    json!({
        "name": &*item.name,
        "generics": item.generics,
        "module": &*item.module,
        "visibility": visibility(item.visibility),
        "abilities": if item.copy { vec!["Copy"] } else { Vec::new() },
        "variants": item.variants.iter().map(variant).collect::<Vec<_>>(),
        "file": &*item.file,
        "line": item.lines.first,
        "end_line": item.lines.last,
    })
}

/// A variant holds its data by value, in order: `data` is the type of each piece.
fn variant(variant: &VariantSignature) -> Value {
    json!({"name": &*variant.name, "data": variant.data})
}

/// A field is held by the struct (`own`), and `mut` when it can be written to. A field that
/// borrows does not exist yet.
fn field(field: &FieldSignature) -> Value {
    let held = if field.mutable { "mut" } else { "own" };
    json!({"name": &*field.name, "type": field.ty, "held": held})
}
