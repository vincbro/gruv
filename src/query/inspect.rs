//! What the compiler knows at a line of a program, or about a name: the data of the `inspect`
//! tool.

use std::{collections::BTreeSet, slice};

use super::{Analysis, Diagnostic, EnumSignature, ProcSignature, Source, StructSignature};
use crate::{
    ast::Position,
    check::{
        Declarations, Disposal, Held, LocalFact, MovedLocal, OwedLocal, ProcFacts, StatementFact,
        ir::{self, Exit, Expr, ExprKind, Stmt},
    },
    code::Code,
    query,
};

/// What to inspect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target<'a> {
    /// A line of the entry file, and a column on it if there is one.
    Line { line: u32, column: Option<u32> },
    /// A variable, proc or struct: `name`, or `module::name` for a proc or struct.
    Name(&'a str),
}

/// Whether a variable is moved at a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Moved {
    No,
    /// On some of the paths that reach the point, and where it was moved on the first.
    SomePath(Position),
    /// On every path that reaches the point.
    EveryPath(Position),
}

/// Whether a variable still owes a `free`, a move or a `leak` at a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Due {
    /// It owns nothing, or it was already freed, moved or leaked.
    No,
    /// On some of the paths that reach the point, and where it was last used on the first.
    SomePath(Position),
    /// On every path that reaches the point.
    EveryPath(Position),
}

/// A variable the compiler knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VariableFact {
    pub(crate) name: Box<str>,
    /// The proc it is in.
    pub(crate) proc: Box<str>,
    pub(crate) file: Box<str>,
    pub(crate) ty: Box<str>,
    pub(crate) held: Held,
    /// Declared with `let mut`, so it can be given a new value.
    pub(crate) reassignable: bool,
    /// Whether what it holds can be written to.
    pub(crate) writable: bool,
    pub(crate) param: bool,
    /// Where it is declared. For a parameter this is where its type is written.
    pub(crate) declared: Position,
    /// Whether it is moved when the statement starts.
    pub(crate) moved: Moved,
    /// Whether it is moved when the statement is done. For a name there is no statement: both
    /// are the state at the end of the variable's scope.
    pub(crate) moved_after: Moved,
    /// How it was given up where it is moved: `moved`, `freed` or `leaked`.
    pub(crate) disposal: Option<Disposal>,
    /// Whether it is still due to be freed, moved or leaked when the statement starts.
    pub(crate) due: Due,
    /// The same when the statement is done.
    pub(crate) due_after: Due,
    /// The last place it is used or moved in the proc.
    pub(crate) last_use: Option<Position>,
}

/// A proc and what is around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProcFact {
    pub(crate) signature: ProcSignature,
    /// The procs it calls, as `module::name`, in order. Empty for a `raw` function, whose body the
    /// compiler does not read.
    pub(crate) calls: Vec<Box<str>>,
    /// The procs that call it, as `module::name`.
    pub(crate) called_by: Vec<Box<str>>,
}

/// What was found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Inspection {
    /// The proc that the line is in, for a line.
    pub(crate) proc: Option<Box<str>>,
    /// Where the statement that the line is in starts, for a line.
    pub(crate) statement: Option<Position>,
    pub(crate) variables: Vec<VariableFact>,
    pub(crate) procs: Vec<ProcFact>,
    pub(crate) structs: Vec<StructSignature>,
    pub(crate) enums: Vec<EnumSignature>,
}

