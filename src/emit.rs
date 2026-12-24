//! Turns a checked program into C23: a `.h` and a `.c` per module, plus the runtime
//! in `gruv.h` and `gruv.c`.
//!
//! Names that come from gruv start with `gruv_`, and names that come from the user's
//! code start with `g_`, so neither can produce the other.

mod cleanup;
#[cfg(test)]
mod fuzz;

use std::{fmt::Write, iter, mem};

use crate::{
    ast::{BinaryOp, RawText, UnaryOp, Visibility},
    check::ir::{
        Arm, Body, Bound, Enum, EnumId, EnumVariant, Exit, Expr, ExprKind, Lines, Mode, Module,
        Place, Proc, Scrutinee, Stmt, Struct, StructId, Try, Type, Types, is_c_keyword,
    },
};

pub(crate) struct File {
    pub(crate) name: Box<str>,
    pub(crate) contents: Box<str>,
}

/// What kind of item a [`Part`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PartKind {
    Struct,
    Enum,
    Proc,
    /// A `raw { .. }` item, which has no name.
    Raw,
}

/// One item of a Gruv file, and where it landed in the C: the source map.
///
/// What is not mapped: the prototype of a proc, the `main` that calls the entry's `main`, the
/// `#include` lines, the runtime, and single statements (the checked program keeps no
/// position for them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) kind: PartKind,
    /// The name of the proc or struct, empty for a `raw` item.
    pub(crate) name: Box<str>,
    /// The Gruv file, as given to the checker.
    pub(crate) gruv_file: Box<str>,
    pub(crate) gruv_lines: Lines,
    /// The generated file, such as `main.c` or `gruv.h`.
    pub(crate) c_file: Box<str>,
    pub(crate) c_lines: Lines,
}

/// The C of a program, and which part of it came from which lines.
pub(crate) struct Emitted {
    pub(crate) files: Vec<File>,
    pub(crate) parts: Vec<Part>,
}

const RUNTIME_SOURCE: &str = "\
#include \"gruv.h\"

#include <stdio.h>
#include <stdlib.h>

[[noreturn]] void gruv_panic(const char *message) {
    fprintf(stderr, \"panic: %s\\n\", message);
    exit(101);
}
";

/// Returns every file of the program that starts in `entry` and also uses `imported`, with
/// the `types` of all of its files, and the source map of them.
pub(crate) fn emit(entry: &Module, imported: &[Module], types: Types<'_>) -> Emitted {
    let (header, type_lines) = runtime_header(types);
    let mut parts = Vec::new();
    for (ty, c_lines) in type_lines {
        let (kind, module_name, name, gruv_lines) = match ty {
            Type::Struct(id) => {
                let item = &types.structs[id.0];
                (
                    PartKind::Struct,
                    &item.module,
                    display_name(ty, types),
                    item.lines,
                )
            }
            Type::Enum(id) => {
                let item = &types.enums[id.0];
                (
                    PartKind::Enum,
                    &item.module,
                    display_name(ty, types),
                    item.lines,
                )
            }
            _ => unreachable!("only structs and enums are defined in the header"),
        };
        let module = iter::once(entry)
            .chain(imported)
            .find(|module| module.name == *module_name);
        parts.push(Part {
            kind,
            name: name.into(),
            gruv_file: module.map_or_else(|| module_name.clone(), |module| module.path.clone()),
            gruv_lines,
            c_file: "gruv.h".into(),
            c_lines,
        });
    }
    let mut files = vec![
        File {
            name: "gruv.h".into(),
            contents: header.into(),
        },
        File {
            name: "gruv.c".into(),
            contents: RUNTIME_SOURCE.into(),
        },
    ];
    for (module, main) in iter::once((entry, main_function(entry)))
        .chain(imported.iter().map(|module| (module, String::new())))
    {
        let (module_files, module_parts) = module_files(module, &main, types);
        files.extend(module_files);
        parts.extend(module_parts);
    }
    Emitted { files, parts }
}

/// How many lines the text has, which is the number of the last one when it ends in a newline.
fn line_count(text: &str) -> u32 {
    u32::try_from(text.matches('\n').count()).expect("a generated file has fewer than 2^32 lines")
}

/// The runtime, then every struct and enum of the program: all files share these, so the
/// order of the types never depends on which file includes which. Also returns the lines of
/// the header that each type is on.
///
/// The arithmetic helpers are `static inline` here and not functions in `gruv.c`,
/// because a C compiler cannot inline across files without LTO.
fn runtime_header(types: Types<'_>) -> (String, Vec<(Type, Lines)>) {
    let mut header = "\
#pragma once
#include <stdckdint.h>
#include <stdint.h>

[[noreturn]] void gruv_panic(const char *message);
"
    .to_owned();
    let operators = [
        BinaryOp::Add,
        BinaryOp::WrappingAdd,
        BinaryOp::Subtract,
        BinaryOp::Multiply,
        BinaryOp::Divide,
        BinaryOp::Remainder,
    ];
    for ty in Type::PRIMITIVES.into_iter().filter(|ty| ty.is_integer()) {
        header.extend(operators.map(|op| helper(op, ty)));
    }
    let before = line_count(&header);
    let (definitions, mut lines) = type_definitions(types);
    header.push_str(&definitions);
    header.push_str(&cleanup::definitions(types));
    for (_, type_lines) in &mut lines {
        type_lines.first += before;
        type_lines.last += before;
    }
    (header, lines)
}

/// A struct or an enum is defined after the types it holds, since it holds them by value.
fn type_definitions(types: Types<'_>) -> (String, Vec<(Type, Lines)>) {
    let mut definitions = Definitions {
        types,
        structs_done: vec![false; types.structs.len()],
        enums_done: vec![false; types.enums.len()],
        text: String::new(),
        lines: Vec::new(),
    };
    for (index, item) in types.structs.iter().enumerate() {
        if item.generic.is_concrete() {
            definitions.define(Type::Struct(StructId(index)));
        }
    }
    for (index, item) in types.enums.iter().enumerate() {
        if item.generic.is_concrete() {
            definitions.define(Type::Enum(EnumId(index)));
        }
    }
    (definitions.text, definitions.lines)
}

struct Definitions<'a> {
    types: Types<'a>,
    structs_done: Vec<bool>,
    enums_done: Vec<bool>,
    text: String,
    lines: Vec<(Type, Lines)>,
}

