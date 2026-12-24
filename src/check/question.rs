//! `?`: passing a failure up, or handling it in a block, and `out`, which ends the block.
//!
//! A `?` is one more exit from the proc, like a `return` on the path where the value is a
//! failure. Everything that is still owned there has to be freed, moved or leaked, and the
//! deferred actions run, as they do for a `return`. The path where the value is a success goes
//! on with the data of that variant, which the expression gives.

use std::collections::HashMap;

use super::{
    Checker, Error, Result,
    declare::PRELUDE_MODULE,
    graph::BlockId,
    ir::{self, EnumId, Type},
    variable::Access,
};
use crate::ast::{self, ExprKind, Position};

/// A handler block that is being checked, which an `out` inside it ends.
pub(super) struct OutFrame {
    /// The index of the scope the block's binding is in: what `out` leaves.
    depth: usize,
    /// The type of the value `out` gives.
    ty: Type,
    /// The variable the value goes to.
    result: Box<str>,
    /// Where each `out` of the block ends, which is where the paths meet afterwards.
    ends: Vec<BlockId>,
    /// How many loops were open where a deferred body starts, if the block is inside one.
    defer_loops: Option<usize>,
}

/// What `?` looks at: a `Maybe` or a `Result`.
struct Shape {
    id: EnumId,
    /// The variant that holds the value, and the type of it.
    success: usize,
    success_ty: Type,
    /// The variant that is a failure, and what it holds if it holds something.
    failure: usize,
    failure_ty: Option<Type>,
}

/// The names of the variants of `Maybe` and `Result`: the success and the failure.
const MAYBE: (&str, &str) = ("Some", "None");
const RESULT: (&str, &str) = ("Ok", "Err");

