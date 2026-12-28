use std::collections::HashMap;

use super::{
    Checker, Error, Result,
    call::MethodCall,
    expr,
    ir::{self, CType, Place, Type},
    place,
    variable::Access,
};
use crate::ast::{self, BinaryOp, ExprKind, Position, StmtKind};

/// What a `let` allows to be done with what it declares.
#[derive(Clone, Copy)]
struct Binding {
    /// `let mut x`: `x` can be assigned a new value.
    reassignable: bool,
    /// `let x = mut value`: the value can be written to.
    writable: bool,
}

impl Checker<'_> {
    pub(super) fn block(&mut self, stmts: &[ast::Stmt]) -> Result<Box<[ir::Stmt]>> {
        self.scopes.push(HashMap::new());
        self.open_facts_scope();
        let checked = self.block_stmts(stmts);
        self.close_facts_scope();
        self.scopes.pop();
        self.check_invariants();
        checked
    }

    /// The statements of a block, then what its end does: the deferred actions, and the owners
    /// that go out of scope.
    fn block_stmts(&mut self, stmts: &[ast::Stmt]) -> Result<Box<[ir::Stmt]>> {
        let depth = self.scopes.len() - 1;
        let mut checked = stmts
            .iter()
            .map(|stmt| self.recorded_stmt(stmt))
            .collect::<Result<Vec<_>>>()?;
        let ending = self.end_of_scope_defers(depth)?;
        if !ending.is_empty() {
            checked.push(ir::Stmt::Block(ending.into_iter().collect()));
        }
        if let Some(last) = stmts.last() {
            self.exit_scopes(depth, last.position, "goes out of scope");
        }
        Ok(checked.into_iter().collect())
    }

    pub(super) fn stmt(&mut self, stmt: &ast::Stmt) -> Result<ir::Stmt> {
        let position = stmt.position;
        Ok(match &stmt.kind {
            StmtKind::Let {
                name,
                mutable,
                writable,
                annotation,
                value,
            } => {
                let binding = Binding {
                    reassignable: *mutable,
                    writable: *writable,
                };
                self.let_stmt(name, binding, annotation.as_ref(), value, position)?
            }
            StmtKind::Assign { target, op, value } => self.assign(target, *op, value, position)?,
            StmtKind::Expr(expr) => self.expr_stmt(expr)?,
            StmtKind::If {
                condition,
                then,
                otherwise,
            } => self.if_stmt(condition, then, otherwise)?,
            StmtKind::IfIs {
                value,
                pattern,
                then,
                otherwise,
            } => self.if_is_stmt(value, pattern, then, otherwise)?,
            StmtKind::Match { value, arms } => self.match_stmt(value, arms, position)?,
            StmtKind::While {
                condition,
                step,
                body,
            } => self.while_stmt(condition, step.as_deref(), body, position)?,
            StmtKind::Break => self.jump_stmt(true, position)?,
            StmtKind::Continue => self.jump_stmt(false, position)?,
            StmtKind::Defer { output, body } => self.defer_stmt(*output, body, position)?,
            StmtKind::Return(value) => self.return_stmt(value.as_ref(), position)?,
            StmtKind::Out(value) => self.out_stmt(value, position)?,
        })
    }

    fn let_stmt(
        &mut self,
        name: &str,
        binding: Binding,
        annotation: Option<&ast::TypeName>,
        value: &ast::Expr,
        position: Position,
    ) -> Result<ir::Stmt> {
        if let ExprKind::Str(text) = &value.kind {
            return self.string_let(name, annotation, text, position);
        }
        let annotated = annotation
            .map(|annotation| {
                // a bare type passes here so that `resolve_written` says `E0417` for it
                if !matches!(
                    annotation.modifier,
                    ast::Modifier::Own { mutable: false }
                        | ast::Modifier::Frozen
                        | ast::Modifier::Bare
                ) {
                    return Err(Error::LocalBorrowType(annotation.position));
                }
                let declarations = self.module.declarations;
                declarations.resolve_written(self.scope(), annotation)
            })
            .transpose()?;
        // checked before the name is declared, so `let x = x + 1` reads the outer `x`
        let checked = self.expr(value, annotated)?;
        let ty = checked
            .ty
            .expect("`expr` only returns expressions that have a value");
        if self.scope_mut().contains_key(name) {
            return Err(Error::DuplicateVariable(position, name.into()));
        }
        let moved_writable = matches!(value.kind, ExprKind::Move { mutable: true, .. });
        let writable = binding.writable || moved_writable;
        let access = if matches!(ty, Type::Frozen(_)) {
            if writable {
                // nothing can write a frozen value, not even its owner
                return Err(Error::NotWritable(position, name.to_owned()));
            }
            Access::Frozen
        } else {
            Access::Owned { writable }
        };
        let local = self.declare(name, ty, access, binding.reassignable, position);
        Ok(ir::Stmt::Let {
            local,
            ty,
            pointer: false,
            value: checked,
        })
    }

    /// `let a = "text";`, or `let a: &c::char = "text";`: a borrow of a string that lives for the
    /// whole program, which is the one borrow that can be kept in a variable for now.
    fn string_let(
        &mut self,
        name: &str,
        annotation: Option<&ast::TypeName>,
        text: &str,
        position: Position,
    ) -> Result<ir::Stmt> {
        if let Some(annotation) = annotation {
            let declarations = self.module.declarations;
            let ty = declarations.resolve_type(self.scope(), annotation)?;
            let borrow = ast::Modifier::Borrow { mutable: false };
            if ty != Type::CType(CType::Char) || annotation.modifier != borrow {
                return Err(Error::StringType(position));
            }
        }
        if self.scope_mut().contains_key(name) {
            return Err(Error::DuplicateVariable(position, name.into()));
        }
        let ty = Type::CType(CType::Char);
        let local = self.declare(name, ty, Access::Ref, false, position);
        Ok(ir::Stmt::Let {
            local,
            ty,
            pointer: true,
            value: ir::Expr {
                kind: ir::ExprKind::Str(text.into()),
                ty: Some(ty),
                position,
            },
        })
    }

    fn assign(
        &mut self,
        target: &ast::Expr,
        op: Option<BinaryOp>,
        value: &ast::Expr,
        position: Position,
    ) -> Result<ir::Stmt> {
        let (place, ty, whole) = if let ExprKind::Name(name) = &target.kind {
            let variable = self.lookup(name, position)?;
            if matches!(variable.access, Access::Ref | Access::RefMut) {
                return Err(Error::AssignBorrow(position, name.clone()));
            }
            if !variable.reassignable {
                return Err(Error::NotMutable(position, name.clone()));
            }
            self.ensure_unlocked(&variable.local, position)?;
            if variable.access == Access::Frozen && op.is_some() {
                // `x += 1` would write the frozen value
                return Err(Error::NotWritable(position, name.to_string()));
            }
            if op.is_some() {
                // `x += 1` reads `x` first
                self.graph.use_of(&variable.local, name, position);
            }
            let place = Place {
                local: variable.local.clone(),
                through_pointer: false,
                fields: Box::default(),
            };
            (place, variable.ty, Some(variable.local))
        } else {
            let info = self.place(target)?;
            self.require_writable(&info, target.position)?;
            if self.module.declarations.owes(info.ty) {
                let text = place::text(target);
                return Err(Error::OverwritesOwner(position, text.into()));
            }
            (info.to_place(), info.ty, None)
        };
        let mut value = if op.is_some() {
            self.operand(value, Some(ty))?
        } else {
            self.expr(value, Some(ty))?
        };
        if let Some(op) = op {
            if !expr::operand_fits(op, ty) {
                return Err(Error::InvalidOperand {
                    position,
                    op: op.symbol(),
                    ty: self.name_of(ty),
                });
            }
            let current = ir::Expr {
                kind: ir::ExprKind::Place(place.clone()),
                ty: Some(ty),
                position,
            };
            let kind = ir::ExprKind::Binary(op, Box::new(current), Box::new(value));
            value = ir::Expr {
                kind,
                ty: Some(ty),
                position,
            };
        }
        if let (Some(local), None) = (whole, op) {
            // a new value takes the place of a moved one
            let owner = self.module.declarations.owes(ty);
            self.graph.assign(&local, position, owner);
        }
        Ok(ir::Stmt::Assign {
            target: place,
            value,
        })
    }

    /// `break` (or `continue`): the deferred actions inside the loop run, then the owners
    /// declared inside it go out of reach.
    fn jump_stmt(&mut self, is_break: bool, position: Position) -> Result<ir::Stmt> {
        let word = if is_break { "break" } else { "continue" };
        if self.defer_loops == Some(self.graph.open_loops()) {
            return Err(Error::DeferJump(position, word));
        }
        if !self.graph.in_loop() {
            return Err(Error::OutsideLoop(position));
        }
        let mut stmts = self.loop_defers()?;
        if is_break {
            self.exit_loop_scopes(position, "is still owned when the loop breaks");
            self.graph.break_loop();
            stmts.push(ir::Stmt::Break);
        } else {
            self.exit_loop_scopes(position, "is still owned when the loop continues");
            self.graph.continue_loop();
            stmts.push(ir::Stmt::Continue);
        }
        Ok(match <[ir::Stmt; 1]>::try_from(stmts) {
            Ok([only]) => only,
            Err(stmts) => ir::Stmt::Block(stmts.into_iter().collect()),
        })
    }

    /// The owners declared inside the innermost loop go out of reach.
    fn exit_loop_scopes(&mut self, position: Position, leaves: &'static str) {
        let first = self.loop_scopes.last().copied().unwrap_or(0);
        self.exit_scopes(first, position, leaves);
    }

    fn expr_stmt(&mut self, expr: &ast::Expr) -> Result<ir::Stmt> {
        let call = if is_try(expr) {
            self.expr(expr, None)?
        } else if let ExprKind::Call(callee, args) = &expr.kind {
            self.call(callee, args, None, expr.position)?
        } else if let Some(method) = MethodCall::of(expr) {
            self.method(&method, false, None)?
        } else if let Some((method, mutable)) = MethodCall::consumed(expr) {
            self.consuming_method(&method, mutable, None)?
        } else {
            return Err(Error::UnusedExpression(expr.position));
        };
        if call.ty.is_some_and(|ty| self.module.declarations.owes(ty)) {
            let what = "the result of this call".to_owned();
            return Err(Error::DropsOwner(expr.position, what.into()));
        }
        Ok(ir::Stmt::Expr(call))
    }

    fn return_stmt(&mut self, value: Option<&ast::Expr>, position: Position) -> Result<ir::Stmt> {
        if self.defer_loops.is_some() {
            return Err(Error::DeferJump(position, "return"));
        }
        let returned = match (value, self.returns) {
            (None, None) => ir::Stmt::Return(None),
            (Some(value), Some(ty)) => ir::Stmt::Return(Some(self.expr(value, Some(ty))?)),
            (Some(_), None) => return Err(Error::UnexpectedReturnValue(position)),
            (None, Some(ty)) => {
                return Err(Error::Mismatch {
                    position,
                    expected: self.name_of(ty),
                    found: "nothing".to_owned(),
                });
            }
        };
        let (mut stmts, last, kept) = match returned {
            ir::Stmt::Return(Some(value)) if !self.defers.is_empty() => {
                let (kept, returned) = self.keep_returned(value);
                let last = ir::Stmt::Return(Some(Self::read_returned(&returned, position)));
                (vec![kept], last, Some(returned))
            }
            other => (Vec::new(), other, None),
        };
        stmts.extend(self.return_defers(kept.as_ref())?);
        stmts.push(last);
        self.exit_scopes(0, position, "is still owned when the proc returns");
        self.graph.jump();
        Ok(match <[ir::Stmt; 1]>::try_from(stmts) {
            Ok([only]) => only,
            Err(stmts) => ir::Stmt::Block(stmts.into_iter().collect()),
        })
    }
}

/// Whether `expr` is `value?`, or `@value?`.
fn is_try(expr: &ast::Expr) -> bool {
    match &expr.kind {
        ExprKind::Try(_) => true,
        ExprKind::Move { inner, .. } => matches!(inner.kind, ExprKind::Try(_)),
        _ => false,
    }
}
