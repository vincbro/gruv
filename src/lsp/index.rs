//! What a program's names are and where they are declared, read from the parse trees: the
//! procs, the structs, and the parameters and variables of the proc under the cursor.

use std::{collections::HashMap, fmt::Write};

use super::text::{self, Word};
use crate::{
    ast::{
        Enum, ExprKind, Modifier, Module, Param, Position, Proc, ProcBody, Stmt, StmtKind, Struct,
        TypeName, TypeParam, Visibility,
    },
    driver::Loaded,
};

/// How far a variable's type is followed through other variables when it is not written.
/// Why writing to a `String` cannot fail.
const WRITE: &str = "writing to a String cannot fail";

const INFERENCE_DEPTH: usize = 4;

/// One parsed file with its text.
#[derive(Debug)]
struct File {
    name: Box<str>,
    text: String,
    module: Module,
}

/// A range of one file, in the compiler's places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) file: Box<str>,
    pub(super) start: Position,
    /// The column after the last character, on the line of `start`.
    pub(super) end_col: u32,
}

/// What a name stands for.
#[derive(Debug)]
enum Found<'a> {
    Proc(&'a File, &'a Proc),
    Struct(&'a File, &'a Struct),
    Enum(&'a File, &'a Enum),
    Module(&'a File),
    Param(&'a File, &'a Proc, &'a Param),
    Local(&'a File, &'a Stmt),
}

/// A name in scope.
#[derive(Debug, Clone, Copy)]
enum Binding<'a> {
    Param(&'a Param),
    Let(&'a Stmt),
}

impl Binding<'_> {
    fn name(&self) -> &str {
        match self {
            Binding::Param(param) => &param.name,
            Binding::Let(stmt) => match &stmt.kind {
                StmtKind::Let { name, .. } => name,
                _ => "",
            },
        }
    }
}

/// The files of a program, as last parsed, to answer questions about names.
#[derive(Debug)]
pub(super) struct Index {
    files: Vec<File>,
}

impl Index {
    /// `texts` holds the text of each file by module name.
    pub(super) fn new(loaded: Vec<Loaded>, texts: &HashMap<String, String>) -> Self {
        let files = loaded
            .into_iter()
            .map(|file| File {
                text: texts.get(&*file.name).cloned().unwrap_or_default(),
                name: file.name,
                module: file.module,
            })
            .collect();
        Self { files }
    }

    /// The text of the file that is the module `name`, as it was parsed.
    pub(super) fn text(&self, name: &str) -> Option<&str> {
        self.file(name).map(|file| file.text.as_str())
    }

    fn file(&self, name: &str) -> Option<&File> {
        self.files.iter().find(|file| &*file.name == name)
    }

    /// What the name at `cursor` in the file `name` is, as Markdown, and the columns of the
    /// name. `line` is the line of the cursor as it is now, which can differ from the line
    /// that was parsed.
    pub(super) fn hover(&self, name: &str, cursor: Position, line: &str) -> Option<(String, Word)> {
        let (found, word) = self.resolve(name, cursor, line)?;
        let scope = self.file(name).map(|file| bindings(file, cursor));
        Some((
            describe(&found, scope.as_deref().unwrap_or_default(), self),
            word,
        ))
    }

    /// Where the name at `cursor` is declared.
    pub(super) fn definition(&self, name: &str, cursor: Position, line: &str) -> Option<Span> {
        let (found, _) = self.resolve(name, cursor, line)?;
        Some(match found {
            Found::Proc(file, item) => span_of(file, item.position, &["pub", "raw", "proc"])?,
            Found::Struct(file, item) => span_of(file, item.position, &["pub", "open", "struct"])?,
            Found::Enum(file, item) => span_of(file, item.position, &["pub", "enum"])?,
            Found::Local(file, stmt) => span_of(file, stmt.position, &["let", "mut"])?,
            Found::Param(file, _, param) => param_span(file, param)?,
            Found::Module(file) => Span {
                file: file.name.clone(),
                start: Position { line: 1, col: 1 },
                end_col: 1,
            },
        })
    }

    fn resolve(&self, name: &str, cursor: Position, line: &str) -> Option<(Found<'_>, Word)> {
        let file = self.file(name)?;
        let word = text::word_at(line, cursor.col)?;
        let chars: Vec<char> = line.chars().collect();
        let before = &chars[..usize::try_from(word.start - 1).ok()?.min(chars.len())];
        let after: String = chars
            .iter()
            .skip(usize::try_from(word.end - 1).ok()?)
            .collect();
        if before.last() == Some(&'.') {
            // a field or a method: its owner's type is the checker's to say
            return None;
        }
        let qualifier = before.strip_suffix(&[':', ':']).map(|rest| {
            rest.iter()
                .rev()
                .take_while(|found| text::is_word(**found))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<String>()
        });
        let found = match qualifier {
            Some(module) => {
                let other = self.file(&module)?;
                lookup(other, &word.text)?
            }
            // `shapes::` is a module, and `Shape::` an enum of this file
            None if after.starts_with("::") => match self.file(&word.text) {
                Some(module) => Found::Module(module),
                None => lookup(file, &word.text)?,
            },
            None => Self::local(file, cursor, &word.text).or_else(|| {
                lookup(file, &word.text).or_else(|| {
                    let imported = file
                        .module
                        .imports
                        .iter()
                        .any(|import| *import.name == *word.text);
                    imported.then(|| self.file(&word.text).map(Found::Module))?
                })
            })?,
        };
        Some((found, word))
    }

    fn local<'a>(file: &'a File, cursor: Position, name: &str) -> Option<Found<'a>> {
        let proc = proc_at(&file.module, cursor)?;
        let scope = scope(file, proc, cursor);
        // the last one is the innermost
        match scope.iter().rev().find(|binding| binding.name() == name)? {
            Binding::Param(param) => Some(Found::Param(file, proc, param)),
            Binding::Let(stmt) => Some(Found::Local(file, stmt)),
        }
    }
}