impl Checker<'_> {
    /// `value?`, `value? { .. }` and `value? (rest) { .. }`. `moved` is `Some(mutable)` when
    /// the expression is written `@value?`, which gives the value away.
    pub(super) fn try_expr(
        &mut self,
        node: &ast::Try,
        moved: Option<bool>,
        expected: Option<Type>,
        position: Position,
    ) -> Result<ir::Expr> {
        if self.defer_loops.is_some() {
            return Err(Error::DeferJump(position, "?"));
        }
        if node.handler.is_some() && self.loop_header {
            return Err(Error::HandlerInHeader(position));
        }
        let value = match moved {
            Some(mutable) => {
                let inner = Box::new(node.value.clone());
                let kind = ExprKind::Move { inner, mutable };
                let written = ast::Expr {
                    kind,
                    position: node.value.position,
                };
                self.expr(&written, None)?
            }
            None => self.expr(&node.value, None)?,
        };
        let shape = self.try_shape(&value, position)?;
        let local = self.fresh_local("try");
        let split = self.graph.current();
        self.graph.branch(split);
        let (exit, outs) = match &node.handler {
            None => (self.pass_up(&shape, &local, position)?, Vec::new()),
            Some(handler) => self.handle(handler, &shape, position)?,
        };
        let failure_end = self.graph.current();
        self.graph.branch(split);
        let mut ends = vec![failure_end];
        ends.extend(outs);
        ends.push(self.graph.current());
        self.graph.join(&ends);
        self.expect(shape.success_ty, expected, position)?;
        let ty = Some(shape.success_ty);
        let kind = ir::ExprKind::Try(Box::new(ir::Try {
            value,
            local,
            enum_id: shape.id,
            failure: shape.failure,
            success: shape.success,
            exit,
        }));
        Ok(ir::Expr { kind, ty, position })
    }

    /// Works out which `Maybe` or `Result` the value is.
    fn try_shape(&self, value: &ir::Expr, position: Position) -> Result<Shape> {
        let ty = value
            .ty
            .expect("`expr` only returns expressions that have a value");
        let Type::Enum(id) = ty else {
            return Err(Error::TryOperand(
                position,
                format!("`{}`", self.name_of(ty)),
            ));
        };
        let definition = self.module.declarations.enum_def(id);
        let names = match (&*definition.module, &*definition.name) {
            (PRELUDE_MODULE, "Maybe") => MAYBE,
            (PRELUDE_MODULE, "Result") => RESULT,
            _ => {
                let text = format!("`{}`, an enum of its own", self.name_of(ty));
                return Err(Error::TryOperand(position, text));
            }
        };
        let (success, held) = definition
            .variant(names.0)
            .expect("`Maybe` and `Result` have their variants");
        let (failure, lost) = definition
            .variant(names.1)
            .expect("`Maybe` and `Result` have their variants");
        Ok(Shape {
            id,
            success,
            success_ty: held.data[0],
            failure,
            failure_ty: lost.data.first().copied(),
        })
    }

    /// The failure leaves the proc: `None` for `None`, `Err(e)` for `Err(e)`. The proc has to
    /// return the same kind of value, with the same error. Nothing is converted.
    fn pass_up(&mut self, shape: &Shape, local: &str, position: Position) -> Result<ir::Exit> {
        let declarations = self.module.declarations;
        let found = declarations.enum_def(shape.id);
        let Some(Type::Enum(returned)) = self.returns else {
            let what = "this proc does not return a `Maybe` or a `Result`".to_owned();
            return Err(Error::TryReturn(position, what));
        };
        let wanted = declarations.enum_def(returned);
        if (&*wanted.module, &*wanted.name) != (&*found.module, &*found.name) {
            let what = format!(
                "it returns `{}`, and this is a `{}`: they are not converted",
                self.name_of(Type::Enum(returned)),
                self.name_of(Type::Enum(shape.id)),
            );
            return Err(Error::TryReturn(position, what));
        }
        let name = &found.variants[shape.failure].name;
        let (index, variant) = wanted
            .variant(name)
            .expect("the same enum has the same variants");
        if variant.data.first().copied() != shape.failure_ty {
            let here = shape
                .failure_ty
                .map_or_else(String::new, |ty| self.name_of(ty));
            let what = format!(
                "the error is `{here}` here and `{}` in the proc's return type: errors are not converted",
                self.name_of(variant.data[0]),
            );
            return Err(Error::TryReturn(position, what));
        }
        let giving = Self::failure_value(shape, local, returned, index, position);
        let (mut stmts, last, kept) = if self.defers.is_empty() {
            (Vec::new(), ir::Stmt::Return(Some(giving)), None)
        } else {
            let (kept, returned) = self.keep_returned(giving);
            let last = ir::Stmt::Return(Some(Self::read_returned(&returned, position)));
            (vec![kept], last, Some(returned))
        };
        stmts.extend(self.return_defers(kept.as_ref())?);
        stmts.push(last);
        self.exit_scopes(0, position, "is still owned when `?` returns");
        self.graph.jump();
        Ok(ir::Exit::Return(stmts.into_iter().collect()))
    }

    /// The value `?` returns on failure: the failure variant of the proc's return type, holding
    /// what the failure held.
    fn failure_value(
        shape: &Shape,
        local: &str,
        returned: EnumId,
        index: usize,
        position: Position,
    ) -> ir::Expr {
        let data: Vec<ir::Expr> = shape
            .failure_ty
            .map(|ty| ir::Expr {
                kind: ir::ExprKind::Payload {
                    local: local.into(),
                    enum_id: shape.id,
                    variant: shape.failure,
                    index: 0,
                },
                ty: Some(ty),
                position,
            })
            .into_iter()
            .collect();
        ir::Expr {
            kind: ir::ExprKind::Variant(returned, index, data.into_iter().collect()),
            ty: Some(Type::Enum(returned)),
            position,
        }
    }

    /// The handler block, with the failure bound to its name if it has one. Returns what the
    /// `?` does and where each `out` of the block ends.
    fn handle(
        &mut self,
        handler: &ast::Handler,
        shape: &Shape,
        position: Position,
    ) -> Result<(ir::Exit, Vec<BlockId>)> {
        self.scopes.push(HashMap::new());
        self.open_facts_scope();
        let outcome = self.handler_in_scope(handler, shape, position);
        self.close_facts_scope();
        self.scopes.pop();
        self.check_invariants();
        outcome
    }

    fn handler_in_scope(
        &mut self,
        handler: &ast::Handler,
        shape: &Shape,
        position: Position,
    ) -> Result<(ir::Exit, Vec<BlockId>)> {
        let discarded_owes = shape
            .failure_ty
            .is_some_and(|ty| self.module.declarations.owes(ty));
        let rest = match (&handler.rest, shape.failure_ty) {
            (Some(binding), None) => {
                return Err(Error::NoRest(binding.position, binding.name.clone()));
            }
            (Some(binding), Some(ty)) if &*binding.name != "_" => {
                let access = Access::Owned { writable: false };
                let local = self.declare(&binding.name, ty, access, false, binding.position);
                Some(ir::Bound {
                    local,
                    ty,
                    index: 0,
                    pointer: false,
                })
            }
            _ if discarded_owes => {
                let what = "the failure that `?` discards".to_owned();
                return Err(Error::DropsOwner(position, what.into()));
            }
            _ => None,
        };
        let result = self.fresh_local("out");
        self.outs.push(OutFrame {
            depth: self.scopes.len() - 1,
            ty: shape.success_ty,
            result: result.clone(),
            ends: Vec::new(),
            defer_loops: self.defer_loops,
        });
        let body = self.block(&handler.body);
        let frame = self.outs.pop().expect("the frame was just pushed");
        let body = body?;
        if !self.graph.is_dead() {
            return Err(Error::HandlerFallsThrough(position));
        }
        let exit = ir::Exit::Handle { result, rest, body };
        Ok((exit, frame.ends))
    }

    /// `out value;`: the value of the `?`, and the end of its handler block.
    pub(super) fn out_stmt(&mut self, value: &ast::Expr, position: Position) -> Result<ir::Stmt> {
        let Some(frame) = self.outs.last() else {
            return Err(Error::OutOutside(position));
        };
        if frame.defer_loops != self.defer_loops {
            return Err(Error::DeferJump(position, "out"));
        }
        let (ty, result, depth) = (frame.ty, frame.result.clone(), frame.depth);
        let value = self.expr(value, Some(ty))?;
        let target = ir::Place {
            local: result,
            through_pointer: false,
            fields: Box::default(),
        };
        let mut stmts = vec![ir::Stmt::Assign { target, value }];
        stmts.extend(self.defers_from(depth)?);
        self.exit_scopes(
            depth,
            position,
            "is still owned when `out` leaves the handler",
        );
        let end = self.graph.current();
        if let Some(frame) = self.outs.last_mut() {
            frame.ends.push(end);
        }
        self.graph.jump();
        stmts.push(ir::Stmt::Out);
        Ok(ir::Stmt::Block(stmts.into_iter().collect()))
    }

    /// Fails if a value built earlier in the operands could be lost: a `?` after it can
    /// return, and the value is held by nobody who would free it.
    pub(super) fn reject_in_flight(&self, operands: &[&ir::Expr]) -> Result<()> {
        let declarations = self.module.declarations;
        for (index, later) in operands.iter().enumerate().skip(1) {
            let Some(position) = first_try(later) else {
                continue;
            };
            let held = operands[..index]
                .iter()
                .any(|earlier| earlier.ty.is_some_and(|ty| declarations.owes(ty)));
            if held {
                return Err(Error::TryInFlight(position));
            }
        }
        Ok(())
    }
}

/// Where the first `?` in `expr` is, if there is one.
fn first_try(expr: &ir::Expr) -> Option<Position> {
    match &expr.kind {
        ir::ExprKind::Try(_) => Some(expr.position),
        ir::ExprKind::Struct(_, fields) => fields.iter().find_map(|(_, value)| first_try(value)),
        ir::ExprKind::Variant(_, _, values) | ir::ExprKind::Call(_, values) => {
            values.iter().find_map(first_try)
        }
        ir::ExprKind::Unary(_, operand) => first_try(operand),
        ir::ExprKind::Binary(_, left, right) => first_try(left).or_else(|| first_try(right)),
        _ => None,
    }
}