impl Definitions<'_> {
    /// Writes the type after the ones it holds, and records the lines that it is on.
    fn define(&mut self, ty: Type) {
        let (done, held): (&mut bool, Vec<Type>) = match ty {
            Type::Struct(id) => (
                &mut self.structs_done[id.0],
                self.types.structs[id.0]
                    .fields
                    .iter()
                    .map(|field| field.ty)
                    .collect(),
            ),
            Type::Enum(id) => (
                &mut self.enums_done[id.0],
                self.types.enums[id.0]
                    .variants
                    .iter()
                    .flat_map(|variant| variant.data.iter().copied())
                    .collect(),
            ),
            _ => unreachable!("only structs and enums are defined"),
        };
        if mem::replace(done, true) {
            return;
        }
        for inner in held.into_iter().map(Type::thaw) {
            if matches!(inner, Type::Struct(_) | Type::Enum(_)) {
                self.define(inner);
            }
        }
        self.text.push('\n');
        let first = line_count(&self.text) + 1;
        let types = self.types;
        match ty {
            Type::Struct(id) => self.struct_text(&types.structs[id.0]),
            Type::Enum(id) => self.enum_text(&types.enums[id.0]),
            _ => unreachable!("only structs and enums are defined"),
        }
        let last = line_count(&self.text);
        self.lines.push((ty, Lines { first, last }));
    }

    fn struct_text(&mut self, definition: &Struct) {
        let name = struct_name(definition, self.types);
        let text = &mut self.text;
        writeln!(text, "typedef struct {name} {{").expect("writing to a String cannot fail");
        for field in &definition.fields {
            let field_type = c_type(field.ty, self.types);
            let field_name = field_name(&field.name);
            writeln!(text, "    {field_type} {field_name};")
                .expect("writing to a String cannot fail");
        }
        writeln!(text, "}} {name};").expect("writing to a String cannot fail");
    }

    /// A tag, and a union of what each variant holds. The union is left out when no variant
    /// holds anything, since C has no empty union.
    /// The members of the struct that holds the data of a variant, as `T _0; U _1; `.
    fn members(types: Types<'_>, variant: &EnumVariant) -> String {
        let mut members = String::new();
        for (index, ty) in variant.data.iter().enumerate() {
            write!(members, "{} _{index}; ", c_type(*ty, types))
                .expect("writing to a String cannot fail");
        }
        members
    }

    fn enum_text(&mut self, definition: &Enum) {
        let types = self.types;
        let name = enum_name(definition, types);
        let text = &mut self.text;
        let tags: Vec<String> = definition
            .variants
            .iter()
            .map(|variant| tag_name(definition, &variant.name, types))
            .collect();
        writeln!(text, "typedef struct {name} {{").expect("writing to a String cannot fail");
        writeln!(text, "    enum {{ {} }} tag;", tags.join(", "))
            .expect("writing to a String cannot fail");
        if definition
            .variants
            .iter()
            .any(|variant| !variant.data.is_empty())
        {
            writeln!(text, "    union {{").expect("writing to a String cannot fail");
            for variant in definition
                .variants
                .iter()
                .filter(|variant| !variant.data.is_empty())
            {
                let members = Self::members(types, variant);
                writeln!(text, "        struct {{ {members}}} {};", variant.name)
                    .expect("writing to a String cannot fail");
            }
            writeln!(text, "    }} as;").expect("writing to a String cannot fail");
        }
        writeln!(text, "}} {name};").expect("writing to a String cannot fail");
    }
}

fn enum_name(definition: &Enum, types: Types<'_>) -> String {
    let args = mangled_args(&definition.args, types);
    format!("gs_{}__{}{args}", definition.module, definition.name)
}

/// The C constant that says an enum holds a variant. It starts with `gt_`, which no other
/// name does.
fn tag_name(definition: &Enum, variant: &str, types: Types<'_>) -> String {
    let args = mangled_args(&definition.args, types);
    format!(
        "gt_{}__{}{args}__{variant}",
        definition.module, definition.name
    )
}

/// Like the names of procs, these start with a prefix of their own and never collide with them.
fn struct_name(definition: &Struct, types: Types<'_>) -> String {
    let args = mangled_args(&definition.args, types);
    format!("gs_{}__{}{args}", definition.module, definition.name)
}

/// The type arguments of an instance, as part of a C name: `_L` and `_R` enclose them, so
/// one instance never has the name of another.
fn mangled_args(args: &[Type], types: Types<'_>) -> String {
    if args.is_empty() {
        return String::new();
    }
    let args: Vec<String> = args.iter().map(|arg| mangled(*arg, types)).collect();
    format!("_L{}_R", args.join("_"))
}

fn mangled(ty: Type, types: Types<'_>) -> String {
    match ty.thaw() {
        Type::CType(ty) => format!("c_{}", ty.name()),
        Type::Ptr(None) => "p_void".to_owned(),
        Type::Ptr(Some(ty)) => format!("p_{}", ty.name()),
        Type::Struct(id) => {
            let item = &types.structs[id.0];
            format!(
                "{}_{}{}",
                item.module,
                item.name,
                mangled_args(&item.args, types)
            )
        }
        Type::Enum(id) => {
            let item = &types.enums[id.0];
            format!(
                "{}_{}{}",
                item.module,
                item.name,
                mangled_args(&item.args, types)
            )
        }
        number => number.name().to_owned(),
    }
}