/// The proc, struct or enum called `name` in `file`.
fn lookup<'a>(file: &'a File, name: &str) -> Option<Found<'a>> {
    let procs = file.module.procs.iter();
    let structs = file.module.structs.iter();
    let enums = file.module.enums.iter();
    procs
        .filter(|item| *item.name == *name)
        .map(|item| Found::Proc(file, item))
        .chain(
            structs
                .filter(|item| *item.name == *name)
                .map(|item| Found::Struct(file, item)),
        )
        .chain(
            enums
                .filter(|item| *item.name == *name)
                .map(|item| Found::Enum(file, item)),
        )
        .next()
}

fn proc_at(module: &Module, cursor: Position) -> Option<&Proc> {
    module.procs.iter().find(|item| {
        text::order(item.position) <= text::order(cursor) && cursor.line <= item.end_line
    })
}

/// The names in scope at `cursor`, the outermost first.
fn bindings(file: &File, cursor: Position) -> Vec<Binding<'_>> {
    proc_at(&file.module, cursor).map_or_else(Vec::new, |item| scope(file, item, cursor))
}

fn scope<'a>(file: &File, item: &'a Proc, cursor: Position) -> Vec<Binding<'a>> {
    let mut found: Vec<_> = item.params.iter().map(Binding::Param).collect();
    if let ProcBody::Gruv(body) = &item.body {
        let end = Position {
            line: item.end_line.saturating_add(1),
            col: 1,
        };
        visible(&file.text, body, end, cursor, &mut found);
    }
    found
}

