use std::{collections::HashSet, mem};

use super::{
    Checker, Error, Moved, Result,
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

/// What is moved on either path: a variable moved on both keeps the place from `first`.
pub(super) fn merge(mut first: Moved, second: Moved) -> Moved {
    for (local, position) in second {
        first.entry(local).or_insert(position);
    }
    first
}

/// The variables that were moved when each `break` and `continue` of a loop ran.
#[derive(Default)]
pub(super) struct LoopFrame {
    pub(super) breaks: Vec<Moved>,
    pub(super) continues: Vec<Moved>,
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
            _ => merge(after_then, after_else),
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
        let mut again = if diverges(&body) { Moved::new() } else { end };
        for continued in frame.continues {
            again = merge(again, continued);
        }
        if let Some((local, moved)) = again
            .iter()
            .find(|(local, _)| outer.contains(*local) && !before.contains_key(*local))
        {
            let name = variable::written_name(local);
            return Err(Error::MovedInLoop(position, name, *moved));
        }
        self.moved = merge(before, again);
        for broke in frame.breaks {
            self.moved = merge(mem::take(&mut self.moved), broke);
        }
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
