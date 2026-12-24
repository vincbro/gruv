//! The generated cleanup of types that own memory.
//!
//! `@x.free()` releases what `x` owns: a pointer is passed to C's `free`, a struct frees each
//! of its fields that owns memory, and an enum frees the data of the variant it holds. `@x.leak()`
//! walks the same way but hands each pointer to `gruv_keep`, which keeps it reachable from a
//! global, so a leak that is written down is not a leak to a tool that looks for memory that
//! nothing points to.

use std::fmt::Write;

use super::{enum_name, field_name, mangled, struct_name, tag_name};
use crate::check::ir::{EnumId, StructId, Type, Types};

/// What is done to each pointer a value owns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Free,
    Leak,
}

impl Action {
    fn word(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Leak => "leak",
        }
    }

    /// The C that does it to one pointer.
    fn pointer(self, value: &str) -> String {
        match self {
            Self::Free => format!("free({value})"),
            Self::Leak => format!("gruv_keep({value})"),
        }
    }
}

/// Whether a value of `ty` owns memory.
pub(super) fn owes(ty: Type, types: Types<'_>) -> bool {
    match ty.thaw() {
        Type::Ptr(_) => true,
        Type::Struct(id) => types.structs[id.0]
            .fields
            .iter()
            .any(|field| owes(field.ty, types)),
        Type::Enum(id) => types.enums[id.0]
            .variants
            .iter()
            .flat_map(|variant| &variant.data)
            .any(|ty| owes(*ty, types)),
        _ => false,
    }
}

/// The C statement that does `action` to `value`, which has type `ty`, or `None` when the
/// value owns nothing.
pub(super) fn statement(action: Action, ty: Type, value: &str, types: Types<'_>) -> Option<String> {
    if !owes(ty, types) {
        return None;
    }
    Some(match ty.thaw() {
        Type::Ptr(_) => action.pointer(value),
        other => format!("gruv_{}_{}({value})", action.word(), mangled(other, types)),
    })
}

/// The runtime for leaks, then a function for each type that owns memory and is built, for
/// each action. The prototypes come first, since a type's function calls those of its fields.
pub(super) fn definitions(types: Types<'_>) -> String {
    let mut text = "\n#include <stdlib.h>\n\n\
typedef struct gruv_kept {\n    void *pointer;\n    struct gruv_kept *next;\n} gruv_kept;\n\n\
[[maybe_unused]] static gruv_kept *gruv_kept_head;\n\n\
[[maybe_unused]] static void gruv_keep(void *pointer) {\n\
    gruv_kept *node = malloc(sizeof *node);\n\
    if (node == nullptr) {\n        return;\n    }\n\
    node->pointer = pointer;\n    node->next = gruv_kept_head;\n    gruv_kept_head = node;\n}\n"
        .to_owned();
    let owners = owning_types(types);
    for action in [Action::Free, Action::Leak] {
        for (ty, c_name) in &owners {
            let name = mangled(*ty, types);
            writeln!(
                text,
                "[[maybe_unused]] static void gruv_{}_{name}({c_name} v);",
                action.word()
            )
            .expect("writing to a String cannot fail");
        }
    }
    for action in [Action::Free, Action::Leak] {
        for (ty, c_name) in &owners {
            let name = mangled(*ty, types);
            let body = body(action, *ty, types);
            write!(
                text,
                "\n[[maybe_unused]] static void gruv_{}_{name}({c_name} v) {{\n{body}}}\n",
                action.word()
            )
            .expect("writing to a String cannot fail");
        }
    }
    text
}

/// The structs and enums that are built and own memory, with their C names.
fn owning_types(types: Types<'_>) -> Vec<(Type, String)> {
    let structs = types
        .structs
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let ty = Type::Struct(StructId(index));
            (item.generic.is_concrete() && owes(ty, types)).then(|| (ty, struct_name(item, types)))
        });
    let enums = types.enums.iter().enumerate().filter_map(|(index, item)| {
        let ty = Type::Enum(EnumId(index));
        (item.generic.is_concrete() && owes(ty, types)).then(|| (ty, enum_name(item, types)))
    });
    structs.chain(enums).collect()
}

fn body(action: Action, ty: Type, types: Types<'_>) -> String {
    let mut text = String::new();
    match ty {
        Type::Struct(id) => {
            for field in &types.structs[id.0].fields {
                let value = format!("v.{}", field_name(&field.name));
                if let Some(stmt) = statement(action, field.ty, &value, types) {
                    writeln!(text, "    {stmt};").expect("writing to a String cannot fail");
                }
            }
        }
        Type::Enum(id) => {
            let definition = &types.enums[id.0];
            writeln!(text, "    switch (v.tag) {{").expect("writing to a String cannot fail");
            for variant in &definition.variants {
                let tag = tag_name(definition, &variant.name, types);
                writeln!(text, "    case {tag}:").expect("writing to a String cannot fail");
                let stmts = variant.data.iter().enumerate().filter_map(|(index, data)| {
                    let value = format!("v.as.{}._{index}", variant.name);
                    statement(action, *data, &value, types)
                });
                for stmt in stmts {
                    writeln!(text, "        {stmt};").expect("writing to a String cannot fail");
                }
                writeln!(text, "        break;").expect("writing to a String cannot fail");
            }
            writeln!(text, "    }}").expect("writing to a String cannot fail");
        }
        _ => unreachable!("only structs and enums have a generated function"),
    }
    text
}