/// Adds the variables of `stmts` that can be seen at `cursor`. A statement lasts until the
/// next one starts, or until `end` for the last one, which is only a bound.
fn visible<'a>(
    text: &str,
    stmts: &'a [Stmt],
    end: Position,
    cursor: Position,
    found: &mut Vec<Binding<'a>>,
) {
    for (index, stmt) in stmts.iter().enumerate() {
        if text::order(stmt.position) > text::order(cursor) {
            break;
        }
        let next = stmts
            .get(index + 1)
            .map_or(end, |following| following.position);
        let inside = text::order(cursor) < text::order(next);
        match &stmt.kind {
            // a variable is not in scope in its own value, but its name is it
            StmtKind::Let { .. } if !inside || on_name(text, stmt, cursor) => {
                found.push(Binding::Let(stmt));
            }
            StmtKind::If {
                then, otherwise, ..
            } if inside => {
                visible(text, then, next, cursor, found);
                visible(text, otherwise, next, cursor, found);
            }
            StmtKind::IfIs {
                then, otherwise, ..
            } if inside => {
                visible(text, then, next, cursor, found);
                visible(text, otherwise, next, cursor, found);
            }
            StmtKind::Match { arms, .. } if inside => {
                for arm in arms {
                    visible(text, &arm.body, next, cursor, found);
                }
            }
            StmtKind::While { body, .. } | StmtKind::Defer { body, .. } if inside => {
                visible(text, body, next, cursor, found);
            }
            _ => {}
        }
    }
}

/// Whether `cursor` is on the name that a `let` declares.
fn on_name(text: &str, stmt: &Stmt, cursor: Position) -> bool {
    text::name_after(text, stmt.position, &["let", "mut"]).is_some_and(|word| {
        stmt.position.line == cursor.line && (word.start..=word.end).contains(&cursor.col)
    })
}

fn span_of(file: &File, from: Position, skip: &[&str]) -> Option<Span> {
    let word = text::name_after(&file.text, from, skip)?;
    Some(Span {
        file: file.name.clone(),
        start: find_line(&file.text, from, &word)?,
        end_col: word.end,
    })
}

/// The place of `word`, which `text::name_after` found from `from`: it can be on a later line.
fn find_line(text: &str, from: Position, word: &Word) -> Option<Position> {
    for line in from.line..from.line.saturating_add(4) {
        let first = if line == from.line { from.col } else { 1 };
        let mut col = first;
        while let Some(found) = text::word_at(text::line_of(text, line), col) {
            if found == *word {
                return Some(Position {
                    line,
                    col: found.start,
                });
            }
            col = found.end + 1;
        }
    }
    None
}

/// Where a parameter's name is: before the `:` that comes before its type.
fn param_span(file: &File, param: &Param) -> Option<Span> {
    let position = param.ty.position;
    let line = text::line_of(&file.text, position.line);
    let chars: Vec<char> = line.chars().collect();
    let limit = usize::try_from(position.col - 1).ok()?.min(chars.len());
    let colon = chars[..limit].iter().rposition(|found| *found == ':')?;
    // the name ends just before the colon, perhaps with spaces between
    let mut end = colon;
    while end > 0 && chars[end - 1] == ' ' {
        end -= 1;
    }
    let word = text::word_at(line, u32::try_from(end).ok()?)?;
    Some(Span {
        file: file.name.clone(),
        start: Position {
            line: position.line,
            col: word.start,
        },
        end_col: word.end,
    })
}

fn modifier_prefix(modifier: Modifier) -> &'static str {
    match modifier {
        Modifier::Bare => "",
        Modifier::Own { mutable: false } => "@",
        Modifier::Own { mutable: true } => "@mut ",
        Modifier::Borrow { mutable: false } => "&",
        Modifier::Borrow { mutable: true } => "&mut ",
        Modifier::Frozen => "#",
    }
}

fn type_text(ty: &TypeName) -> String {
    let pointer = if ty.pointer { "*" } else { "" };
    let module = ty
        .module
        .as_ref()
        .map_or_else(String::new, |module| format!("{module}::"));
    format!(
        "{}{pointer}{module}{}{}",
        modifier_prefix(ty.modifier),
        ty.name,
        args_text(&ty.args)
    )
}

/// `<i32, @String>` for written type arguments, and nothing when there are none.
fn args_text(args: &[TypeName]) -> String {
    if args.is_empty() {
        return String::new();
    }
    let args: Vec<_> = args.iter().map(type_text).collect();
    format!("<{}>", args.join(", "))
}

/// `<T, U has Clone>` for the type parameters of an item, and nothing when there are none.
fn generics_text(generics: &[TypeParam]) -> String {
    if generics.is_empty() {
        return String::new();
    }
    let shown: Vec<_> = generics
        .iter()
        .map(|generic| {
            if generic.bounds.is_empty() {
                generic.name.to_string()
            } else {
                format!("{} has {}", generic.name, generic.bounds.join(" + "))
            }
        })
        .collect();
    format!("<{}>", shown.join(", "))
}

