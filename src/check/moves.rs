use super::{
    Checker, Error, Result, ir,
    place::{self, PlaceInfo},
    variable::{self, Access},
};
use crate::ast::{self, Position};

impl Checker<'_> {
    /// Moves the value out of the variable `info` names, which is written as `written`.
    pub(super) fn take(
        &mut self,
        info: &PlaceInfo,
        written: &ast::Expr,
        position: Position,
    ) -> Result<ir::Expr> {
        if !info.fields.is_empty() {
            return Err(Error::MoveField(written.position));
        }
        self.ensure_unlocked(&info.local, position)?;
        if info.access == Access::Frozen {
            return Err(Error::FrozenUse(
                written.position,
                place::text(written).into(),
            ));
        }
        if !matches!(info.access, Access::Owned { .. }) {
            return Err(Error::MoveBorrow(
                written.position,
                place::text(written).into(),
            ));
        }
        self.graph.move_of(&info.local, position);
        self.check_invariants();
        Ok(Self::read(info, position))
    }

    /// C does not say in which order the operands of a call or an operator run, so a
    /// variable that one of them moves cannot be used by another.
    pub(super) fn reject_ambiguous_moves(
        operands: &[&ir::Expr],
        moves: &[Vec<Box<str>>],
        position: Position,
    ) -> Result<()> {
        let moved_by_each = moves
            .iter()
            .enumerate()
            .flat_map(|(index, moved)| moved.iter().map(move |local| (index, local)));
        let ambiguous = moved_by_each.into_iter().find(|(index, local)| {
            let mut others = operands.iter().enumerate();
            others.any(|(other, operand)| other != *index && uses(operand, local))
        });
        match ambiguous {
            Some((_, local)) => Err(Error::MovedAndUsed(position, variable::written_name(local))),
            None => Ok(()),
        }
    }
}

/// Whether `expr` reads or borrows the variable `local`.
fn uses(expr: &ir::Expr, local: &str) -> bool {
    match &expr.kind {
        ir::ExprKind::Integer(_)
        | ir::ExprKind::Float(_)
        | ir::ExprKind::Bool(_)
        | ir::ExprKind::Str(_) => false,
        ir::ExprKind::Place(place) | ir::ExprKind::Borrow(place) => &*place.local == local,
        ir::ExprKind::Struct(_, fields) => fields.iter().any(|(_, value)| uses(value, local)),
        ir::ExprKind::Variant(_, _, values) => values.iter().any(|value| uses(value, local)),
        ir::ExprKind::Call(_, args) => args.iter().any(|arg| uses(arg, local)),
        ir::ExprKind::Unary(_, operand) => uses(operand, local),
        ir::ExprKind::Binary(_, left, right) => uses(left, local) || uses(right, local),
    }
}