/// The name of a proc in the source map: `first<i32>` for an instance of a generic proc.
fn proc_display_name(proc: &Proc, types: Types<'_>) -> String {
    if proc.args.is_empty() {
        return proc.name.to_string();
    }
    let args: Vec<String> = proc
        .args
        .iter()
        .map(|arg| display_name(*arg, types))
        .collect();
    format!("{}<{}>", proc.name, args.join(", "))
}

/// How a type is written in Gruv, for the source map: `Pair<i32, i32>`.
fn display_name(ty: Type, types: Types<'_>) -> String {
    let (name, args): (&str, &[Type]) = match ty {
        Type::Struct(id) => (&types.structs[id.0].name, &types.structs[id.0].args),
        Type::Enum(id) => (&types.enums[id.0].name, &types.enums[id.0].args),
        Type::CType(ty) => return format!("c::{}", ty.name()),
        other => return other.name().to_owned(),
    };
    if args.is_empty() {
        return name.to_owned();
    }
    let args: Vec<String> = args.iter().map(|arg| display_name(*arg, types)).collect();
    format!("{name}<{}>", args.join(", "))
}

/// A field keeps its name in C, so the text of a `raw` item can use it, unless that name is a
/// C keyword.
fn field_name(name: &str) -> String {
    if is_c_keyword(name) {
        format!("{name}_")
    } else {
        name.to_owned()
    }
}

/// Short names for the file's structs and enums, so that raw C can write `Point`. A name that a
/// header also defines is a C error, which says so. An instance of a generic type has none.
fn short_names(source: &mut String, module: &str, types: Types<'_>) {
    let own = |home: &str, origin: Option<usize>| home == module && origin.is_none();
    for item in types
        .structs
        .iter()
        .filter(|item| own(&item.module, item.origin))
    {
        writeln!(
            source,
            "typedef {} {};",
            struct_name(item, types),
            item.name
        )
        .expect("writing to a String cannot fail");
    }
    for item in types
        .enums
        .iter()
        .filter(|item| own(&item.module, item.origin))
    {
        writeln!(source, "typedef {} {};", enum_name(item, types), item.name)
            .expect("writing to a String cannot fail");
    }
}

fn module_files(module: &Module, main: &str, types: Types<'_>) -> ([File; 2], Vec<Part>) {
    let name = &module.name;
    let mut emitter = Emitter {
        file: &module.path,
        types,
        temps: 0,
        continues: Vec::new(),
        outs: Vec::new(),
    };
    let c_file: Box<str> = format!("{name}.c").into();
    let mut parts = Vec::new();
    let mut part = |kind, name: &str, gruv_lines, c_lines| {
        parts.push(Part {
            kind,
            name: name.into(),
            gruv_file: module.path.clone(),
            gruv_lines,
            c_file: c_file.clone(),
            c_lines,
        });
    };
    let mut header = "#pragma once\n#include \"gruv.h\"\n\n".to_owned();
    let mut source = format!("#include \"{name}.h\"\n");
    for import in &module.imports {
        writeln!(source, "#include \"{import}.h\"").expect("writing to a String cannot fail");
    }
    let has_raw = !module.raws.is_empty()
        || module
            .procs
            .iter()
            .any(|proc| matches!(proc.body, Body::Raw(_)));
    if has_raw {
        short_names(&mut source, name, types);
    }
    for raw in &module.raws {
        source.push('\n');
        let first = line_count(&source) + 1;
        push_raw(&mut source, raw, &module.path, name);
        let last = line_count(&source);
        let newlines = line_count(&raw.text);
        let gruv_lines = Lines {
            first: raw.position.line,
            last: raw.position.line + newlines,
        };
        part(PartKind::Raw, "", gruv_lines, Lines { first, last });
    }
    let mut bodies = String::new();
    let mut proc_lines = Vec::new();
    source.push('\n');
    for proc in module.procs.iter().filter(|proc| proc.generics.is_empty()) {
        let signature = signature(name, proc, types);
        let prototypes = match proc.visibility {
            Visibility::Public => &mut header,
            Visibility::Private => &mut source,
        };
        writeln!(prototypes, "{signature};").expect("writing to a String cannot fail");
        let body = match &proc.body {
            Body::Gruv(statements) => emitter.block(statements, 1),
            Body::Raw(raw) => {
                let mut text = String::new();
                push_raw(&mut text, raw, &module.path, name);
                text
            }
        };
        write!(bodies, "\n{signature} {{\n{body}}}\n").expect("writing to a String cannot fail");
        // the definition starts after its blank line, and ends on the last line so far
        let first = line_count(&bodies) - line_count(&body) - 1;
        let c_lines = Lines {
            first,
            last: line_count(&bodies),
        };
        proc_lines.push((proc, c_lines));
    }
    let offset = line_count(&source);
    for (proc, relative) in proc_lines {
        let c_lines = Lines {
            first: relative.first + offset,
            last: relative.last + offset,
        };
        part(
            PartKind::Proc,
            &proc_display_name(proc, types),
            proc.lines,
            c_lines,
        );
    }
    source.push_str(&bodies);
    source.push_str(main);
    let source = number_resets(&source);
    let files = [
        File {
            name: format!("{name}.h").into(),
            contents: header.into(),
        },
        File {
            name: format!("{name}.c").into(),
            contents: source.into(),
        },
    ];
    (files, parts)
}

