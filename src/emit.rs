//! Turns a checked program into C23: a `.h` and a `.c` per module, plus the runtime
//! in `gruv.h` and `gruv.c`.
//!
//! Names that come from gruv start with `gruv_`, and names that come from the user's
//! code start with `g_`, so neither can produce the other.

#[cfg(test)]
mod fuzz;

use std::{fmt::Write, mem};

use crate::{
    ast::{BinaryOp, RawText, UnaryOp, Visibility},
    check::ir::{
        Body, Expr, ExprKind, Mode, Module, Place, Proc, Stmt, Struct, StructId, Type, is_c_keyword,
    },
};

pub(crate) struct File {
    pub(crate) name: Box<str>,
    pub(crate) contents: Box<str>,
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
/// the `structs` of all of its files.
pub(crate) fn emit(entry: &Module, imported: &[Module], structs: &[Struct]) -> Vec<File> {
    let mut files = vec![
        File {
            name: "gruv.h".into(),
            contents: runtime_header(structs).into(),
        },
        File {
            name: "gruv.c".into(),
            contents: RUNTIME_SOURCE.into(),
        },
    ];
    files.extend(module_files(entry, &main_function(entry), structs));
    for module in imported {
        files.extend(module_files(module, "", structs));
    }
    files
}

/// The runtime, then every struct of the program: all files share these, so the order of
/// the structs never depends on which file includes which.
///
/// The arithmetic helpers are `static inline` here and not functions in `gruv.c`,
/// because a C compiler cannot inline across files without LTO.
fn runtime_header(structs: &[Struct]) -> String {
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
    header.push_str(&struct_definitions(structs));
    header
}

/// A struct is defined after the structs it holds, since it holds them by value.
fn struct_definitions(structs: &[Struct]) -> String {
    let mut done = vec![false; structs.len()];
    let mut text = String::new();
    for index in 0..structs.len() {
        define_struct(StructId(index), structs, &mut done, &mut text);
    }
    text
}

fn define_struct(id: StructId, structs: &[Struct], done: &mut [bool], text: &mut String) {
    if mem::replace(&mut done[id.0], true) {
        return;
    }
    let definition = &structs[id.0];
    for field in &definition.fields {
        if let Type::Struct(inner) = field.ty {
            define_struct(inner, structs, done, text);
        }
    }
    let name = struct_name(definition);
    write!(text, "\ntypedef struct {name} {{\n").expect("writing to a String cannot fail");
    for field in &definition.fields {
        let field_type = c_type(field.ty, structs);
        let field_name = field_name(&field.name);
        writeln!(text, "    {field_type} {field_name};").expect("writing to a String cannot fail");
    }
    writeln!(text, "}} {name};").expect("writing to a String cannot fail");
}

/// Like the names of procs, these start with a prefix of their own and never collide with them.
fn struct_name(definition: &Struct) -> String {
    format!("gs_{}__{}", definition.module, definition.name)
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

fn module_files(module: &Module, main: &str, structs: &[Struct]) -> [File; 2] {
    let name = &module.name;
    let emitter = Emitter {
        file: &module.path,
        structs,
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
        // short names for the file's structs, so that raw C can write `Point`. A name that a
        // header also defines is a C error, which says so
        for item in structs.iter().filter(|item| *item.module == **name) {
            writeln!(source, "typedef {} {};", struct_name(item), item.name)
                .expect("writing to a String cannot fail");
        }
    }
    for raw in &module.raws {
        source.push('\n');
        push_raw(&mut source, raw, &module.path, name);
    }
    let mut bodies = String::new();
    source.push('\n');
    for proc in &module.procs {
        let signature = signature(name, proc, structs);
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
    }
    source.push_str(&bodies);
    source.push_str(main);
    let source = number_resets(&source);
    [
        File {
            name: format!("{name}.h").into(),
            contents: header.into(),
        },
        File {
            name: format!("{name}.c").into(),
            contents: source.into(),
        },
    ]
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
fn param_declaration(ty: Type, mode: Mode, name: &str, structs: &[Struct]) -> String {
    let ty = c_type(ty, structs);
    match mode {
        Mode::Own | Mode::OwnMut => format!("{ty} {name}"),
        Mode::Ref => format!("const {ty} *{name}"),
        Mode::RefMut => format!("{ty} *{name}"),
    }
}

fn main_function(entry: &Module) -> String {
    let main = entry
        .procs
        .iter()
        .find(|proc| &*proc.name == "main")
        .expect("the checker requires the entry module to have a main");
    let name = c_name(&entry.name, "main");
    match main.returns {
        Some(_) => format!("\nint main(void) {{\n    return {name}();\n}}\n"),
        None => format!("\nint main(void) {{\n    {name}();\n    return 0;\n}}\n"),
    }
}

/// Module names never contain `__` or end in `_`, so the first `__` is always
/// the separator and two procs cannot share a C name.
fn c_name(module: &str, name: &str) -> String {
    format!("g_{module}__{name}")
}

fn c_type(ty: Type, structs: &[Struct]) -> String {
    match ty {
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
        Type::Struct(id) => return struct_name(&structs[id.0]),
    }
    .to_owned()
}

fn signature(module: &str, proc: &Proc, structs: &[Struct]) -> String {
    let storage = match proc.visibility {
        Visibility::Public => "",
        Visibility::Private => "static ",
    };
    let returns = proc
        .returns
        .map_or("void".to_owned(), |ty| c_type(ty, structs));
    let params: Vec<_> = proc
        .params
        .iter()
        .map(|param| param_declaration(param.ty, param.mode, &param.local, structs))
        .collect();
    let params = if params.is_empty() {
        "void".to_owned()
    } else {
        params.join(", ")
    };
    let name = c_name(module, &proc.name);
    format!("{storage}{returns} {name}({params})")
}

fn type_of(expr: &Expr) -> Type {
    expr.ty
        .expect("the checker only allows a valueless expression as a statement")
}

fn integer(value: i128, ty: Type) -> String {
    let c_type = c_type(ty, &[]);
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
            c_type(ty, &[])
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
            c_type(ty, &[])
        ),
        _ => format!(
            "    if (b == 0{overflow}) {{\n        gruv_panic(at);\n    }}\n    \
             return a {symbol} b;\n"
        ),
    }
}

fn helper(op: BinaryOp, ty: Type) -> String {
    let c_type = c_type(ty, &[]);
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

struct Emitter<'a> {
    file: &'a str,
    structs: &'a [Struct],
}

impl Emitter<'_> {
    fn block(&self, stmts: &[Stmt], indent: usize) -> String {
        stmts.iter().map(|stmt| self.stmt(stmt, indent)).collect()
    }