/// How something of this type is held, in words.
fn held(modifier: Modifier) -> &'static str {
    match modifier {
        Modifier::Bare => {
            "owned, as its type parameter or pointer is (only these are written bare)"
        }
        Modifier::Own { mutable: false } => "owned, moved in (`@`)",
        Modifier::Own { mutable: true } => "owned and changeable, moved in (`@mut`)",
        Modifier::Borrow { mutable: false } => "borrowed, read only (`&`)",
        Modifier::Borrow { mutable: true } => "borrowed, can be written to (`&mut`)",
        Modifier::Frozen => "frozen, owned and never written (`#`)",
    }
}

fn visibility(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Public => "pub ",
        Visibility::Private => "",
    }
}

fn code_block(code: &str) -> String {
    format!("```gruv\n{code}\n```")
}

fn describe(found: &Found<'_>, scope: &[Binding<'_>], index: &Index) -> String {
    match found {
        Found::Proc(file, item) => describe_proc(file, item),
        Found::Struct(file, item) => describe_struct(file, item),
        Found::Enum(file, item) => describe_enum(file, item),
        Found::Module(file) => format!(
            "{}\n\nmodule, from `{}.gruv`",
            code_block(&format!("import {};", file.name)),
            file.name
        ),
        Found::Param(_, item, param) => format!(
            "{}\n\nparameter of `{}`, {}",
            code_block(&format!("{}: {}", param.name, type_text(&param.ty))),
            item.name,
            held(param.ty.modifier)
        ),
        Found::Local(file, stmt) => describe_local(file, stmt, scope, index),
    }
}

fn describe_proc(file: &File, item: &Proc) -> String {
    let params: Vec<_> = item
        .params
        .iter()
        .map(|param| format!("{}: {}", param.name, type_text(&param.ty)))
        .collect();
    let returns = item
        .returns
        .as_ref()
        .map_or_else(String::new, |ty| format!(" {}", type_text(ty)));
    let raw = if matches!(item.body, ProcBody::Raw(_)) {
        "raw "
    } else {
        ""
    };
    let mut out = code_block(&format!(
        "{}{raw}proc {}{}({}){returns}",
        visibility(item.visibility),
        item.name,
        generics_text(&item.generics),
        params.join(", ")
    ));
    for param in &item.params {
        let how = held(param.ty.modifier);
        write!(out, "\n- `{}`: {how}", param.name).expect(WRITE);
    }
    match &item.returns {
        Some(ty) => write!(out, "\n- returns `{}`", type_text(ty)),
        None => write!(out, "\n- returns nothing"),
    }
    .expect(WRITE);
    write!(out, "\n\nin `{}.gruv`", file.name).expect(WRITE);
    out
}

fn describe_struct(file: &File, item: &Struct) -> String {
    let fields: Vec<_> = item
        .fields
        .iter()
        .map(|field| format!("    {}: {},", field.name, type_text(&field.ty)))
        .collect();
    let open = if item.open { "open " } else { "" };
    let mut out = code_block(&format!(
        "{}{open}struct {}{} {{\n{}\n}}",
        visibility(item.visibility),
        item.name,
        generics_text(&item.generics),
        fields.join("\n")
    ));
    let abilities: Vec<_> = file
        .module
        .abilities
        .iter()
        .filter(|ability| *ability.ty == *item.name)
        .map(|ability| format!("`{}`", ability.name))
        .collect();
    if abilities.is_empty() {
        out.push_str("\n\nabilities: none");
    } else {
        write!(out, "\n\nabilities: {}", abilities.join(", ")).expect(WRITE);
    }
    write!(out, "\n\nin `{}.gruv`", file.name).expect(WRITE);
    out
}

