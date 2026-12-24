mod call;
mod declare;
mod error;
mod expr;
mod flow;
#[cfg(test)]
mod fuzz;
pub(crate) mod ir;
mod moves;
mod place;
mod stmt;
mod variable;

use std::{collections::HashMap, result};

use declare::Signature;
pub(crate) use declare::{Declarations, declare};
pub(crate) use error::{Error, Result};
use flow::LoopFrame;
use ir::Type;
use variable::{Access, Variable};

use crate::ast::{self, Callee, Position, Visibility};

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
    let scope = ModuleScope {
        name,
        imports: &module.imports,
        declarations,
    };
    let mut procs = Vec::with_capacity(module.procs.len());
    let mut errors = Vec::new();
    for proc in &module.procs {
        match Checker::new(scope).proc(proc) {
            Ok(checked) => procs.push(checked),
            Err(error) => errors.push(error),
        }
    }
    if errors.is_empty() {
        Ok(procs.into_iter().collect())
    } else {
        Err(errors)
    }
}

/// The locals that have been moved, and where.
type Moved = HashMap<Box<str>, Position>;

/// What code in one module can call and name.
#[derive(Clone, Copy)]
struct ModuleScope<'a> {
    name: &'a str,
    imports: &'a [ast::Import],
    declarations: &'a Declarations,
}

impl<'a> ModuleScope<'a> {
    fn resolve(self, callee: &Callee, position: Position) -> Result<(ir::ProcName, &'a Signature)> {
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
        Ok((ir::ProcName { module, name }, signature))
    }
}

/// Checks one proc.
///
/// Invariants: there is always at least one scope, and every `local` name is unique
/// within the proc and starts with `v`, so shadowing in Gruv never becomes shadowing
/// in C and a local can never have the C name of a proc, which starts with `g_`.
/// `moved` only holds locals that were declared, and `loops` is empty outside a loop.
struct Checker<'a> {
    module: ModuleScope<'a>,
    scopes: Vec<HashMap<Box<str>, Variable>>,
    locals: usize,
    loops: Vec<LoopFrame>,
    /// The locals that have been moved on some path that reaches the current statement, and
    /// where each was moved. A local moved on two paths keeps one of the places.
    moved: Moved,
    returns: Option<Type>,
}

impl<'a> Checker<'a> {
    fn new(module: ModuleScope<'a>) -> Self {
        Self {
            module,
            scopes: vec![HashMap::new()],
            locals: 0,
            loops: Vec::new(),
            moved: HashMap::new(),
            returns: None,
        }
    }

    fn proc(mut self, proc: &ast::Proc) -> Result<ir::Proc> {
        let signature = self
            .module
            .declarations
            .proc_signature(self.module.name, &proc.name)
            .expect("the declarations hold every proc of the module");
        self.returns = signature.returns;
        let mut params = Vec::with_capacity(proc.params.len());
        for (param, declared) in proc.params.iter().zip(signature.params.iter()) {
            if self.scope_mut().contains_key(&param.name) {
                return Err(Error::DuplicateParam(param.ty.position, param.name.clone()));
            }
            let local = self.declare(&param.name, declared.ty, Access::of(declared.mode), false);
            params.push(ir::Param {
                local,
                ty: declared.ty,
                mode: declared.mode,
            });
        }
        let statements = match &proc.body {
            ast::ProcBody::Gruv(statements) => statements,
            ast::ProcBody::Raw(text) => return self.raw_proc(proc, params, text),
        };
        let body = self.block(statements)?;
        assert!(
            self.loops.is_empty(),
            "every loop frame is popped when its loop ends"
        );
        if self.returns.is_some() && !flow::always_returns(&body) {
            return Err(Error::MissingReturn(proc.position, proc.name.clone()));
        }
        let checked = ir::Proc {
            visibility: proc.visibility,
            name: proc.name.clone(),
            params: params.into_iter().collect(),
            returns: self.returns,
            body: ir::Body::Gruv(body),
            lines: lines_of(proc),
        };
        Ok(checked)
    }

    /// A `raw proc`: its C text is kept as written, and its parameters keep their names.
    fn raw_proc(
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
            params: params.into_iter().collect(),
            returns: self.returns,
            body: ir::Body::Raw(text.clone()),
            lines: lines_of(proc),
        })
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
            self.moved.keys().all(|local| self.is_declared(local)),
            "only a declared local can be moved"
        );
    }

    /// Whether `local` is a name that [`Self::fresh_local`] has handed out.
    fn is_declared(&self, local: &str) -> bool {
        let number = local
            .strip_prefix('v')
            .and_then(|rest| rest.split_once('_'));
        number
            .and_then(|(number, _)| number.parse::<usize>().ok())
            .is_some_and(|number| number < self.locals)
    }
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
             raw proc take(p: @Point) {{ }}
             proc main() {{ let p = Point {{ x: 1 }}; {body} }}"
        );
        let tokens = lexer::lex(&source).unwrap();
        let module = parser::parse(&tokens).unwrap();
        let declarations = declare(&[("main", &module)]).unwrap();
        procs("main", &module, &declarations).is_ok()
    }

    #[test]
    fn a_raw_proc_is_not_checked_inside() {
        assert!(
            checks("take(@p);"),
            "the call is checked like any other, and the C text is kept as written"
        );
    }

    #[test]
    fn a_raw_proc_moves_what_it_takes() {
        assert!(
            !checks("take(@p); take(@p);"),
            "`@p` gave `p` away to the first call"
        );
    }
}