    fn stmt(&self, stmt: &Stmt, indent: usize) -> String {
        let pad = "    ".repeat(indent);
        match stmt {
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                let condition = self.expr(condition);
                let then = self.block(then, indent + 1);
                if otherwise.is_empty() {
                    return format!("{pad}if ({condition}) {{\n{then}{pad}}}\n");
                }
                let otherwise = self.block(otherwise, indent + 1);
                format!("{pad}if ({condition}) {{\n{then}{pad}}} else {{\n{otherwise}{pad}}}\n")
            }
            Stmt::While {
                condition,
                step,
                body,
            } => {
                let condition = self.expr(condition);
                let body = self.block(body, indent + 1);
                let Some(step) = step else {
                    return format!("{pad}while ({condition}) {{\n{body}{pad}}}\n");
                };
                // a C `for`, because its step also runs on `continue`
                let step = self.simple(step);
                format!("{pad}for (; {condition}; {step}) {{\n{body}{pad}}}\n")
            }
            simple => format!("{pad}{};\n", self.simple(simple)),
        }
    }

    /// A statement that fits on one line, without its `;`.
    fn simple(&self, stmt: &Stmt) -> String {
        match stmt {
            Stmt::Let {
                local,
                ty,
                pointer,
                value,
            } => {
                let (qualifier, declarator) = if *pointer {
                    ("const ", " *")
                } else {
                    ("", " ")
                };
                format!(
                    "{qualifier}{}{declarator}{local} = {}",
                    c_type(*ty, self.structs),
                    self.expr(value)
                )
            }
            Stmt::Assign { target, value } => {
                format!("{} = {}", Self::place(target), self.expr(value))
            }
            Stmt::Expr(expr) => self.expr(expr),
            Stmt::Break => "break".to_owned(),
            Stmt::Continue => "continue".to_owned(),
            Stmt::Return(None) => "return".to_owned(),
            Stmt::Return(Some(value)) => format!("return {}", self.expr(value)),
            Stmt::If { .. } | Stmt::While { .. } => {
                unreachable!("`stmt` handles the statements that contain blocks")
            }
        }
    }

    fn expr(&self, expr: &Expr) -> String {
        match &expr.kind {
            ExprKind::Integer(value) => integer(*value, type_of(expr)),
            ExprKind::Float(value) => {
                format!("(({}){value:?})", c_type(type_of(expr), self.structs))
            }
            ExprKind::Bool(value) => value.to_string(),
            ExprKind::Place(place) => Self::place(place),
            ExprKind::Borrow(place) => format!("(&{})", Self::place(place)),
            ExprKind::Struct(id, fields) => {
                let name = struct_name(&self.structs[id.0]);
                let fields: Vec<_> = fields
                    .iter()
                    .map(|(field, value)| format!(".{} = {}", field_name(field), self.expr(value)))
                    .collect();
                format!("(({name}){{ {} }})", fields.join(", "))
            }
            ExprKind::Call(target, args) => {
                let args: Vec<_> = args.iter().map(|arg| self.expr(arg)).collect();
                format!(
                    "{}({})",
                    c_name(&target.module, &target.name),
                    args.join(", ")
                )
            }
            ExprKind::Str(text) => format!("\"{}\"", c_string(text)),
            ExprKind::Unary(UnaryOp::Not, operand) => format!("(!{})", self.expr(operand)),
            ExprKind::Unary(UnaryOp::Negate, operand) => self.negate(expr, operand),
            ExprKind::Binary(op, left, right) => self.binary(expr, *op, left, right),
        }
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

    fn negate(&self, expr: &Expr, operand: &Expr) -> String {
        let ty = type_of(expr);
        let value = self.expr(operand);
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

    fn binary(&self, expr: &Expr, op: BinaryOp, left: &Expr, right: &Expr) -> String {
        let ty = type_of(left);
        let (left, right) = (self.expr(left), self.expr(right));
        if helper_name(op).is_none() || ty.is_float() {
            return format!("({left} {} {right})", op.symbol());
        }
        let helper = call_name(op, ty);
        if op == BinaryOp::WrappingAdd {
            return format!("{helper}({left}, {right})");
        }
        format!("{helper}({left}, {right}, {})", self.panic_message(expr))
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