fn describe_enum(file: &File, item: &Enum) -> String {
    let variants: Vec<_> = item
        .variants
        .iter()
        .map(|variant| {
            let data: Vec<_> = variant.data.iter().map(type_text).collect();
            if data.is_empty() {
                format!("    {},", variant.name)
            } else {
                format!("    {}({}),", variant.name, data.join(", "))
            }
        })
        .collect();
    let mut out = code_block(&format!(
        "{}enum {}{} {{\n{}\n}}",
        visibility(item.visibility),
        item.name,
        generics_text(&item.generics),
        variants.join("\n")
    ));
    let abilities: Vec<_> = file
        .module
        .abilities
        .iter()
        .filter(|ability| *ability.ty == *item.name)
        .map(|ability| format!("`{}`", ability.name))
        .collect();
    if abilities.is_empty() {
        out.push_str("\n\nabilities: none");
    } else {
        write!(out, "\n\nabilities: {}", abilities.join(", ")).expect(WRITE);
    }
    write!(out, "\n\nin `{}.gruv`", file.name).expect(WRITE);
    out
}

fn describe_local(file: &File, stmt: &Stmt, scope: &[Binding<'_>], index: &Index) -> String {
    let StmtKind::Let {
        name,
        mutable,
        writable,
        annotation,
        value,
    } = &stmt.kind
    else {
        return String::new();
    };
    let ty = annotation
        .as_ref()
        .map(type_text)
        .or_else(|| infer(&value.kind, file, scope, index, INFERENCE_DEPTH).map(owned));
    let shown = ty.as_deref().unwrap_or("_");
    let marks = if *mutable { "mut " } else { "" };
    let mut out = code_block(&format!("let {marks}{name}: {shown}"));
    if ty.is_none() {
        out.push_str("\n\nits type is inferred, and not shown here");
    }
    out.push_str("\n\nlocal variable, owned");
    if *mutable {
        out.push_str(", can be assigned again");
    }
    if *writable {
        out.push_str(", can be written to");
    }
    out
}

/// A type as a variable holds it: owned, so written with `@`, unless it says otherwise.
fn owned(ty: String) -> String {
    if ty.starts_with(['@', '&', '#']) {
        ty
    } else {
        format!("@{ty}")
    }
}

/// The type of a value, where the parse tree and the names it can see say.
fn infer(
    kind: &ExprKind,
    file: &File,
    scope: &[Binding<'_>],
    index: &Index,
    depth: usize,
) -> Option<String> {
    let depth = depth.checked_sub(1)?;
    match kind {
        ExprKind::Bool(_) => Some("bool".to_owned()),
        ExprKind::Str(_) => Some("&c::char".to_owned()),
        ExprKind::Struct(literal) => {
            // a generic type needs its arguments, which are worked out and not shown here
            let owner = literal
                .module
                .as_deref()
                .map_or(Some(file), |module| index.file(module))?;
            let generic = owner
                .module
                .structs
                .iter()
                .any(|item| item.name == literal.name && !item.generics.is_empty());
            if generic && literal.args.is_empty() {
                return None;
            }
            Some(match &literal.module {
                Some(module) => {
                    format!("{module}::{}{}", literal.name, args_text(&literal.args))
                }
                None => format!("{}{}", literal.name, args_text(&literal.args)),
            })
        }
        ExprKind::Variant(literal) => {
            let owner = literal
                .path
                .module
                .as_deref()
                .map_or(Some(file), |module| index.file(module))?;
            // an enum that is not in the file is one of the prelude, which is generic
            let found = owner
                .module
                .enums
                .iter()
                .find(|item| item.name == literal.path.enum_name);
            let generic = found.is_none_or(|item| !item.generics.is_empty());
            if generic && literal.path.args.is_empty() {
                return None;
            }
            Some(match &literal.path.module {
                Some(module) => format!(
                    "{module}::{}{}",
                    literal.path.enum_name,
                    args_text(&literal.path.args)
                ),
                None => format!(
                    "{}{}",
                    literal.path.enum_name,
                    args_text(&literal.path.args)
                ),
            })
        }
        ExprKind::Call(callee, _) => {
            let owner = match &callee.module {
                Some(module) => index.file(module)?,
                None => file,
            };
            let item = owner
                .module
                .procs
                .iter()
                .find(|item| item.name == callee.name)?;
            // the type of a call to a generic proc depends on its arguments
            if !item.generics.is_empty() {
                return None;
            }
            item.returns.as_ref().map(type_text)
        }
        ExprKind::Try(node) => success_type(&infer(&node.value.kind, file, scope, index, depth)?),
        ExprKind::Name(name) => match scope
            .iter()
            .rev()
            .find(|binding| binding.name() == &**name)?
        {
            Binding::Param(param) => Some(type_text(&param.ty)),
            Binding::Let(stmt) => match &stmt.kind {
                StmtKind::Let {
                    annotation: Some(ty),
                    ..
                } => Some(type_text(ty)),
                StmtKind::Let { value, .. } => infer(&value.kind, file, scope, index, depth),
                _ => None,
            },
        },
        _ => None,
    }
}

/// What a `?` gives for a value of type `shown`: the first type argument of a `Maybe` or a
/// `Result`, as written.
fn success_type(shown: &str) -> Option<String> {
    let inner = shown.trim_start_matches('@');
    let arguments = inner
        .strip_prefix("Maybe<")
        .or_else(|| inner.strip_prefix("Result<"))?
        .strip_suffix('>')?;
    let mut depth = 0_usize;
    let end = arguments
        .char_indices()
        .find(|(_, found)| {
            match found {
                '<' => depth += 1,
                '>' => depth = depth.saturating_sub(1),
                _ => {}
            }
            *found == ',' && depth == 0
        })
        .map_or(arguments.len(), |(at, _)| at);
    Some(arguments[..end].trim().to_owned())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::driver;

    const MAIN: &str = "import player;\n\
        struct Point { x: @i32, y: @mut i32, }\n\
        Point has Copy;\n\
        pub proc shift(p: &mut Point, by: @i32) @i32 {\n\
        \x20   let n = by;\n\
        \x20   return n;\n\
        }\n\
        proc main() {\n\
        \x20   let origin = Point { x: 1, y: 2 };\n\
        \x20   let mut total = shift(&mut origin, 3);\n\
        \x20   let q = player::spawn(1);\n\
        \x20   if true {\n\
        \x20       let inner = total;\n\
        \x20       total = inner;\n\
        \x20   }\n\
        \x20   let after = origin;\n\
        }\n";
    const PLAYER: &str = "pub struct Player { hp: @mut i32, }\n\
        pub proc spawn(hp: @i32) @Player { return Player { hp: hp }; }\n";

    fn index() -> Index {
        let parse = |name: &str, text: &str| {
            driver::parse_file(name, Path::new(&format!("{name}.gruv")), text).unwrap()
        };
        let texts = HashMap::from([
            ("main".to_owned(), MAIN.to_owned()),
            ("player".to_owned(), PLAYER.to_owned()),
        ]);
        Index::new(vec![parse("main", MAIN), parse("player", PLAYER)], &texts)
    }

    /// The place of the `n`th match of `needle` in `MAIN`, and its line.
    fn at(needle: &str, nth: usize) -> (Position, &'static str) {
        let (line, text) = MAIN
            .lines()
            .enumerate()
            .filter(|(_, line)| line.contains(needle))
            .nth(nth)
            .unwrap();
        let col = text.find(needle).unwrap() + 1;
        (
            Position {
                line: u32::try_from(line).unwrap() + 1,
                col: u32::try_from(col).unwrap(),
            },
            text,
        )
    }

    fn hover(needle: &str, nth: usize) -> Option<String> {
        let (position, line) = at(needle, nth);
        index().hover("main", position, line).map(|found| found.0)
    }

    fn definition(needle: &str, nth: usize) -> Option<Span> {
        let (position, line) = at(needle, nth);
        index().definition("main", position, line)
    }

    #[test]
    fn a_proc_says_how_it_takes_each_value() {
        let shown = hover("shift(&mut", 0).unwrap();
        assert!(
            shown.contains("pub proc shift(p: &mut Point, by: @i32) @i32"),
            "{shown}"
        );
        assert!(
            shown.contains("`p`: borrowed, can be written to (`&mut`)"),
            "{shown}"
        );
        assert!(shown.contains("returns `@i32`"), "{shown}");
    }

    #[test]
    fn a_generic_item_shows_its_type_parameters() {
        let source = "\
struct Pair<A, B> { first: A, second: B, }
enum Opt<T> { Some(T), None, }
proc first<T>(p: &Pair<T, T>) @Opt<T> { return Opt::None; }
proc main() {
    let p = Pair<@i32, @i32> { first: 1, second: 2 };
    let q = first(&p);
}
";
        let parsed = driver::parse_file("main", Path::new("main.gruv"), source).unwrap();
        let texts = HashMap::from([("main".to_owned(), source.to_owned())]);
        let index = Index::new(vec![parsed], &texts);
        let hover = |needle: &str| {
            let (row, text) = source
                .lines()
                .enumerate()
                .find(|(_, line)| line.contains(needle))
                .unwrap();
            let position = Position {
                line: u32::try_from(row).unwrap() + 1,
                col: u32::try_from(text.find(needle).unwrap()).unwrap() + 1,
            };
            index.hover("main", position, text).map(|found| found.0)
        };
        let shown = hover("first(&p)").unwrap();
        assert!(
            shown.contains("proc first<T>(p: &Pair<T, T>) @Opt<T>"),
            "{shown}"
        );
        let shown = hover("Pair<@i32").unwrap();
        assert!(shown.contains("struct Pair<A, B> {"), "{shown}");
        let shown = hover("p = Pair").unwrap();
        assert!(shown.contains("let p: @Pair<@i32, @i32>"), "{shown}");
        let shown = hover("q = first").unwrap();
        assert!(shown.contains("inferred, and not shown"), "{shown}");
    }

    #[test]
    fn a_question_mark_shows_the_type_of_what_it_gives() {
        let source = "\
proc half(n: @i32) @Result<@i32, @bool> { return Result::Ok(n / 2); }
proc run() @Result<@i32, @bool> {
    let n = half(4)?;
    let m = half(n.copy())? {
        out 0;
    };
    return Result::Ok(m.copy());
}
proc main() {}
";
        let parsed = driver::parse_file("main", Path::new("main.gruv"), source).unwrap();
        let texts = HashMap::from([("main".to_owned(), source.to_owned())]);
        let index = Index::new(vec![parsed], &texts);
        let hover = |needle: &str| {
            let (row, text) = source
                .lines()
                .enumerate()
                .find(|(_, line)| line.contains(needle))
                .unwrap();
            let position = Position {
                line: u32::try_from(row).unwrap() + 1,
                col: u32::try_from(text.find(needle).unwrap()).unwrap() + 1,
            };
            index.hover("main", position, text).map(|found| found.0)
        };
        let shown = hover("n = half").unwrap();
        assert!(shown.contains("let n: @i32"), "{shown}");
        let shown = hover("m = half").unwrap();
        assert!(shown.contains("let m: @i32"), "{shown}");
    }

    #[test]
    fn the_success_type_of_a_maybe_or_a_result_is_its_first_argument() {
        assert_eq!(success_type("@Result<i32, bool>").as_deref(), Some("i32"));
        assert_eq!(
            success_type("Maybe<Pair<i32, i32>>").as_deref(),
            Some("Pair<i32, i32>")
        );
        assert_eq!(
            success_type("Result<Maybe<i32>, bool>").as_deref(),
            Some("Maybe<i32>")
        );
        assert_eq!(success_type("Point"), None, "not a `Maybe` or a `Result`");
    }

    #[test]
    fn a_struct_shows_its_fields_and_abilities() {
        let shown = hover("Point {", 1).unwrap();
        assert!(shown.contains("y: @mut i32,"), "{shown}");
        assert!(shown.contains("abilities: `Copy`"), "{shown}");
    }

    #[test]
    fn a_name_in_another_file_is_found_through_its_module() {
        let shown = hover("spawn", 0).unwrap();
        assert!(
            shown.contains("pub proc spawn(hp: @i32) @Player"),
            "{shown}"
        );
        assert!(shown.contains("in `player.gruv`"), "{shown}");
        let target = definition("spawn", 0).unwrap();
        assert_eq!(&*target.file, "player");
        assert_eq!(target.start, Position { line: 2, col: 10 });
        assert_eq!(target.end_col, 15);
        let module = definition("player::", 0).unwrap();
        assert_eq!((&*module.file, module.start.line), ("player", 1));
    }

    #[test]
    fn a_variable_shows_its_type_and_how_it_is_held_and_leads_to_its_let() {
        let shown = hover("origin, 3", 0).unwrap();
        assert!(shown.contains("let origin: @Point"), "{shown}");
        assert!(shown.contains("local variable, owned"), "{shown}");
        let target = definition("origin, 3", 0).unwrap();
        assert_eq!(
            (target.start, target.end_col),
            (Position { line: 9, col: 9 }, 15)
        );
        let total = hover("total = inner", 0).unwrap();
        assert!(total.contains("let mut total: @i32"), "{total}");
        assert!(total.contains("can be assigned again"), "{total}");
        let made = hover("q = player", 0).unwrap();
        assert!(made.contains("let q: @Player"), "{made}");
    }

    #[test]
    fn a_parameter_shows_how_it_is_taken_and_leads_to_the_proc_header() {
        let shown = hover("by;", 0).unwrap();
        assert!(shown.contains("by: @i32"), "{shown}");
        let target = definition("by;", 0).unwrap();
        assert_eq!(
            (target.start, target.end_col),
            (Position { line: 4, col: 31 }, 33)
        );
    }

    #[test]
    fn a_variable_is_only_seen_where_it_is_in_scope() {
        assert!(hover("inner;", 0).is_some(), "inside its block");
        assert!(hover("origin;", 0).is_some());
        // `inner` is out of scope after the `if`: a use there finds nothing
        let (position, _) = at("let after", 0);
        assert!(index().hover("main", position, "inner").is_none());
    }

    #[test]
    fn a_variable_is_not_in_scope_in_its_own_value() {
        let (position, _) = at("let n = by", 0);
        let line = "    let n = n;";
        assert!(
            index()
                .hover(
                    "main",
                    Position {
                        col: 13,
                        ..position
                    },
                    line
                )
                .is_none()
        );
    }

    #[test]
    fn a_field_a_literal_and_empty_space_have_no_hover() {
        assert!(hover("x: 1", 0).is_none());
        assert!(hover("= Point", 0).is_none());
        assert!(
            index()
                .hover("missing", Position { line: 1, col: 1 }, "x")
                .is_none()
        );
    }

    #[test]
    fn an_enum_shows_its_variants_and_leads_to_its_declaration() {
        let text = "pub enum Shape {\n    Circle(@i32),\n    Rect(@i32, @i32),\n    Empty,\n}\n\
            proc main() {\n    let a = Shape::Empty;\n    match &a {\n        \
            Shape::Circle(r) => { }\n        Shape::Rect(_, _) => { }\n        \
            Shape::Empty => { }\n    }\n}\n";
        let file = driver::parse_file("main", Path::new("main.gruv"), text).unwrap();
        let index = Index::new(
            vec![file],
            &HashMap::from([("main".to_owned(), text.to_owned())]),
        );
        let line = "    let a = Shape::Empty;";
        let position = Position { line: 7, col: 14 };
        let (shown, _) = index.hover("main", position, line).unwrap();
        assert!(shown.contains("pub enum Shape {"), "{shown}");
        assert!(shown.contains("    Rect(@i32, @i32),"), "{shown}");
        assert!(shown.contains("    Empty,"), "{shown}");
        let target = index.definition("main", position, line).unwrap();
        assert_eq!(target.start, Position { line: 1, col: 10 });
        let local = index
            .hover("main", Position { line: 7, col: 9 }, line)
            .unwrap();
        assert!(local.0.contains("let a: @Shape"), "{}", local.0);
        let arm = "        Shape::Circle(r) => { }";
        let on_binding = Position { line: 10, col: 24 };
        assert!(
            index.hover("main", on_binding, arm).is_none(),
            "a name that a pattern binds is not found, and nothing fails"
        );
    }
}