/// What the compiler knows at `target` in a program that has no errors, or its errors. For a
/// line the errors are the ones at or before it in the entry file, or all of them if none is.
pub(crate) fn inspect(
    entry: Source<'_>,
    imports: &[Source<'_>],
    target: Target<'_>,
) -> Result<Inspection, Vec<Diagnostic>> {
    let entry_file = query::file_name(entry.name);
    let loaded = query::load_sources(entry, imports)
        .map_err(|error| query::diagnostics_of(&error, &entry_file))?;
    let analysis = query::analyze_recording(&loaded, true).map_err(|errors| match target {
        Target::Line { line, .. } => {
            earlier_errors(errors, &entry_file.display().to_string(), line)
        }
        Target::Name(_) => errors,
    })?;
    let missing = |message: String| {
        let start = Position { line: 1, col: 1 };
        vec![query::simple(
            Code::NoSuchItem,
            &entry_file,
            start,
            &message,
        )]
    };
    match target {
        Target::Line { line, column } => {
            let module = analysis
                .modules
                .first()
                .expect("a program has its entry module");
            let (index, proc) = module
                .procs
                .iter()
                .enumerate()
                .find(|(_, proc)| (proc.lines.first..=proc.lines.last).contains(&line))
                .ok_or_else(|| missing(format!("line {line} is not inside a proc")))?;
            let at = Position {
                line,
                col: column.unwrap_or(u32::MAX),
            };
            let facts = &analysis.facts[0][index];
            Ok(at_line(
                &module.path,
                proc,
                facts,
                &analysis.declarations,
                at,
            ))
        }
        Target::Name(name) => {
            let found = by_name(&analysis, name);
            if found.variables.is_empty()
                && found.procs.is_empty()
                && found.structs.is_empty()
                && found.enums.is_empty()
            {
                return Err(missing(format!(
                    "there is no variable, function, struct or enum called `{name}`"
                )));
            }
            Ok(found)
        }
    }
}

fn earlier_errors(errors: Vec<Diagnostic>, file: &str, line: u32) -> Vec<Diagnostic> {
    let earlier: Vec<Diagnostic> = errors
        .iter()
        .filter(|error| &*error.location.file == file && error.location.position.line <= line)
        .cloned()
        .collect();
    if earlier.is_empty() { errors } else { earlier }
}

fn moved_of(list: &[MovedLocal], local: &str) -> Moved {
    match list.iter().find(|moved| &*moved.local == local) {
        None => Moved::No,
        Some(found) if found.every => Moved::EveryPath(found.at),
        Some(found) => Moved::SomePath(found.at),
    }
}

fn due_of(list: &[OwedLocal], local: &str) -> Due {
    match list.iter().find(|owed| &*owed.local == local) {
        None => Due::No,
        Some(found) if found.every => Due::EveryPath(found.last),
        Some(found) => Due::SomePath(found.last),
    }
}

fn disposal_of(list: &[MovedLocal], local: &str) -> Option<Disposal> {
    list.iter()
        .find(|moved| &*moved.local == local)
        .map(|moved| moved.how)
}

/// What the graph says before and after a statement.
struct Around<'a> {
    before: &'a [MovedLocal],
    after: &'a [MovedLocal],
    owed_before: &'a [OwedLocal],
    owed_after: &'a [OwedLocal],
}

impl<'a> Around<'a> {
    fn empty() -> Self {
        Self {
            before: &[],
            after: &[],
            owed_before: &[],
            owed_after: &[],
        }
    }

    /// The state when the statement is done, both before and after.
    fn at_end(statement: &'a StatementFact) -> Self {
        Self {
            before: &statement.after,
            after: &statement.after,
            owed_before: &statement.owed_after,
            owed_after: &statement.owed_after,
        }
    }

    /// The state around the statement.
    fn of(statement: &'a StatementFact) -> Self {
        Self {
            before: &statement.before,
            after: &statement.after,
            owed_before: &statement.owed_before,
            owed_after: &statement.owed_after,
        }
    }
}

/// Where a variable is, for [`variable`].
struct Home<'a> {
    proc: &'a str,
    file: &'a str,
    facts: &'a ProcFacts,
    declarations: &'a Declarations,
}

fn variable(home: &Home<'_>, local: &LocalFact, around: &Around<'_>) -> VariableFact {
    let (before, after) = (around.before, around.after);
    VariableFact {
        name: local.name.clone(),
        proc: home.proc.into(),
        file: home.file.into(),
        ty: home.declarations.name_of(local.ty).into(),
        held: local.held,
        reassignable: local.reassignable,
        writable: matches!(local.held, Held::OwnMut | Held::BorrowMut),
        param: local.param,
        declared: local.declared,
        moved: moved_of(before, &local.local),
        moved_after: moved_of(after, &local.local),
        disposal: disposal_of(after, &local.local),
        due: due_of(around.owed_before, &local.local),
        due_after: due_of(around.owed_after, &local.local),
        last_use: home.facts.last_uses.get(&local.local).copied(),
    }
}

