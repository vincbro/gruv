use super::{
    Checker, Result,
    ir::{self, Type},
};
use crate::ast::{self, Position};

/// Whether every path through `body` ends in a `return`.
pub(super) fn always_returns(body: &[ir::Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        ir::Stmt::Return(_) => true,
        ir::Stmt::If {
            then, otherwise, ..
        }
        | ir::Stmt::IfIs {
            then, otherwise, ..
        } => always_returns(then) && always_returns(otherwise),
        // every variant has an arm
        ir::Stmt::Match { arms, .. } => arms.iter().all(|arm| always_returns(&arm.body)),
        _ => false,
    })
}

impl Checker<'_> {
    pub(super) fn if_stmt(
        &mut self,
        condition: &ast::Expr,
        then: &[ast::Stmt],
        otherwise: &[ast::Stmt],
    ) -> Result<ir::Stmt> {
        let condition = self.operand(condition, Some(Type::Bool))?;
        let split = self.graph.current();
        self.graph.branch(split);
        let then = self.block(then)?;
        let then_end = self.graph.current();
        self.graph.branch(split);
        let otherwise = self.block(otherwise)?;
        let otherwise_end = self.graph.current();
        self.graph.join(&[then_end, otherwise_end]);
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
        self.graph.enter_loop(position, self.locals);
        let condition = self.operand(condition, Some(Type::Bool))?;
        self.graph.begin_body();
        let body = self.block(body)?;
        self.graph.begin_step();
        let step = step.map(|step| self.stmt(step).map(Box::new)).transpose()?;
        self.graph.end_loop();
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
    fn always_returns_ignores_break() {
        let body = stmt_list("while true { break; }");
        assert!(!always_returns(&body), "a loop is not a return");
    }
}