/// The text of a `raw` item, between `#line` directives: the C compiler then reports errors
/// at the line of the `.gruv` file. The directive that gives the generated file its own line
/// numbers back is finished by [`number_resets`].
fn push_raw(out: &mut String, raw: &RawText, path: &str, name: &str) {
    let line = raw.position.line;
    let path = c_string(path);
    writeln!(out, "#line {line} \"{path}\"").expect("writing to a String cannot fail");
    out.push_str(&raw.text);
    if !raw.text.ends_with('\n') {
        out.push('\n');
    }
    writeln!(out, "{RESET}{name}.c\"").expect("writing to a String cannot fail");
}

const RESET: &str = "#line @ \"";

/// Gives each reset directive the number of the line after it.
fn number_resets(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for (index, line) in source.split_inclusive('\n').enumerate() {
        match line.strip_prefix(RESET) {
            Some(rest) => {
                write!(out, "#line {} \"{rest}", index + 2)
                    .expect("writing to a String cannot fail");
            }
            None => out.push_str(line),
        }
    }
    out
}

/// The text of a C string literal, without its quotes. Anything that is not plain ASCII is
/// written as octal escapes, one per byte.
fn c_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(char::from(byte)),
            _ => write!(out, "\\{byte:03o}").expect("writing to a String cannot fail"),
        }
    }
    out
}

/// How a parameter is declared in C: owned values by value, borrows as pointers.
fn param_declaration(ty: Type, mode: Mode, name: &str, types: Types<'_>) -> String {
    match mode {
        Mode::Own | Mode::OwnMut | Mode::Frozen => format!("{} {name}", c_type(ty, types)),
        Mode::Ref => borrow_declaration(ty, name, types),
        Mode::RefMut => format!("{} *{name}", c_type(ty, types)),
    }
}

/// A read-only borrow in C: a pointer to a `const` value. For a pointer the `const` goes after
/// the `*`, so the value that is borrowed cannot change, and a `T **` still converts to it.
fn borrow_declaration(ty: Type, name: &str, types: Types<'_>) -> String {
    let c = c_type(ty, types);
    if matches!(ty.thaw(), Type::Ptr(_)) {
        format!("{c} const *{name}")
    } else {
        format!("const {c} *{name}")
    }
}

fn main_function(entry: &Module) -> String {
    let main = entry
        .procs
        .iter()
        .find(|proc| &*proc.name == "main")
        .expect("the checker requires the entry module to have a main");
    let name = c_name(&entry.name, "main", &[], NO_TYPES);
    match main.returns {
        Some(_) => format!("\nint main(void) {{\n    return {name}();\n}}\n"),
        None => format!("\nint main(void) {{\n    {name}();\n    return 0;\n}}\n"),
    }
}

/// Module names never contain `__` or end in `_`, so the first `__` is always
/// the separator and two procs cannot share a C name.
fn c_name(module: &str, name: &str, args: &[Type], types: Types<'_>) -> String {
    format!("g_{module}__{name}{}", mangled_args(args, types))
}

fn c_type(ty: Type, types: Types<'_>) -> String {
    match ty.thaw() {
        Type::I8 => "int8_t",
        Type::I16 => "int16_t",
        Type::I32 => "int32_t",
        Type::I64 => "int64_t",
        Type::Isize => "intptr_t",
        Type::U8 => "uint8_t",
        Type::U16 => "uint16_t",
        Type::U32 => "uint32_t",
        Type::U64 => "uint64_t",
        Type::Usize => "uintptr_t",
        Type::F32 => "float",
        Type::F64 => "double",
        Type::Bool => "bool",
        Type::CType(ty) => ty.name(),
        Type::Ptr(None) => "void *",
        Type::Ptr(Some(ty)) => return format!("{} *", ty.name()),
        Type::Struct(id) => return struct_name(&types.structs[id.0], types),
        Type::Enum(id) => return enum_name(&types.enums[id.0], types),
        // `thaw` leaves nothing frozen: a frozen value is the plain value in C
        Type::Frozen(_) => unreachable!("a frozen type was thawed above"),
    }
    .to_owned()
}

fn signature(module: &str, proc: &Proc, types: Types<'_>) -> String {
    let storage = match proc.visibility {
        Visibility::Public => "",
        Visibility::Private => "static ",
    };
    let returns = proc
        .returns
        .map_or("void".to_owned(), |ty| c_type(ty, types));
    let params: Vec<_> = proc
        .params
        .iter()
        .map(|param| param_declaration(param.ty, param.mode, &param.local, types))
        .collect();
    let params = if params.is_empty() {
        "void".to_owned()
    } else {
        params.join(", ")
    };
    let name = c_name(module, &proc.name, &proc.args, types);
    format!("{storage}{returns} {name}({params})")
}

/// For the numbers, whose C names need no declared type.
const NO_TYPES: Types<'static> = Types {
    structs: &[],
    enums: &[],
};

fn type_of(expr: &Expr) -> Type {
    expr.ty
        .expect("the checker only allows a valueless expression as a statement")
}

fn integer(value: i128, ty: Type) -> String {
    let c_type = c_type(ty, NO_TYPES);
    if value == i128::from(i64::MIN) {
        // C has no negative literals, and the positive half of this one does not fit
        return format!("(({c_type})(-9223372036854775807LL - 1))");
    }
    let suffix = if value > i128::from(i64::MAX) {
        "ULL"
    } else {
        "LL"
    };
    match ty {
        Type::I32 if value != i128::from(i32::MIN) => value.to_string(),
        _ => format!("(({c_type}){value}{suffix})"),
    }
}

/// The checked helper an operator compiles to, if plain C would not do.
fn helper_name(op: BinaryOp) -> Option<&'static str> {
    Some(match op {
        BinaryOp::Add => "add",
        BinaryOp::WrappingAdd => "wrapping_add",
        BinaryOp::Subtract => "sub",
        BinaryOp::Multiply => "mul",
        BinaryOp::Divide => "div",
        BinaryOp::Remainder => "rem",
        _ => return None,
    })
}