fn at_line(
    path: &str,
    proc: &ir::Proc,
    facts: &ProcFacts,
    declarations: &Declarations,
    at: Position,
) -> Inspection {
    let statement = facts.statement_at(at);
    let around = statement.map_or_else(Around::empty, |index| Around::of(&facts.statements[index]));
    let home = Home {
        proc: &proc.name,
        file: path,
        facts,
        declarations,
    };
    let variables = facts
        .in_scope(statement)
        .map(|local| variable(&home, local, &around))
        .collect();
    Inspection {
        proc: Some(proc.name.clone()),
        statement: statement.map(|index| facts.statements[index].position),
        variables,
        ..Inspection::default()
    }
}

/// The variables called `wanted` in a proc, each as it stands at the end of its scope.
fn named_variables(home: &Home<'_>, wanted: &str) -> Vec<VariableFact> {
    let facts = home.facts;
    let named = facts.locals.iter().filter(|local| *local.name == *wanted);
    named
        .map(|local| {
            let last = local.to.checked_sub(1).filter(|last| *last >= local.from);
            let around = last.map_or_else(Around::empty, |last| {
                Around::at_end(&facts.statements[last])
            });
            variable(home, local, &around)
        })
        .collect()
}

fn by_name(analysis: &Analysis, name: &str) -> Inspection {
    let declarations = &analysis.declarations;
    let (wanted_module, wanted) = match name.split_once("::") {
        Some((module, name)) => (Some(module), name),
        None => (None, name),
    };
    let mut found = Inspection::default();
    let calls = call_graph(analysis);
    for (module, facts) in analysis.modules.iter().zip(&analysis.facts) {
        if wanted_module.is_some_and(|wanted| wanted != &*module.name) {
            continue;
        }
        for (proc, proc_facts) in module.procs.iter().zip(facts) {
            if *proc.name == *wanted {
                let this = format!("{}::{}", module.name, proc.name);
                found.procs.push(ProcFact {
                    signature: query::proc_signature(proc, &module.name, declarations),
                    calls: calls
                        .iter()
                        .filter(|(from, _)| **from == *this)
                        .map(|(_, to)| to.clone())
                        .collect(),
                    called_by: calls
                        .iter()
                        .filter(|(_, to)| **to == *this)
                        .map(|(from, _)| from.clone())
                        .collect(),
                });
            }
            if wanted_module.is_some() {
                continue;
            }
            let home = Home {
                proc: &proc.name,
                file: &module.path,
                facts: proc_facts,
                declarations,
            };
            found.variables.extend(named_variables(&home, wanted));
        }
    }
    for item in declarations.written_structs() {
        let here = wanted_module.is_none_or(|module| module == &*item.module);
        if here && *item.name == *wanted {
            found
                .structs
                .push(query::struct_signature(&item, declarations));
        }
    }
    for item in declarations.written_enums() {
        let here = wanted_module.is_none_or(|module| module == &*item.module);
        if here && *item.name == *wanted {
            found.enums.push(query::enum_signature(&item, declarations));
        }
    }
    found
}

/// Every call between procs of the program, as `(caller, callee)` in `module::name` form, in
/// the order of the callers and then of the calls, without repeats.
fn call_graph(analysis: &Analysis) -> Vec<(Box<str>, Box<str>)> {
    let mut edges = Vec::new();
    let mut seen = BTreeSet::new();
    for module in &analysis.modules {
        for proc in &module.procs {
            let ir::Body::Gruv(body) = &proc.body else {
                continue;
            };
            let from: Box<str> = format!("{}::{}", module.name, proc.name).into();
            let mut callees = Vec::new();
            calls_in_stmts(body, &mut callees);
            callees.retain(|to| seen.insert((from.clone(), to.clone())));
            edges.extend(callees.into_iter().map(|to| (from.clone(), to)));
        }
    }
    edges
}

fn calls_in_stmts(stmts: &[Stmt], found: &mut Vec<Box<str>>) {
    for stmt in stmts {
        match stmt {
            Stmt::Let { value, .. } | Stmt::Assign { value, .. } | Stmt::Expr(value) => {
                calls_in_expr(value, found);
            }
            Stmt::If {
                condition,
                then,
                otherwise,
            } => {
                calls_in_expr(condition, found);
                calls_in_stmts(then, found);
                calls_in_stmts(otherwise, found);
            }
            Stmt::IfIs {
                then, otherwise, ..
            } => {
                calls_in_stmts(then, found);
                calls_in_stmts(otherwise, found);
            }
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    calls_in_stmts(&arm.body, found);
                }
            }
            Stmt::Block(inner) => calls_in_stmts(inner, found),
            Stmt::While {
                condition,
                step,
                body,
            } => {
                calls_in_expr(condition, found);
                calls_in_stmts(body, found);
                if let Some(step) = step {
                    calls_in_stmts(slice::from_ref(step), found);
                }
            }
            Stmt::Return(Some(value)) => calls_in_expr(value, found),
            Stmt::Return(None) | Stmt::Break | Stmt::Continue | Stmt::Out => {}
        }
    }
}

