mod call;
mod declare;
mod defer;
mod error;
mod expr;
mod facts;
mod flow;
#[cfg(test)]
mod fuzz;
mod graph;
pub(crate) mod ir;
mod matching;
mod moves;
mod place;
mod question;
mod stmt;
mod variable;

use std::{collections::HashMap, rc::Rc, result};

pub(crate) use declare::{Declarations, declare};
use declare::{InstanceKey, Scope, Signature};
pub(crate) use error::{Error, Result};
pub(crate) use facts::{Held, LocalFact, ProcFacts, StatementFact};
use graph::Graph;
pub(crate) use graph::{Disposal, MovedLocal, OwedLocal};
use ir::Type;
use variable::{Access, Variable};

use crate::ast::{self, Callee, Kind, Position, Visibility};

/// Checks the bodies of the module called `name`. Every proc is checked, so the errors are
/// those of all of them, in the order of the procs, and at most one for each proc.
///
/// # Panics
///
/// Panics if `declarations` does not hold `name` or one of the modules it imports.
pub(crate) fn procs(
    name: &str,
    module: &ast::Module,
    declarations: &Declarations,
) -> result::Result<Box<[ir::Proc]>, Vec<Error>> {
    check_procs(name, module, declarations, false).0
}

/// The checked procs, or the errors, and what the checker knew in each proc.
type Checked = (result::Result<Box<[ir::Proc]>, Vec<Error>>, Vec<ProcFacts>);

/// Checks the bodies as [`procs`] does, and also returns what the checker knew at each
/// statement of each proc, in the order of the procs. The facts are empty for a proc that has
/// an error.
pub(crate) fn procs_with_facts(
    name: &str,
    module: &ast::Module,
    declarations: &Declarations,
) -> Checked {
    check_procs(name, module, declarations, true)
}

fn check_procs(
    name: &str,
    module: &ast::Module,
    declarations: &Declarations,
    record: bool,
) -> Checked {
    let scope = ModuleScope {
        name,
        imports: &module.imports,
        declarations,
    };
    let mut procs = Vec::with_capacity(module.procs.len());
    let mut errors = Vec::new();
    let mut facts = Vec::new();
    for proc in &module.procs {
        let mut checker = Checker::new(scope);
        if record {
            checker.facts = Some(facts::Recorder::default());
        }
        match checker.proc(proc, None) {
            Ok(done) => procs.push(done),
            Err(error) => errors.push(error),
        }
        if record {
            facts.push(checker.take_facts());
        }
    }
    let checked = if errors.is_empty() {
        Ok(procs.into_iter().collect())
    } else {
        Err(errors)
    };
    (checked, facts)
}

/// Checks the bodies of the instances of generic procs that were asked for while the files
/// were checked, and of the ones they ask for in turn. Each comes with the file it is in.
///
/// An instance is checked again from the generic proc as it is written, with its type
/// parameters standing for the arguments. The generic proc was checked on its own before, so
/// an error here means the two disagree.
pub(crate) fn instances(declarations: &Declarations) -> Instances {
    let mut checked = Vec::new();
    let mut errors = Vec::new();
    loop {
        let pending = declarations.take_pending();
        if pending.is_empty() {
            break;
        }
        for (key, signature) in pending {
            let template = declarations
                .proc_template(&key.module, &key.name)
                .expect("an instance is made of a generic proc, which has a template");
            let scope = ModuleScope {
                name: &template.module,
                imports: &template.imports,
                declarations,
            };
            let mut instance = Checker::new(scope);
            match instance.proc(&template.item, Some((&key, signature))) {
                Ok(done) => checked.push((key.module.clone(), done)),
                Err(error) => errors.push((key.module.clone(), error)),
            }
        }
    }
    if errors.is_empty() {
        Ok(checked)
    } else {
        Err(errors)
    }
}

/// The checked instances of generic procs, each with its file, or the errors in them.
type Instances = result::Result<Vec<(Box<str>, ir::Proc)>, Vec<(Box<str>, Error)>>;

/// What code in one module can call and name.
#[derive(Clone, Copy)]
struct ModuleScope<'a> {
    name: &'a str,
    imports: &'a [ast::Import],
    declarations: &'a Declarations,
}