fn helper_body(op: BinaryOp, ty: Type) -> String {
    let checked = |function: &str| {
        format!(
            "    {} out;\n    if ({function}(&out, a, b)) {{\n        \
             gruv_panic(at);\n    }}\n    return out;\n",
            c_type(ty, NO_TYPES)
        )
    };
    let (min, _) = ty.range().expect("helpers are only generated for integers");
    let overflow = if min < 0 {
        format!(" || (b == -1 && a == {})", integer(min, ty))
    } else {
        String::new()
    };
    let symbol = op.symbol();
    match op {
        BinaryOp::Add => checked("ckd_add"),
        BinaryOp::Subtract => checked("ckd_sub"),
        BinaryOp::Multiply => checked("ckd_mul"),
        BinaryOp::WrappingAdd => format!(
            "    {} out;\n    (void)ckd_add(&out, a, b);\n    return out;\n",
            c_type(ty, NO_TYPES)
        ),
        _ => format!(
            "    if (b == 0{overflow}) {{\n        gruv_panic(at);\n    }}\n    \
             return a {symbol} b;\n"
        ),
    }
}

fn helper(op: BinaryOp, ty: Type) -> String {
    let c_type = c_type(ty, NO_TYPES);
    let name = call_name(op, ty);
    let message = if op == BinaryOp::WrappingAdd {
        ""
    } else {
        ", const char *at"
    };
    let body = helper_body(op, ty);
    format!("\nstatic inline {c_type} {name}({c_type} a, {c_type} b{message}) {{\n{body}}}\n")
}

fn call_name(op: BinaryOp, ty: Type) -> String {
    let kind = helper_name(op).expect("only called for operators that have a helper");
    format!("gruv_{kind}_{}", ty.name())
}

/// What an expression can do besides give a value, which decides whether C's freedom to run
/// operands in any order can show.
mod effects {
    use super::{BinaryOp, Expr, ExprKind, UnaryOp, helper_name, type_of};

    /// Whether the expression contains a call, which can write any memory it can reach.
    pub(super) fn calls(expr: &Expr) -> bool {
        any(expr, &|kind| {
            matches!(kind, ExprKind::Call(..) | ExprKind::Try(_))
        })
    }

    /// Whether the expression can stop the program or print: a call, or an operator that
    /// panics on overflow or on a zero divisor.
    pub(super) fn panics(expr: &Expr) -> bool {
        any(expr, &|kind| match kind {
            ExprKind::Call(..) | ExprKind::Try(_) => true,
            ExprKind::Unary(UnaryOp::Negate, operand) => !type_of(operand).is_float(),
            ExprKind::Binary(op, left, _) => {
                helper_name(*op).is_some()
                    && *op != BinaryOp::WrappingAdd
                    && !type_of(left).is_float()
            }
            _ => false,
        })
    }

    /// Whether the expression reads a variable or a field. A borrow only takes the address.
    pub(super) fn reads(expr: &Expr) -> bool {
        any(expr, &|kind| matches!(kind, ExprKind::Place(_)))
    }

    /// Whether the expression has the same value whenever it runs.
    pub(super) fn is_constant(expr: &Expr) -> bool {
        matches!(
            expr.kind,
            ExprKind::Integer(_)
                | ExprKind::Float(_)
                | ExprKind::Bool(_)
                | ExprKind::Str(_)
                | ExprKind::Borrow(_)
        )
    }

    fn any(expr: &Expr, test: &dyn Fn(&ExprKind) -> bool) -> bool {
        if test(&expr.kind) {
            return true;
        }
        match &expr.kind {
            ExprKind::Struct(_, fields) => fields.iter().any(|(_, value)| any(value, test)),
            ExprKind::Variant(_, _, values) => values.iter().any(|value| any(value, test)),
            ExprKind::Call(_, args) => args.iter().any(|arg| any(arg, test)),
            ExprKind::Unary(_, operand) => any(operand, test),
            ExprKind::Binary(_, left, right) => any(left, test) || any(right, test),
            ExprKind::Try(node) => any(&node.value, test),
            _ => false,
        }
    }

    /// Whether the result can depend on the order the operands run in: two of them can stop
    /// the program or print, or one calls and another reads what that call can change.
    pub(super) fn order_shows(operands: &[&Expr]) -> bool {
        operands.iter().enumerate().any(|(index, first)| {
            operands[index + 1..].iter().any(|second| {
                (panics(first) && panics(second))
                    || (calls(first) && reads(second))
                    || (reads(first) && calls(second))
            })
        })
    }
}

struct Emitter<'a> {
    file: &'a str,
    types: Types<'a>,
    /// How many temporaries and labels the module has used, so no two share a name.
    temps: usize,
    /// For each loop being emitted, the label a `continue` jumps to if its step needs
    /// statements before it, and `None` if C's own `continue` does.
    continues: Vec<Option<String>>,
    /// For each handler block being emitted, the label its `out` jumps to, and whether an `out`
    /// has used it.
    outs: Vec<(String, bool)>,
}

/// The statements of `pre`, which may span several lines, each line at `pad`.
fn indented(pad: &str, pre: &[String]) -> String {
    let mut text = String::new();
    for line in pre.iter().flat_map(|statement| statement.lines()) {
        writeln!(text, "{pad}{line}").expect("writing to a String cannot fail");
    }
    text
}

