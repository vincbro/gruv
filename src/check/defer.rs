//! `defer`: actions that run when a scope is left.
//!
//! The body of a `defer` is not checked where it is written. It is checked again at every
//! exit that runs it, in the scope it was written in, so that what it frees or moves is a
//! move on that path and nowhere else: a variable that was already given away is an error
//! in the deferred action, and one that is still owned is freed. Each exit gets its own
//! checked copy, which the emitter writes in front of the exit.

use std::{collections::HashMap, mem};

use super::{
    Checker, Error, Result,
    ir::{self, Place, Type},
    variable::{Access, Variable},
};
use crate::ast::{self, Position};

/// A `defer` that has been reached and not left yet.
#[derive(Clone)]
pub(super) struct Defer {
    body: Box<[ast::Stmt]>,
    /// `defer (&output)`.
    output: bool,
    /// The index of the scope the `defer` is written in.
    depth: usize,
    /// The variables in scope where it is written.
    scopes: Vec<HashMap<Box<str>, Variable>>,
    position: Position,
}

/// The value a `return` is about to give, kept in a variable while the deferred actions run.
pub(super) struct Returned {
    local: Box<str>,
    ty: Type,
    /// Which variant it is, when the `return` makes it right there: the deferred actions
    /// know it too, and an arm for any other variant cannot run at this exit.
    variant: Option<usize>,
}

impl Checker<'_> {
    /// A `defer` is reached: its body is kept for the exits.
    pub(super) fn defer_stmt(
        &mut self,
        output: bool,
        body: &[ast::Stmt],
        position: Position,
    ) -> Result<ir::Stmt> {
        if self.defer_loops.is_some() {
            return Err(Error::DeferNested(position));
        }
        if output && !(self.scopes.len() == 2 && self.returns.is_some()) {
            return Err(Error::DeferOutput(position));
        }
        self.defers.push(Defer {
            body: body.into(),
            output,
            depth: self.scopes.len() - 1,
            scopes: self.scopes.clone(),
            position,
        });
        Ok(ir::Stmt::Block(Box::default()))
    }

    /// The deferred actions of the scope that is ending, in reverse order, as statements to
    /// put at its end. Nothing is made where the end cannot be reached.
    pub(super) fn end_of_scope_defers(&mut self, depth: usize) -> Result<Vec<ir::Stmt>> {
        let first = self.defers.iter().position(|defer| defer.depth >= depth);
        let Some(first) = first else {
            return Ok(Vec::new());
        };
        let ended = self.defers.split_off(first);
        if self.graph.is_dead() {
            return Ok(Vec::new());
        }
        self.run(&ended, None)
    }

    /// The deferred actions that a `return` runs: all that were reached.
    pub(super) fn return_defers(&mut self, returned: Option<&Returned>) -> Result<Vec<ir::Stmt>> {
        let all = self.defers.clone();
        self.run(&all, returned)
    }

    /// The deferred actions that a `break` or `continue` runs: the ones written inside the loop.
    pub(super) fn loop_defers(&mut self) -> Result<Vec<ir::Stmt>> {
        let first = self.loop_scopes.last().copied().unwrap_or(0);
        self.defers_from(first)
    }

    /// The deferred actions written in the scopes from `first` on, which an exit that leaves
    /// those scopes runs.
    pub(super) fn defers_from(&mut self, first: usize) -> Result<Vec<ir::Stmt>> {
        let inside: Vec<Defer> = self
            .defers
            .iter()
            .filter(|defer| defer.depth >= first)
            .cloned()
            .collect();
        self.run(&inside, None)
    }

    /// Keeps the value a `return` gives in a variable, so the deferred actions run after it is
    /// worked out and before the proc returns.
    pub(super) fn keep_returned(&mut self, value: ir::Expr) -> (ir::Stmt, Returned) {
        let ty = value
            .ty
            .expect("`expr` only returns expressions that have a value");
        let variant = match value.kind {
            ir::ExprKind::Variant(_, index, _) => Some(index),
            _ => None,
        };
        let local = self.fresh_local("returned");
        let kept = ir::Stmt::Let {
            local: local.clone(),
            ty,
            pointer: false,
            value,
        };
        (kept, Returned { local, ty, variant })
    }

    /// Reads the value that `keep_returned` kept.
    pub(super) fn read_returned(returned: &Returned, position: Position) -> ir::Expr {
        ir::Expr {
            kind: ir::ExprKind::Place(Place {
                local: returned.local.clone(),
                through_pointer: false,
                fields: Box::default(),
            }),
            ty: Some(returned.ty),
            position,
        }
    }

    /// Checks each deferred body again, last one first, where an exit runs it.
    fn run(&mut self, defers: &[Defer], returned: Option<&Returned>) -> Result<Vec<ir::Stmt>> {
        let mut stmts = Vec::with_capacity(defers.len());
        // what is deferred inside a deferred body is not run by this exit
        let outer = mem::take(&mut self.defers);
        for defer in defers.iter().rev() {
            if defer.output && returned.is_none() {
                continue;
            }
            match self.replay(defer, returned) {
                Ok(done) => stmts.push(done),
                Err(error) => {
                    self.defers = outer;
                    return Err(error);
                }
            }
        }
        self.defers = outer;
        Ok(stmts)
    }

    fn replay(&mut self, defer: &Defer, returned: Option<&Returned>) -> Result<ir::Stmt> {
        let scopes = mem::replace(&mut self.scopes, defer.scopes.clone());
        let facts = self.facts.take();
        let loop_scopes = mem::take(&mut self.loop_scopes);
        let defer_loops = self.defer_loops.replace(self.graph.open_loops());
        let known_output = self.known_output.take();
        self.scopes.push(HashMap::new());
        let result = self.deferred_body(defer, returned);
        self.known_output = known_output;
        self.scopes = scopes;
        self.facts = facts;
        self.loop_scopes = loop_scopes;
        self.defer_loops = defer_loops;
        result
    }

    fn deferred_body(&mut self, defer: &Defer, returned: Option<&Returned>) -> Result<ir::Stmt> {
        let mut stmts = Vec::new();
        if let (true, Some(returned)) = (defer.output, returned) {
            let local = self.declare("output", returned.ty, Access::Ref, false, defer.position);
            if let Some(variant) = returned.variant {
                self.known_output = Some((local.clone(), variant));
            }
            let place = Place {
                local: returned.local.clone(),
                through_pointer: false,
                fields: Box::default(),
            };
            stmts.push(ir::Stmt::Let {
                local,
                ty: returned.ty,
                pointer: true,
                value: ir::Expr {
                    kind: ir::ExprKind::Borrow(place),
                    ty: Some(returned.ty),
                    position: defer.position,
                },
            });
        }
        stmts.push(ir::Stmt::Block(self.block(&defer.body)?));
        Ok(ir::Stmt::Block(stmts.into_iter().collect()))
    }
}