impl<'a> ModuleScope<'a> {
    /// What names mean here, with the type parameters of the proc being checked.
    fn scope(self, generics: &'a [(Box<str>, Type)]) -> Scope<'a> {
        Scope {
            module: self.name,
            imports: self.imports,
            generics,
        }
    }

    fn resolve(self, callee: &Callee, position: Position) -> Result<(ir::ProcName, Rc<Signature>)> {
        let module = callee.module.as_deref().unwrap_or(self.name);
        let imported = self.imports.iter().any(|import| &*import.name == module);
        if module != self.name && !imported {
            return Err(Error::NotImported(position, module.into()));
        }
        let signature = self
            .declarations
            .proc_signature(module, &callee.name)
            .ok_or_else(|| Error::UnknownProc(position, callee.name.clone()))?;
        let (module, name): (Box<str>, _) = (module.into(), callee.name.clone());
        if signature.visibility == Visibility::Private && &*module != self.name {
            return Err(Error::Private {
                position,
                module,
                name,
            });
        }
        let target = ir::ProcName {
            module,
            name,
            args: Box::default(),
        };
        Ok((target, signature))
    }
}

/// Checks one proc.
///
/// Invariants: there is always at least one scope, and every `local` name is unique
/// within the proc and starts with `v`, so shadowing in Gruv never becomes shadowing
/// in C and a local can never have the C name of a proc, which starts with `g_`.
/// `graph` only holds moves of locals that were declared, and has no open loop outside a loop.
struct Checker<'a> {
    module: ModuleScope<'a>,
    scopes: Vec<HashMap<Box<str>, Variable>>,
    locals: usize,
    /// What happens to each variable, and where the paths split and meet. The moves are
    /// worked out from it once the body is walked.
    graph: Graph,
    returns: Option<Type>,
    /// The type parameters of the proc being checked, each with what it stands for: a
    /// placeholder when the proc is checked as it is written, or an argument in an instance.
    generics: Vec<(Box<str>, Type)>,
    /// What the proc being checked is, which decides what it can call.
    kind: Kind,
    /// The variables that a `match` or `is` we are inside borrows: they cannot be moved or
    /// written to until it ends.
    locked: Vec<Box<str>>,
    /// How many scopes were open when each loop that is being walked started: what a `break`
    /// or `continue` leaves are the scopes from there on.
    loop_scopes: Vec<usize>,
    /// The `defer`s that have been reached and whose scope has not ended.
    defers: Vec<defer::Defer>,
    /// How many loops were open where the deferred body being checked starts, or `None` outside
    /// one: a `break` or `continue` that leaves it, and any `return`, are errors.
    defer_loops: Option<usize>,
    /// While a deferred body that looks at `output` is checked: the variable that holds it, and
    /// the variant it is known to be at this exit.
    known_output: Option<(Box<str>, usize)>,
    /// The handler blocks of `?` that are being checked, innermost last: what `out` ends.
    outs: Vec<question::OutFrame>,
    /// Whether the condition or the step of a `while` is being checked, which a handler block
    /// cannot be in.
    loop_header: bool,
    /// What is recorded for the `inspect` tool, if it asked.
    facts: Option<facts::Recorder>,
}

impl<'a> Checker<'a> {
    fn new(module: ModuleScope<'a>) -> Self {
        Self {
            module,
            scopes: vec![HashMap::new()],
            locals: 0,
            graph: Graph::new(),
            returns: None,
            generics: Vec::new(),
            kind: Kind::Proc,
            locked: Vec::new(),
            loop_scopes: Vec::new(),
            defers: Vec::new(),
            defer_loops: None,
            known_output: None,
            outs: Vec::new(),
            loop_header: false,
            facts: None,
        }
    }

