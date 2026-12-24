//! What the checker knows at each statement of a proc, kept for the `inspect` tool.
//!
//! Recording is off unless [`procs_with_facts`](super::procs_with_facts) asks for it, and it
//! only reads what the checker already works out: it changes no result and no error.

use std::collections::HashMap;

use super::{
    Checker, Result,
    graph::{MovedLocal, OwedLocal, Point},
    ir::Type,
    variable::Access,
};
use crate::ast::{self, Position};

/// A variable the proc declares, a parameter or a `let`.
#[derive(Debug, Clone)]
pub(crate) struct LocalFact {
    /// The checker's unique name for it, such as `v0_p`.
    pub(crate) local: Box<str>,
    /// The name as written.
    pub(crate) name: Box<str>,
    pub(crate) ty: Type,
    pub(crate) held: Held,
    /// Declared with `let mut`.
    pub(crate) reassignable: bool,
    /// Where it is declared. For a parameter this is where its type is written.
    pub(crate) declared: Position,
    pub(crate) param: bool,
    /// It is in scope at the statements `from..to`, as numbered in [`ProcFacts::statements`].
    pub(crate) from: usize,
    pub(crate) to: usize,
}

/// How a variable holds its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    Own,
    OwnMut,
    Borrow,
    BorrowMut,
    /// `#T`: read and passed by its name, never written.
    Frozen,
}

impl Held {
    fn of(access: Access) -> Self {
        match access {
            Access::Owned { writable: false } => Self::Own,
            Access::Owned { writable: true } => Self::OwnMut,
            Access::Ref => Self::Borrow,
            Access::RefMut => Self::BorrowMut,
            Access::Frozen => Self::Frozen,
        }
    }
}

/// What is moved just before and just after a statement.
#[derive(Debug, Clone)]
pub(crate) struct StatementFact {
    pub(crate) position: Position,
    pub(crate) before: Vec<MovedLocal>,
    pub(crate) after: Vec<MovedLocal>,
    /// The owners still due to be freed, moved or leaked.
    pub(crate) owed_before: Vec<OwedLocal>,
    pub(crate) owed_after: Vec<OwedLocal>,
}

/// Everything recorded about one proc.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProcFacts {
    pub(crate) locals: Vec<LocalFact>,
    /// Every statement of the body, nested ones too, in the order the checker walked them.
    pub(crate) statements: Vec<StatementFact>,
    /// Where each variable was last used or moved.
    pub(crate) last_uses: HashMap<Box<str>, Position>,
}

impl ProcFacts {
    /// The statement that a position is in: the last one that starts at or before it.
    pub(crate) fn statement_at(&self, position: Position) -> Option<usize> {
        let before = |at: Position| (at.line, at.col) <= (position.line, position.col);
        self.statements
            .iter()
            .rposition(|statement| before(statement.position))
    }

    /// The variables in scope at statement `at`, or the parameters if there is none yet.
    pub(crate) fn in_scope(&self, at: Option<usize>) -> impl Iterator<Item = &LocalFact> {
        self.locals.iter().filter(move |local| match at {
            Some(at) => local.from <= at && at < local.to,
            None => local.param,
        })
    }
}

/// What is being recorded while a proc is checked.
///
/// Invariants, after every call: the indices that `scopes` holds are indices of `locals`, and
/// each local is in at most one open scope.
#[derive(Default)]
pub(super) struct Recorder {
    locals: Vec<LocalFact>,
    /// The statements so far, and the points just before and after each.
    statements: Vec<(Position, Point, Option<Point>)>,
    /// The index in `locals` of what each open scope declared.
    scopes: Vec<Vec<usize>>,
}

impl Recorder {
    pub(super) fn open_scope(&mut self) {
        self.scopes.push(Vec::new());
        self.check_invariants();
    }

    pub(super) fn close_scope(&mut self) {
        let end = self.statements.len();
        for index in self.scopes.pop().unwrap_or_default() {
            self.locals[index].to = end;
        }
        self.check_invariants();
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        let mut seen = vec![false; self.locals.len()];
        for index in self.scopes.iter().flatten().copied() {
            assert!(
                index < seen.len(),
                "an open scope only holds declared locals"
            );
            assert!(!seen[index], "a local is in one scope");
            seen[index] = true;
        }
    }
}

impl Checker<'_> {
    pub(super) fn open_facts_scope(&mut self) {
        if let Some(facts) = &mut self.facts {
            facts.open_scope();
        }
    }

    pub(super) fn close_facts_scope(&mut self) {
        if let Some(facts) = &mut self.facts {
            facts.close_scope();
        }
    }

    /// A block's statements, each recorded when recording is on.
    pub(super) fn recorded_stmt(&mut self, stmt: &ast::Stmt) -> Result<super::ir::Stmt> {
        if self.facts.is_none() {
            return self.stmt(stmt);
        }
        let point = self.graph.point();
        let index = self.facts.as_mut().map_or(0, |facts| {
            facts.statements.push((stmt.position, point, None));
            facts.statements.len() - 1
        });
        let checked = self.stmt(stmt);
        let point = self.graph.point();
        if let Some(facts) = &mut self.facts {
            facts.statements[index].2 = Some(point);
        }
        checked
    }

    /// A variable was declared.
    pub(super) fn record_local(
        &mut self,
        local: &str,
        name: &str,
        ty: Type,
        access: Access,
        reassignable: bool,
    ) {
        let Some(facts) = &mut self.facts else {
            return;
        };
        let declared = facts
            .statements
            .last()
            .map_or(Position { line: 0, col: 0 }, |statement| statement.0);
        // a parameter is declared before any statement
        let param = facts.statements.is_empty();
        let from = facts.statements.len().saturating_sub(1);
        facts.locals.push(LocalFact {
            local: local.into(),
            name: name.into(),
            ty,
            held: Held::of(access),
            reassignable,
            declared,
            param,
            from,
            to: usize::MAX,
        });
        let index = facts.locals.len() - 1;
        if let Some(scope) = facts.scopes.last_mut() {
            scope.push(index);
        }
        facts.check_invariants();
    }

    /// Says where the parameters' types are written.
    pub(super) fn record_params(&mut self, proc: &ast::Proc) {
        if let Some(facts) = &mut self.facts {
            for (local, param) in facts.locals.iter_mut().zip(&proc.params) {
                local.declared = param.ty.position;
            }
        }
    }

    /// What was recorded, once the body is walked. Empty if recording is off.
    pub(super) fn take_facts(&mut self) -> ProcFacts {
        let Some(facts) = self.facts.take() else {
            return ProcFacts::default();
        };
        let points: Vec<Point> = facts
            .statements
            .iter()
            .flat_map(|(_, before, after)| [*before, after.unwrap_or(*before)])
            .collect();
        let moved = self.graph.flow_at(&points);
        let mut moved = moved.into_iter();
        let statements = facts
            .statements
            .iter()
            .map(|(position, _, _)| {
                let before = moved.next().unwrap_or_default();
                let after = moved.next().unwrap_or_default();
                StatementFact {
                    position: *position,
                    before: before.moved,
                    after: after.moved,
                    owed_before: before.owed,
                    owed_after: after.owed,
                }
            })
            .collect::<Vec<_>>();
        let total = statements.len();
        let mut locals = facts.locals;
        for local in &mut locals {
            local.to = local.to.min(total);
        }
        ProcFacts {
            locals,
            statements,
            last_uses: self.graph.last_uses(),
        }
    }
}