impl Emitter<'_> {
    fn block(&mut self, stmts: &[Stmt], indent: usize) -> String {
        stmts.iter().map(|stmt| self.stmt(stmt, indent)).collect()
    }

    fn fresh(&mut self, prefix: &str) -> String {
        self.temps += 1;
        format!("gruv_{prefix}{}", self.temps)
    }

    fn stmt(&mut self, stmt: &Stmt, indent: usize) -> String {
        let pad = "    ".repeat(indent);
        match stmt {
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                let mut pre = Vec::new();
                let condition = self.expr(condition, &mut pre);
                let before = indented(&pad, &pre);
                let then = self.block(then, indent + 1);
                if otherwise.is_empty() {
                    return format!("{before}{pad}if ({condition}) {{\n{then}{pad}}}\n");
                }
                let otherwise = self.block(otherwise, indent + 1);
                format!(
                    "{before}{pad}if ({condition}) {{\n{then}{pad}}} else {{\n{otherwise}{pad}}}\n"
                )
            }
            Stmt::IfIs {
                scrutinee,
                variant,
                bindings,
                then,
                otherwise,
            } => {
                let test = self.tag_test(scrutinee, *variant);
                let then = self.arm(scrutinee, *variant, bindings, then, indent + 1);
                if otherwise.is_empty() {
                    return format!("{pad}if ({test}) {{\n{then}{pad}}}\n");
                }
                let otherwise = self.block(otherwise, indent + 1);
                format!("{pad}if ({test}) {{\n{then}{pad}}} else {{\n{otherwise}{pad}}}\n")
            }
            Stmt::Match { scrutinee, arms } => self.match_stmt(scrutinee, arms, indent),
            Stmt::Block(inner) if inner.is_empty() => String::new(),
            Stmt::Block(inner) => {
                let inner = self.block(inner, indent + 1);
                format!("{pad}{{\n{inner}{pad}}}\n")
            }
            Stmt::While {
                condition,
                step,
                body,
            } => self.while_stmt(condition, step.as_deref(), body, indent),
            simple => {
                let mut pre = Vec::new();
                let text = self.simple(simple, &mut pre);
                format!("{}{pad}{text};\n", indented(&pad, &pre))
            }
        }
    }

    /// The C test that a value of an enum holds a variant.
    fn tag_test(&self, scrutinee: &Scrutinee, variant: usize) -> String {
        let definition = &self.types.enums[scrutinee.enum_id.0];
        let tag = tag_name(definition, &definition.variants[variant].name, self.types);
        format!("{}.tag == {tag}", Self::place(&scrutinee.place))
    }

    /// The body of an arm: the data of the variant bound to variables, then the statements.
    fn arm(
        &mut self,
        scrutinee: &Scrutinee,
        variant: usize,
        bindings: &[Bound],
        body: &[Stmt],
        indent: usize,
    ) -> String {
        let pad = "    ".repeat(indent);
        let definition = &self.types.enums[scrutinee.enum_id.0];
        let name = &definition.variants[variant].name;
        let place = Self::place(&scrutinee.place);
        let mut text = String::new();
        for bound in bindings {
            let data = format!("{place}.as.{name}._{}", bound.index);
            let (declaration, value) = if bound.pointer {
                let declaration = borrow_declaration(bound.ty, &bound.local, self.types);
                (declaration, format!("&{data}"))
            } else {
                let ty = c_type(bound.ty, self.types);
                (format!("{ty} {}", bound.local), data)
            };
            writeln!(text, "{pad}{declaration} = {value};")
                .expect("writing to a String cannot fail");
        }
        text.push_str(&self.block(body, indent));
        text
    }

    /// A `match`: a chain of tests, where the last arm needs none because every variant has
    /// an arm. A `switch` would take a `break` of an enclosing loop for its own.
    fn match_stmt(&mut self, scrutinee: &Scrutinee, arms: &[Arm], indent: usize) -> String {
        let pad = "    ".repeat(indent);
        let mut text = String::new();
        for (index, arm) in arms.iter().enumerate() {
            let last = index + 1 == arms.len();
            let lead = match (index, last) {
                (0, true) => pad.clone(),
                (0, false) => format!("{pad}if ({}) ", self.tag_test(scrutinee, arm.variant)),
                (_, true) => " else ".to_owned(),
                _ => format!(" else if ({}) ", self.tag_test(scrutinee, arm.variant)),
            };
            let body = self.arm(scrutinee, arm.variant, &arm.bindings, &arm.body, indent + 1);
            write!(text, "{lead}{{\n{body}{pad}}}").expect("writing to a String cannot fail");
        }
        text.push('\n');
        text
    }

    /// A loop. C evaluates a `while` condition on every pass, so statements that its
    /// operands need go inside the loop, and the step of a `for` is one expression, so a
    /// step that needs statements gets a label for `continue` to jump to.
    fn while_stmt(
        &mut self,
        condition: &Expr,
        step: Option<&Stmt>,
        body: &[Stmt],
        indent: usize,
    ) -> String {
        let pad = "    ".repeat(indent);
        let inner = "    ".repeat(indent + 1);
        let mut condition_pre = Vec::new();
        let condition = self.expr(condition, &mut condition_pre);
        let mut step_pre = Vec::new();
        let step = step.map(|step| self.simple(step, &mut step_pre));
        let label = (!step_pre.is_empty()).then(|| self.fresh("continue"));
        self.continues.push(label.clone());
        let nested = indent + 1 + usize::from(label.is_some());
        let body = self.block(body, nested);
        self.continues.pop();
        let mut inside = String::new();
        if !condition_pre.is_empty() {
            inside.push_str(&indented(&inner, &condition_pre));
            writeln!(
                inside,
                "{inner}if (!{condition}) {{\n{inner}    break;\n{inner}}}"
            )
            .expect("writing to a String cannot fail");
        }
        // the step goes in the header unless it has to come after a label
        let step_in_header = step.as_ref().filter(|_| label.is_none());
        let header = match (condition_pre.is_empty(), step_in_header) {
            (true, Some(step)) => format!("for (; {condition}; {step})"),
            (true, None) => format!("while ({condition})"),
            (false, Some(step)) => format!("for (;; {step})"),
            (false, None) => "for (;;)".to_owned(),
        };
        match (label, step) {
            (Some(label), Some(step)) => {
                // a block of its own keeps the body's variables out of the label's reach
                let step_pre = indented(&inner, &step_pre);
                format!(
                    "{pad}{header} {{\n{inside}{inner}{{\n{body}{inner}}}\n{inner}{label}:;\n\
                     {step_pre}{inner}{step};\n{pad}}}\n"
                )
            }
            _ => format!("{pad}{header} {{\n{inside}{body}{pad}}}\n"),
        }
    }

    /// A statement that fits on one line, without its `;`, after the statements in `pre`.
    fn simple(&mut self, stmt: &Stmt, pre: &mut Vec<String>) -> String {
        match stmt {
            Stmt::Let {
                local,
                ty,
                pointer,
                value,
            } => {
                let value = self.expr(value, pre);
                let declaration = if *pointer {
                    borrow_declaration(*ty, local, self.types)
                } else {
                    format!("{} {local}", c_type(*ty, self.types))
                };
                format!("{declaration} = {value}")
            }
            Stmt::Assign { target, value } => {
                let value = self.expr(value, pre);
                format!("{} = {value}", Self::place(target))
            }
            Stmt::Expr(expr) if matches!(expr.kind, ExprKind::Try(_)) => {
                format!("(void){}", self.expr(expr, pre))
            }
            Stmt::Expr(expr) => self.expr(expr, pre),
            Stmt::Out => {
                let (label, used) = self
                    .outs
                    .last_mut()
                    .expect("`out` is inside a handler block");
                *used = true;
                format!("goto {label}")
            }
            Stmt::Break => "break".to_owned(),
            Stmt::Continue => match self.continues.last() {
                Some(Some(label)) => format!("goto {label}"),
                _ => "continue".to_owned(),
            },
            Stmt::Return(None) => "return".to_owned(),
            Stmt::Return(Some(value)) => format!("return {}", self.expr(value, pre)),
            Stmt::If { .. }
            | Stmt::IfIs { .. }
            | Stmt::Match { .. }
            | Stmt::While { .. }
            | Stmt::Block(_) => {
                unreachable!("`stmt` handles the statements that contain blocks")
            }
        }
    }

    /// The C of an expression. Whatever has to run before it, in order, is pushed to `pre`.
    fn expr(&mut self, expr: &Expr, pre: &mut Vec<String>) -> String {
        match &expr.kind {
            ExprKind::Integer(value) => integer(*value, type_of(expr)),
            ExprKind::Float(value) => {
                format!("(({}){value:?})", c_type(type_of(expr), self.types))
            }
            ExprKind::Bool(value) => value.to_string(),
            ExprKind::Place(place) => Self::place(place),
            ExprKind::Borrow(place) => format!("(&{})", Self::place(place)),
            ExprKind::Struct(id, fields) => {
                let name = struct_name(&self.types.structs[id.0], self.types);
                let values: Vec<&Expr> = fields.iter().map(|(_, value)| value).collect();
                let values = self.operands(&values, pre);
                let fields: Vec<_> = fields
                    .iter()
                    .zip(values)
                    .map(|((field, _), value)| format!(".{} = {value}", field_name(field)))
                    .collect();
                format!("(({name}){{ {} }})", fields.join(", "))
            }
            ExprKind::Variant(id, index, values) => {
                let definition = &self.types.enums[id.0];
                let variant = &definition.variants[*index].name;
                let values: Vec<&Expr> = values.iter().collect();
                let values = self.operands(&values, pre);
                let tag = tag_name(definition, variant, self.types);
                let mut members = vec![format!(".tag = {tag}")];
                members.extend(
                    values
                        .into_iter()
                        .enumerate()
                        .map(|(position, value)| format!(".as.{variant}._{position} = {value}")),
                );
                let name = enum_name(definition, self.types);
                format!("(({name}){{ {} }})", members.join(", "))
            }
            ExprKind::Call(target, args) => {
                let args: Vec<&Expr> = args.iter().collect();
                let args = self.operands(&args, pre);
                let name = c_name(&target.module, &target.name, &target.args, self.types);
                format!("{name}({})", args.join(", "))
            }
            ExprKind::Dispose { place, ty, leak } => {
                let action = if *leak {
                    cleanup::Action::Leak
                } else {
                    cleanup::Action::Free
                };
                cleanup::statement(action, *ty, &Self::place(place), self.types)
                    .unwrap_or_else(|| "((void)0)".to_owned())
            }
            ExprKind::Str(text) => format!("\"{}\"", c_string(text)),
            ExprKind::Payload {
                local,
                enum_id,
                variant,
                index,
            } => {
                let definition = &self.types.enums[enum_id.0];
                format!("{local}.as.{}._{index}", definition.variants[*variant].name)
            }
            ExprKind::Try(node) => self.try_expr(node, type_of(expr), pre),
            ExprKind::Unary(UnaryOp::Not, operand) => format!("(!{})", self.expr(operand, pre)),
            ExprKind::Unary(UnaryOp::Negate, operand) => self.negate(expr, operand, pre),
            ExprKind::Binary(op, left, right) => self.binary(expr, *op, left, right, pre),
        }
    }

    /// `value?`: the value is kept in a variable, and the statements that look at it run in
    /// front of the expression that holds the `?`. What it gives is the data of the success
    /// variant.
    fn try_expr(&mut self, node: &Try, success_ty: Type, pre: &mut Vec<String>) -> String {
        let value = self.expr(&node.value, pre);
        let definition = &self.types.enums[node.enum_id.0];
        let local = &node.local;
        let name = enum_name(definition, self.types);
        pre.push(format!("{name} {local} = {value};"));
        let failure = tag_name(
            definition,
            &definition.variants[node.failure].name,
            self.types,
        );
        let success = format!("{local}.as.{}._0", definition.variants[node.success].name);
        let test = format!("{local}.tag == {failure}");
        match &node.exit {
            Exit::Return(stmts) => {
                let body = self.block(stmts, 1);
                pre.push(format!("if ({test}) {{\n{body}}}"));
                success
            }
            Exit::Handle { result, rest, body } => {
                let label = self.fresh("out");
                self.outs.push((label.clone(), false));
                let mut inside = String::new();
                if let Some(bound) = rest {
                    let ty = c_type(bound.ty, self.types);
                    let data = format!("{local}.as.{}._0", definition.variants[node.failure].name);
                    writeln!(inside, "    {ty} {} = {data};", bound.local)
                        .expect("writing to a String cannot fail");
                }
                inside.push_str(&self.block(body, 1));
                let (_, used) = self.outs.pop().expect("the label was just pushed");
                let ty = c_type(success_ty, self.types);
                let mut handled = format!(
                    "{ty} {result};\nif ({test}) {{\n{inside}}} else {{\n    {result} = {success};\n}}"
                );
                if used {
                    write!(handled, "\n{label}:;").expect("writing to a String cannot fail");
                }
                pre.push(handled);
                result.to_string()
            }
        }
    }

    /// The C of operands that the language runs from left to right. C runs them in any
    /// order, so when the order shows, each operand that is not a constant is first
    /// stored in a temporary, in order.
    fn operands(&mut self, operands: &[&Expr], pre: &mut Vec<String>) -> Vec<String> {
        let ordered = effects::order_shows(operands);
        operands
            .iter()
            .map(|operand| {
                let text = self.expr(operand, pre);
                if !ordered || effects::is_constant(operand) {
                    return text;
                }
                let stored = self.fresh("t");
                let ty = c_type(type_of(operand), self.types);
                pre.push(format!("{ty} {stored} = {text};"));
                stored
            })
            .collect()
    }

    /// The C lvalue for a variable or a field. A borrow is a pointer, so it is followed.
    fn place(place: &Place) -> String {
        let mut text = if place.through_pointer {
            format!("(*{})", place.local)
        } else {
            place.local.to_string()
        };
        for field in &place.fields {
            text.push('.');
            text.push_str(&field_name(field));
        }
        text
    }

    fn negate(&mut self, expr: &Expr, operand: &Expr, pre: &mut Vec<String>) -> String {
        let ty = type_of(expr);
        let value = self.expr(operand, pre);
        if ty.is_float() {
            return format!("(-{value})");
        }
        let helper = call_name(BinaryOp::Subtract, ty);
        format!(
            "{helper}({}, {value}, {})",
            integer(0, ty),
            self.panic_message(expr)
        )
    }

    fn binary(
        &mut self,
        expr: &Expr,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        pre: &mut Vec<String>,
    ) -> String {
        let ty = type_of(left);
        if matches!(op, BinaryOp::And | BinaryOp::Or) {
            return self.short_circuit(op, left, right, pre);
        }
        let texts = self.operands(&[left, right], pre);
        let [left, right] = texts.as_slice() else {
            unreachable!("`operands` returns one text for each operand");
        };
        if helper_name(op).is_none() || ty.is_float() {
            return format!("({left} {} {right})", op.symbol());
        }
        let helper = call_name(op, ty);
        if op == BinaryOp::WrappingAdd {
            return format!("{helper}({left}, {right})");
        }
        format!("{helper}({left}, {right}, {})", self.panic_message(expr))
    }

    /// `&&` and `||`. C already runs the right side last and only if needed, but what that
    /// side needs to run first must not run before the left side is known.
    fn short_circuit(
        &mut self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        pre: &mut Vec<String>,
    ) -> String {
        let left = self.expr(left, pre);
        let mut right_pre = Vec::new();
        let right = self.expr(right, &mut right_pre);
        if right_pre.is_empty() {
            return format!("({left} {} {right})", op.symbol());
        }
        let stored = self.fresh("t");
        let test = if op == BinaryOp::And {
            stored.clone()
        } else {
            format!("!{stored}")
        };
        let inside = indented("    ", &right_pre);
        pre.push(format!(
            "bool {stored} = {left};\nif ({test}) {{\n{inside}    {stored} = {right};\n}}"
        ));
        stored
    }

    /// A C string literal saying what failed and where.
    fn panic_message(&self, expr: &Expr) -> String {
        let what = match &expr.kind {
            ExprKind::Binary(BinaryOp::Divide | BinaryOp::Remainder, _, _) => {
                "division by zero or overflow"
            }
            _ => "integer overflow",
        };
        let text = format!("{what} at {}:{}", self.file, expr.position);
        let mut literal = String::from("\"");
        for byte in text.bytes() {
            match byte {
                b' '..=b'~' if !matches!(byte, b'"' | b'\\' | b'?') => literal.push(byte.into()),
                _ => write!(literal, "\\{byte:03o}").expect("writing to a String cannot fail"),
            }
        }
        literal.push('"');
        literal
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Position;

    #[test]
    fn a_c_string_escapes_quotes_backslashes_and_non_ascii_bytes() {
        assert_eq!(
            c_string("a\"b\\c\né"),
            "a\\\"b\\\\c\\012\\303\\251",
            "each byte that is not plain ASCII is three octal digits"
        );
    }

    #[test]
    fn raw_text_is_between_line_directives_that_name_the_gruv_file() {
        let raw = RawText {
            text: " x;\n y;".into(),
            position: Position { line: 7, col: 3 },
        };
        let mut out = String::from("one\ntwo\n");
        push_raw(&mut out, &raw, "dir/a.gruv", "a");
        assert_eq!(
            number_resets(&out),
            "one\ntwo\n#line 7 \"dir/a.gruv\"\n x;\n y;\n#line 7 \"a.c\"\n",
            "the first line of the text is line 7, and the generated file resumes at line 7 too"
        );
    }
}
