use std::{collections::HashSet, mem};

use super::{
    Checker, Error, Result,
    ir::{self, Type},
    variable,
};
use crate::ast::{self, Position};

/// Whether every path through `body` ends in a `return`.
pub(super) fn always_returns(body: &[ir::Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        ir::Stmt::Return(_) => true,
        ir::Stmt::If {
            then, otherwise, ..
        } => always_returns(then) && always_returns(otherwise),
        _ => false,
    })
}

/// Whether execution never runs past the end of `body`: it always leaves through a
/// `return`, `break` or `continue`.
fn diverges(body: &[ir::Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        ir::Stmt::Return(_) | ir::Stmt::Break | ir::Stmt::Continue => true,
        ir::Stmt::If {
            then, otherwise, ..
        } => diverges(then) && diverges(otherwise),
        _ => false,
    })
}

/// The variables that were moved when each `break` and `continue` of a loop ran.
#[derive(Default)]
pub(super) struct LoopFrame {
    pub(super) breaks: Vec<HashSet<Box<str>>>,
    pub(super) continues: Vec<HashSet<Box<str>>>,
}

impl Checker<'_> {
    pub(super) fn innermost_loop(&mut self) -> &mut LoopFrame {
        self.loops
            .last_mut()
            .expect("`break` and `continue` are only checked inside a loop")
    }

    pub(super) fn if_stmt(
        &mut self,
        condition: &ast::Expr,
        then: &[ast::Stmt],
        otherwise: &[ast::Stmt],
    ) -> Result<ir::Stmt> {
        let condition = self.operand(condition, Some(Type::Bool))?;
        let before = self.moved.clone();
        let then = self.block(then)?;
        let after_then = mem::replace(&mut self.moved, before);
        let otherwise = self.block(otherwise)?;
        let after_else = mem::take(&mut self.moved);
        // a branch that never gets to the code after the `if` moves nothing for it
        self.moved = match (diverges(&then), diverges(&otherwise)) {
            (true, false) => after_else,
            (false, true) => after_then,
            _ => after_then.union(&after_else).cloned().collect(),
        };
        Ok(ir::Stmt::If {
            condition,
            then,
            otherwise,
        })
    }

    pub(super) fn while_stmt(
        &mut self,
        condition: &ast::Expr,
        step: Option<&ast::Stmt>,
        body: &[ast::Stmt],
        position: Position,
    ) -> Result<ir::Stmt> {
        let before = self.moved.clone();
        let outer: HashSet<Box<str>> = self
            .scopes
            .iter()
            .flat_map(|scope| scope.values().map(|variable| variable.local.clone()))
            .collect();
        let condition = self.operand(condition, Some(Type::Bool))?;
        self.loops.push(LoopFrame::default());
        let body = self.block(body);
        let frame = self.loops.pop().expect("a frame was pushed above");
        let body = body?;
        let step = step.map(|step| self.stmt(step).map(Box::new)).transpose()?;
        // what is moved when the next pass starts, from the end of the body or a `continue`
        let end = mem::take(&mut self.moved);
        // a body that always leaves the loop never reaches its end to start another pass
        let mut again = if diverges(&body) { HashSet::new() } else { end };
        again.extend(frame.continues.into_iter().flatten());
        if let Some(local) = again
            .iter()
            .find(|local| outer.contains(*local) && !before.contains(*local))
        {
            return Err(Error::MovedInLoop(position, variable::written_name(local)));
        }
        self.moved = before;
        self.moved.extend(again);
        self.moved.extend(frame.breaks.into_iter().flatten());
        Ok(ir::Stmt::While {
            condition,
            step,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{check, lexer, parser};

    fn stmt_list(source: &str) -> Box<[ir::Stmt]> {
        let source = format!("proc f() {{ {source} }}");
        let tokens = lexer::lex(&source).unwrap();
        let module = parser::parse(&tokens).unwrap();
        let declarations = check::declare(&[("main", &module)]).unwrap();
        let body = check::procs("main", &module, &declarations)
            .unwrap()
            .into_vec()
            .remove(0)
            .body;
        let ir::Body::Gruv(body) = body else {
            panic!("the proc is written in Gruv");
        };
        body
    }

    #[test]
    fn a_return_ends_the_block() {
        assert!(diverges(&stmt_list("return;")), "nothing runs after it");
    }

    #[test]
    fn an_if_with_one_way_out_does_not_end_the_block() {
        let body = stmt_list("if true { return; }");
        assert!(!diverges(&body), "the else path continues");
    }

    #[test]
    fn an_if_with_two_ways_out_ends_the_block() {
        let body = stmt_list("if true { return; } else { return; }");
        assert!(diverges(&body), "both paths leave");
    }

    #[test]
    fn always_returns_ignores_break() {
        let body = stmt_list("while true { break; }");
        assert!(!always_returns(&body), "a loop is not a return");
    }
}