    /// The type parameters of the proc, what they stand for here.
    fn scope(&self) -> Scope<'_> {
        self.module.scope(&self.generics)
    }

    /// Checks `proc`, as it is written or as the instance `instance` of it, which comes with
    /// its signature.
    fn proc(
        &mut self,
        proc: &ast::Proc,
        instance: Option<(&InstanceKey, Rc<Signature>)>,
    ) -> Result<ir::Proc> {
        let (signature, args): (Rc<Signature>, Box<[Type]>) =
            if let Some((key, signature)) = instance {
                (signature, key.args.clone())
            } else {
                let signature = self
                    .module
                    .declarations
                    .proc_signature(self.module.name, &proc.name)
                    .expect("the declarations hold every proc of the module");
                (signature, Box::default())
            };
        let types = if args.is_empty() {
            &signature.placeholders
        } else {
            &args
        };
        self.generics = proc
            .generics
            .iter()
            .zip(types.iter())
            .map(|(generic, ty)| (generic.name.clone(), *ty))
            .collect();
        self.returns = signature.returns;
        self.kind = proc.kind;
        let mut params = Vec::with_capacity(proc.params.len());
        for (param, declared) in proc.params.iter().zip(signature.params.iter()) {
            if self.scope_mut().contains_key(&param.name) {
                return Err(Error::DuplicateParam(param.ty.position, param.name.clone()));
            }
            let local = self.declare(
                &param.name,
                declared.ty,
                Access::of(declared.mode),
                false,
                param.ty.position,
            );
            if declared.forward {
                self.forward(&param.name);
            }
            params.push(ir::Param {
                local,
                ty: declared.ty,
                mode: declared.mode,
            });
        }
        self.record_params(proc);
        let statements = match &proc.body {
            ast::ProcBody::Gruv(statements) => statements,
            ast::ProcBody::Raw(text) => return self.raw_function(proc, params, text),
        };
        let body = match self.block(statements) {
            Ok(body) => body,
            Err(error) => return Err(self.earliest(error)),
        };
        assert!(
            !self.graph.in_loop(),
            "every loop is ended when its walk ends"
        );
        self.exit_scopes(0, proc.position, "is still owned when the proc ends");
        if let Some((_, error)) = self.graph.analyze() {
            return Err(error);
        }
        if self.returns.is_some() && !flow::always_returns(&body) {
            return Err(Error::MissingReturn(proc.position, proc.name.clone()));
        }
        let checked = ir::Proc {
            visibility: proc.visibility,
            name: proc.name.clone(),
            generics: generic_names(proc, &args),
            args,
            params: params.into_iter().collect(),
            returns: self.returns,
            body: ir::Body::Gruv(body),
            lines: lines_of(proc),
        };
        Ok(checked)
    }

    /// A raw function: its C text is kept as written, and its parameters keep their names.
    fn raw_function(
        &self,
        proc: &ast::Proc,
        mut params: Vec<ir::Param>,
        text: &ast::RawText,
    ) -> Result<ir::Proc> {
        for (param, written) in params.iter_mut().zip(&proc.params) {
            if ir::is_c_keyword(&written.name) {
                let position = written.ty.position;
                return Err(Error::CKeywordParam(position, written.name.clone()));
            }
            param.local = written.name.clone();
        }
        Ok(ir::Proc {
            visibility: proc.visibility,
            name: proc.name.clone(),
            generics: Box::default(),
            args: Box::default(),
            params: params.into_iter().collect(),
            returns: self.returns,
            body: ir::Body::Raw(text.clone()),
            lines: lines_of(proc),
        })
    }

    /// The error of a failed walk, unless the moves before where it failed hold an earlier one,
    /// which is what the checker met first when it still tracked moves as it went.
    fn earliest(&self, walk: Error) -> Error {
        match self.graph.analyze() {
            Some((number, error)) if number <= self.graph.events() => error,
            _ => walk,
        }
    }

    fn name_of(&self, ty: Type) -> String {
        self.module.declarations.name_of(ty)
    }

    fn expect(&self, found: Type, expected: Option<Type>, position: Position) -> Result<Type> {
        match expected {
            Some(expected) if expected != found => Err(Error::Mismatch {
                position,
                expected: self.name_of(expected),
                found: self.name_of(found),
            }),
            _ => Ok(found),
        }
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            !self.scopes.is_empty(),
            "a proc's outermost scope is never popped"
        );
        assert!(
            self.graph
                .moved_locals()
                .iter()
                .all(|local| self.is_declared(local)),
            "only a declared local can be moved"
        );
        self.graph.check_invariants();
    }

    /// Whether `local` is a name that [`Self::fresh_local`] has handed out.
    fn is_declared(&self, local: &str) -> bool {
        variable::number(local).is_some_and(|number| number < self.locals)
    }
}

/// The type parameters of a generic proc that is checked as it is written: an instance has
/// none left, it has arguments.
fn generic_names(proc: &ast::Proc, args: &[Type]) -> Box<[Box<str>]> {
    if !args.is_empty() {
        return Box::default();
    }
    proc.generics
        .iter()
        .map(|generic| generic.name.clone())
        .collect()
}

/// The lines that a proc is written on.
fn lines_of(proc: &ast::Proc) -> ir::Lines {
    ir::Lines {
        first: proc.position.line,
        last: proc.end_line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer, parser};

    /// Whether `main` checks, with a `Point`, and a `proc eat` that takes one, in scope.
    fn checks(body: &str) -> bool {
        let source = format!(
            "struct Point {{ x: @i32 }}
             proc eat(p: @Point) {{ }}
             raw take(p: @Point) {{ }}
             proc main() {{ let p = Point {{ x: 1 }}; {body} }}"
        );
        let tokens = lexer::lex(&source).unwrap();
        let module = parser::parse(&tokens).unwrap();
        let declarations = declare(&[("main", &module)]).unwrap();
        procs("main", &module, &declarations).is_ok()
    }

    #[test]
    fn a_raw_function_is_not_checked_inside() {
        assert!(
            checks("take(@p);"),
            "the call is checked like any other, and the C text is kept as written"
        );
    }

    #[test]
    fn a_raw_function_moves_what_it_takes() {
        assert!(
            !checks("take(@p); take(@p);"),
            "`@p` gave `p` away to the first call"
        );
    }
}