fn calls_in_expr(expr: &Expr, found: &mut Vec<Box<str>>) {
    match &expr.kind {
        ExprKind::Call(name, args) => {
            for arg in args {
                calls_in_expr(arg, found);
            }
            found.push(format!("{}::{}", name.module, name.name).into());
        }
        ExprKind::Struct(_, fields) => {
            for (_, value) in fields {
                calls_in_expr(value, found);
            }
        }
        ExprKind::Variant(_, _, values) => {
            for value in values {
                calls_in_expr(value, found);
            }
        }
        ExprKind::Unary(_, operand) => calls_in_expr(operand, found),
        ExprKind::Binary(_, left, right) => {
            calls_in_expr(left, found);
            calls_in_expr(right, found);
        }
        ExprKind::Integer(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Str(_)
        | ExprKind::Place(_)
        | ExprKind::Dispose { .. }
        | ExprKind::Payload { .. }
        | ExprKind::Borrow(_) => {}
        ExprKind::Try(node) => {
            calls_in_expr(&node.value, found);
            match &node.exit {
                Exit::Return(stmts) | Exit::Handle { body: stmts, .. } => {
                    calls_in_stmts(stmts, found);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOVES: &str = "struct P { x: @i32 }

proc eat(p: @P) {
}

proc main() {
    let a = P { x: 1 };
    let b = P { x: 2 };
    if true {
        eat(@a);
        eat(@b);
    } else {
        eat(@b);
    }
    let mut c = P { x: 3 };
    eat(@c);
    c = P { x: 4 };
    eat(@c);
}
";

    fn source(text: &str) -> Source<'_> {
        Source { name: "main", text }
    }

    fn line(text: &str, line: u32) -> Inspection {
        let target = Target::Line { line, column: None };
        inspect(source(text), &[], target).unwrap()
    }

    fn named<'a>(found: &'a Inspection, name: &str) -> &'a VariableFact {
        found
            .variables
            .iter()
            .find(|variable| &*variable.name == name)
            .unwrap_or_else(|| panic!("no variable {name} in {:?}", found.variables))
    }

    fn at(line: u32, col: u32) -> Position {
        Position { line, col }
    }

    #[test]
    fn a_move_in_both_branches_is_on_every_path_and_in_one_on_some_path() {
        let found = line(MOVES, 16);
        assert_eq!(named(&found, "a").moved, Moved::SomePath(at(10, 13)));
        assert_eq!(named(&found, "b").moved, Moved::EveryPath(at(11, 13)));
        assert_eq!(found.proc.as_deref(), Some("main"));
        assert_eq!(found.statement, Some(at(16, 5)));
    }

    #[test]
    fn a_variable_is_not_moved_before_its_move_and_is_after_it() {
        let found = line(MOVES, 10);
        let moved_a = named(&found, "a");
        assert_eq!(moved_a.moved, Moved::No);
        assert_eq!(moved_a.moved_after, Moved::EveryPath(at(10, 13)));
        assert_eq!(moved_a.held, Held::Own);
        assert_eq!(&*moved_a.ty, "P");
        assert!(!moved_a.reassignable && !moved_a.writable && !moved_a.param);
        assert_eq!(moved_a.declared, at(7, 5));
        assert!(
            found
                .variables
                .iter()
                .all(|variable| &*variable.name != "c"),
            "c is declared later"
        );
    }

    #[test]
    fn a_new_value_after_a_move_is_not_moved() {
        let found = line(MOVES, 17);
        let c = named(&found, "c");
        assert_eq!(c.moved, Moved::EveryPath(at(16, 9)));
        assert_eq!(c.moved_after, Moved::No);
        assert!(c.reassignable);
        assert_eq!(c.last_use, Some(at(18, 9)));
    }

    #[test]
    fn a_move_before_a_break_is_moved_on_some_path_after_the_loop() {
        let text = "struct P { x: @i32 }\n\nproc eat(p: @P) {\n}\n\nproc main() {\n    \
                    let a = P { x: 1 };\n    while true {\n        eat(@a);\n        break;\n    }\n    \
                    let n = 1;\n}\n";
        let found = line(text, 12);
        assert_eq!(named(&found, "a").moved, Moved::SomePath(at(9, 13)));
    }

    #[test]
    fn parameters_show_how_they_are_held() {
        let text = "struct P { x: @mut i32 }\n\nproc f(a: &P, b: &mut P, c: @mut P, d: @P) {\n    let n = 1;\n}\n\nproc main() {\n}\n";
        let found = line(text, 4);
        let how = |name| {
            let variable = named(&found, name);
            (variable.held, variable.writable, variable.param)
        };
        assert_eq!(how("a"), (Held::Borrow, false, true));
        assert_eq!(how("b"), (Held::BorrowMut, true, true));
        assert_eq!(how("c"), (Held::OwnMut, true, true));
        assert_eq!(how("d"), (Held::Own, false, true));
        // before the first statement only the parameters are there
        assert_eq!(line(text, 3).variables.len(), 4);
    }

    #[test]
    fn a_name_finds_variables_procs_and_structs() {
        let found = inspect(source(MOVES), &[], Target::Name("eat")).unwrap();
        assert_eq!(found.procs.len(), 1);
        assert_eq!(&*found.procs[0].signature.name, "eat");
        assert_eq!(&*found.procs[0].called_by, ["main::main".into()]);
        assert_eq!(found.procs[0].calls.len(), 0);
        let main = inspect(source(MOVES), &[], Target::Name("main")).unwrap();
        assert_eq!(&*main.procs[0].calls, ["main::eat".into()]);
        let structs = inspect(source(MOVES), &[], Target::Name("P")).unwrap();
        assert_eq!(&*structs.structs[0].fields[0].name, "x");
        let variable = inspect(source(MOVES), &[], Target::Name("c")).unwrap();
        assert_eq!(variable.variables.len(), 1);
        assert_eq!(variable.variables[0].moved, Moved::EveryPath(at(18, 9)));
        let missing = inspect(source(MOVES), &[], Target::Name("nope")).unwrap_err();
        assert_eq!(missing[0].code, Code::NoSuchItem);
    }

    #[test]
    fn a_line_outside_any_proc_is_an_error() {
        let target = Target::Line {
            line: 1,
            column: None,
        };
        let errors = inspect(source(MOVES), &[], target).unwrap_err();
        assert_eq!(errors[0].code, Code::NoSuchItem);
    }

    #[test]
    fn a_program_with_errors_gives_the_errors_at_or_before_the_line() {
        let text = "proc f() {\n    let a: @i32 = true;\n}\n\nproc g() {\n    let b: @i32 = true;\n}\n\nproc main() {\n}\n";
        let target = |line| Target::Line { line, column: None };
        let early = inspect(source(text), &[], target(2)).unwrap_err();
        assert_eq!(early.len(), 1);
        assert_eq!(early[0].location.position.line, 2);
        let late = inspect(source(text), &[], target(6)).unwrap_err();
        assert_eq!(late.len(), 2);
        let none = inspect(source(text), &[], Target::Name("f")).unwrap_err();
        assert_eq!(none.len(), 2);
        // recording changes no error
        assert_eq!(none, query::check_sources(source(text), &[]));
    }

    #[test]
    fn an_enum_is_found_by_its_name_and_its_bindings_are_borrows() {
        let text = "enum Shape {\n    Circle(@i32),\n    Empty,\n}\n\nproc main() {\n    let a = Shape::Circle(1);\n    match &a {\n        Shape::Circle(r) => {\n            let n = 1;\n        }\n        Shape::Empty => { }\n    }\n}\n";
        let by_name = inspect(source(text), &[], Target::Name("Shape")).unwrap();
        let [shape] = &*by_name.enums else {
            panic!("one enum, got {:?}", by_name.enums);
        };
        assert_eq!(shape.variants.len(), 2);
        let found = line(text, 10);
        assert_eq!(named(&found, "a").held, Held::Own);
        assert_eq!(&*named(&found, "a").ty, "Shape");
        let binding = named(&found, "r");
        assert_eq!(binding.held, Held::Borrow, "`match &a` borrows the data");
        assert_eq!(&*binding.ty, "i32");
    }
}
