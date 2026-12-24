use super::{
    Checker, Disposal, Error, Result, ir,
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
        self.take_as(info, written, position, Disposal::Moved)
    }

    /// Gives up the value of the variable `info` names, by a move, a `free` or a `leak`.
    pub(super) fn take_as(
        &mut self,
        info: &PlaceInfo,
        written: &ast::Expr,
        position: Position,
        disposal: Disposal,
    ) -> Result<ir::Expr> {
        self.check_takeable(info, written)?;
        self.graph.dispose(&info.local, position, disposal);
        self.check_invariants();
        Ok(Self::read(info, position))
    }

    /// Fails if the variable `info` names cannot be given up.
    fn check_takeable(&self, info: &PlaceInfo, written: &ast::Expr) -> Result<()> {
        let position = written.position;
        if !info.fields.is_empty() {
            return Err(Error::MoveField(position));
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
        Ok(())
    }

    /// C does not say in which order the operands of a call or an operator run, so a
    /// variable that one of them moves cannot be used by another. A `?` in a later operand
    /// cannot follow a value that an earlier one holds either (see
    /// [`Self::reject_in_flight`]).
    pub(super) fn reject_ambiguous_moves(
        &self,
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
        if let Some((_, local)) = ambiguous {
            return Err(Error::MovedAndUsed(position, variable::written_name(local)));
        }
        self.reject_in_flight(operands)
    }
}

/// Whether `expr` reads or borrows the variable `local`.
fn uses(expr: &ir::Expr, local: &str) -> bool {
    match &expr.kind {
        ir::ExprKind::Integer(_)
        | ir::ExprKind::Float(_)
        | ir::ExprKind::Bool(_)
        | ir::ExprKind::Str(_) => false,
        ir::ExprKind::Place(place)
        | ir::ExprKind::Borrow(place)
        | ir::ExprKind::Dispose { place, .. } => &*place.local == local,
        ir::ExprKind::Struct(_, fields) => fields.iter().any(|(_, value)| uses(value, local)),
        ir::ExprKind::Variant(_, _, values) => values.iter().any(|value| uses(value, local)),
        ir::ExprKind::Call(_, args) => args.iter().any(|arg| uses(arg, local)),
        ir::ExprKind::Unary(_, operand) => uses(operand, local),
        ir::ExprKind::Binary(_, left, right) => uses(left, local) || uses(right, local),
        ir::ExprKind::Payload { local: held, .. } => &**held == local,
        // what a handler block does with a variable is ordered by the walk, like any statement
        ir::ExprKind::Try(node) => uses(&node.value, local),
    }
}
