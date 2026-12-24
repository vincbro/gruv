mod error;
#[cfg(test)]
pub(crate) mod fuzz;

use std::mem;

pub(crate) use error::{Error, Result};

use crate::{
    ast::{
        Ability, BinaryOp, Callee, Expr, ExprKind, Field, FieldInit, Import, Kind, Modifier,
        Module, Param, Position, Proc, ProcBody, RawText, Stmt, StmtKind, Struct, StructLiteral,
        TypeName, UnaryOp, Visibility,
    },
    lexer::{Token, TokenKind},
};

/// Whether `expr` can be assigned to: a variable, or a field of one.
fn is_place(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name(_) => true,
        ExprKind::Field(base, _) => is_place(base),
        _ => false,
    }
}

enum Assignment {
    Plain,
    Compound(BinaryOp),
}

/// How deep blocks and expressions may nest, so that hostile input is an error
/// and not a stack overflow.
const MAX_DEPTH: u32 = 128;

/// `tokens` must end with [`TokenKind::End`], as [`crate::lexer::lex`] guarantees.
pub(crate) fn parse(tokens: &[Token]) -> Result<Module> {
    let mut parser = Parser {
        tokens,
        index: 0,
        depth: 0,
        struct_literals: true,
    };
    let mut imports = Vec::new();
    while *parser.peek() == TokenKind::Import {
        imports.push(parser.import()?);
    }
    let mut module = Module {
        imports: imports.into_iter().collect(),
        raws: Box::default(),
        structs: Box::default(),
        abilities: Box::default(),
        procs: Box::default(),
    };
    let (mut raws, mut structs, mut abilities, mut procs) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    while *parser.peek() != TokenKind::End {
        match parser.item()? {
            Item::Raw(text) => raws.push(text),
            Item::Struct(item) => structs.push(item),
            Item::Ability(item) => abilities.push(item),
            Item::Proc(item) => procs.push(*item),
        }
    }
    module.raws = raws.into_iter().collect();
    module.structs = structs.into_iter().collect();
    module.abilities = abilities.into_iter().collect();
    module.procs = procs.into_iter().collect();
    Ok(module)
}

enum Item {
    Raw(RawText),
    Struct(Struct),
    Ability(Ability),
    Proc(Box<Proc>),
}

/// Invariants: `index` points at a token and never moves past the final `End`, and
/// `depth` is at most [`MAX_DEPTH`].
struct Parser<'a> {
    tokens: &'a [Token],
    index: usize,
    depth: u32,
    /// Whether `Name {` starts a struct literal. It is off in the condition of an `if` or a
    /// `while`, where the `{` starts the body.
    struct_literals: bool,
}

impl Parser<'_> {
    fn peek(&self) -> &TokenKind {
        &self.tokens[self.index].kind
    }

    fn position(&self) -> Position {
        self.tokens[self.index].position
    }

    /// The line of the token that was read last.
    fn last_line(&self) -> u32 {
        self.tokens[self.index.saturating_sub(1)].position.line
    }

    fn advance(&mut self) {
        if self.index + 1 < self.tokens.len() {
            self.index += 1;
        }
        self.check_invariants();
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        let found = self.peek() == kind;
        if found {
            self.advance();
        }
        found
    }

    fn expected(&self, expected: &str) -> Error {
        let found = match self.peek() {
            TokenKind::End => "the end of the file".to_owned(),
            TokenKind::Name(name) => format!("`{name}`"),
            TokenKind::Integer(value) => format!("`{value}`"),
            TokenKind::Float(value) => format!("`{value}`"),
            TokenKind::Symbol(symbol) => format!("`{symbol}`"),
            keyword => format!("`{}`", format!("{keyword:?}").to_lowercase()),
        };
        Error::Expected {
            position: self.position(),
            expected: expected.to_owned(),
            found,
        }
    }

    fn symbol(&mut self, symbol: &'static str) -> Result<()> {
        if self.eat(&TokenKind::Symbol(symbol)) {
            return Ok(());
        }
        Err(self.expected(&format!("`{symbol}`")))
    }

    fn name(&mut self, expected: &str) -> Result<Box<str>> {
        let TokenKind::Name(name) = self.peek() else {
            return Err(self.expected(expected));
        };
        let name = name.clone();
        self.advance();
        Ok(name)
    }

    fn type_name(&mut self) -> Result<TypeName> {
        let position = self.position();
        let modifier = if self.eat(&TokenKind::Symbol("@")) {
            Modifier::Own {
                mutable: self.eat(&TokenKind::Mut),
            }
        } else if self.eat(&TokenKind::Symbol("&")) {
            Modifier::Borrow {
                mutable: self.eat(&TokenKind::Mut),
            }
        } else if self.eat(&TokenKind::Symbol("#")) {
            Modifier::Frozen
        } else {
            Modifier::Bare
        };
        let pointer = self.eat(&TokenKind::Symbol("*"));
        let mut name = self.name("a type")?;
        let mut module = None;
        if self.eat(&TokenKind::Symbol("::")) {
            module = Some(name);
            name = self.name("a type name after `::`")?;
        }
        Ok(TypeName {
            modifier,
            pointer,
            module,
            name,
            position,
        })
    }

    fn import(&mut self) -> Result<Import> {
        self.advance();
        let position = self.position();
        let name = self.name("a module name")?;
        self.symbol(";")?;
        Ok(Import { name, position })
    }

    fn is_word(&self, word: &str) -> bool {
        matches!(self.peek(), TokenKind::Name(name) if &**name == word)
    }

    fn item(&mut self) -> Result<Item> {
        let position = self.position();
        let visibility = if self.eat(&TokenKind::Pub) {
            Visibility::Public
        } else {
            Visibility::Private
        };
        let next_is_has = matches!(
            self.tokens.get(self.index + 1).map(|token| &token.kind),
            Some(TokenKind::Name(name)) if &**name == "has"
        );
        if visibility == Visibility::Private && next_is_has {
            return self.ability(position).map(Item::Ability);
        }
        match self.peek() {
            TokenKind::Proc | TokenKind::Func => {
                let kind = if *self.peek() == TokenKind::Proc {
                    Kind::Proc
                } else {
                    Kind::Func
                };
                self.advance();
                self.function(visibility, position, kind)
                    .map(|proc| Item::Proc(Box::new(proc)))
            }
            TokenKind::Raw if self.next_is_symbol("{") => {
                if visibility == Visibility::Public {
                    return Err(self.expected("a name after `pub raw`"));
                }
                self.raw_text().map(Item::Raw)
            }
            TokenKind::Raw => {
                self.advance();
                match self.peek() {
                    TokenKind::Name(_) => {}
                    TokenKind::Proc => return Err(Error::RawProc(self.position())),
                    _ => return Err(self.expected("a name or `{` after `raw`")),
                }
                self.function(visibility, position, Kind::Raw)
                    .map(|proc| Item::Proc(Box::new(proc)))
            }
            TokenKind::Struct => self
                .struct_item(visibility, false, position)
                .map(Item::Struct),
            TokenKind::Name(_) if self.is_word("open") => {
                self.advance();
                if *self.peek() != TokenKind::Struct {
                    return Err(self.expected("`struct`"));
                }
                self.struct_item(visibility, true, position)
                    .map(Item::Struct)
            }
            _ => Err(self.expected("`proc`, `func`, `struct` or `pub`")),
        }
    }

    fn ability(&mut self, position: Position) -> Result<Ability> {
        let ty = self.name("a type")?;
        self.advance();
        let name = self.name("an ability")?;
        self.symbol(";")?;
        Ok(Ability { ty, name, position })
    }

    fn struct_item(
        &mut self,
        visibility: Visibility,
        open: bool,
        position: Position,
    ) -> Result<Struct> {
        self.advance();
        let name = self.name("a name for the struct")?;
        self.symbol("{")?;
        let mut fields = Vec::new();
        while !self.eat(&TokenKind::Symbol("}")) {
            let position = self.position();
            let field = self.name("a field name")?;
            self.symbol(":")?;
            fields.push(Field {
                name: field,
                ty: self.type_name()?,
                position,
            });
            if !self.eat(&TokenKind::Symbol(",")) {
                self.symbol("}")?;
                break;
            }
        }
        Ok(Struct {
            visibility,
            open,
            name,
            fields: fields.into_iter().collect(),
            position,
            end_line: self.last_line(),
        })
    }

    fn next_is_symbol(&self, symbol: &str) -> bool {
        matches!(
            self.tokens.get(self.index + 1).map(|token| &token.kind),
            Some(TokenKind::Symbol(found)) if *found == symbol
        )
    }

    /// `raw { C text }`, where the lexer has already cut the text out.
    fn raw_text(&mut self) -> Result<RawText> {
        self.advance();
        self.c_text()
    }

    /// `{ C text }`.
    fn c_text(&mut self) -> Result<RawText> {
        self.symbol("{")?;
        let position = self.position();
        let TokenKind::CBody(text) = self.peek().clone() else {
            return Err(self.expected("C text"));
        };
        self.advance();
        self.symbol("}")?;
        Ok(RawText { text, position })
    }

    /// A function after its keyword: `name(params) Type { body }`.
    fn function(&mut self, visibility: Visibility, position: Position, kind: Kind) -> Result<Proc> {
        let name = self.name("a name for the function")?;
        let params = self.list(Self::param)?;
        let returns = match self.peek() {
            TokenKind::Symbol("{") => None,
            _ => Some(self.type_name()?),
        };
        let body = if kind == Kind::Raw {
            ProcBody::Raw(self.c_text()?)
        } else {
            ProcBody::Gruv(self.block()?)
        };
        Ok(Proc {
            kind,
            visibility,
            name,
            params,
            returns,
            body,
            position,
            end_line: self.last_line(),
        })
    }

    fn param(&mut self) -> Result<Param> {
        let name = self.name("a parameter name")?;
        self.symbol(":")?;
        Ok(Param {
            name,
            ty: self.type_name()?,
        })
    }

    /// A parenthesized, comma-separated list, with an optional trailing comma.
    fn list<T>(&mut self, item: fn(&mut Self) -> Result<T>) -> Result<Box<[T]>> {
        self.symbol("(")?;
        let mut items = Vec::new();
        while !self.eat(&TokenKind::Symbol(")")) {
            items.push(item(self)?);
            if !self.eat(&TokenKind::Symbol(",")) {
                self.symbol(")")?;
                break;
            }
        }
        Ok(items.into_iter().collect())
    }

    fn nested<T>(&mut self, f: fn(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth == MAX_DEPTH {
            return Err(Error::TooDeep(self.position()));
        }
        self.depth += 1;
        self.check_invariants();
        let result = f(self);
        self.depth -= 1;
        result
    }

    fn block(&mut self) -> Result<Box<[Stmt]>> {
        self.nested(|parser| {
            parser.symbol("{")?;
            let mut stmts = Vec::new();
            while !parser.eat(&TokenKind::Symbol("}")) {
                stmts.push(parser.stmt()?);
            }
            Ok(stmts.into_iter().collect())
        })
    }

    fn stmt(&mut self) -> Result<Stmt> {
        let position = self.position();
        let kind = match self.peek() {
            TokenKind::If => return self.nested(Self::if_stmt),
            TokenKind::While => return self.while_stmt(),
            TokenKind::Let => self.let_stmt()?,
            TokenKind::Return => self.return_stmt()?,
            TokenKind::Break => {
                self.advance();
                StmtKind::Break
            }
            TokenKind::Continue => {
                self.advance();
                StmtKind::Continue
            }
            _ => self.simple_stmt()?,
        };
        self.symbol(";")?;
        Ok(Stmt { kind, position })
    }

    fn let_stmt(&mut self) -> Result<StmtKind> {
        self.advance();
        let mutable = self.eat(&TokenKind::Mut);
        let name = self.name("a variable name")?;
        let annotation = if self.eat(&TokenKind::Symbol(":")) {
            Some(self.type_name()?)
        } else {
            None
        };
        self.symbol("=")?;
        let writable = self.eat(&TokenKind::Mut);
        Ok(StmtKind::Let {
            name,
            mutable,
            writable,
            annotation,
            value: self.expr()?,
        })
    }

    fn return_stmt(&mut self) -> Result<StmtKind> {
        self.advance();
        if *self.peek() == TokenKind::Symbol(";") {
            return Ok(StmtKind::Return(None));
        }
        Ok(StmtKind::Return(Some(self.expr()?)))
    }

    /// An assignment or an expression, without the `;`.
    fn simple_stmt(&mut self) -> Result<StmtKind> {
        let target = self.expr()?;
        let Some(assignment) = self.assignment() else {
            return Ok(StmtKind::Expr(target));
        };
        if !is_place(&target) {
            return Err(Error::NotAPlace(target.position));
        }
        let op = match assignment {
            Assignment::Plain => None,
            Assignment::Compound(op) => Some(op),
        };
        Ok(StmtKind::Assign {
            target,
            op,
            value: self.expr()?,
        })
    }

    /// Consumes an assignment operator, if there is one.
    fn assignment(&mut self) -> Option<Assignment> {
        let assignment = match self.peek() {
            TokenKind::Symbol("=") => Assignment::Plain,
            TokenKind::Symbol("+=") => Assignment::Compound(BinaryOp::Add),
            TokenKind::Symbol("-=") => Assignment::Compound(BinaryOp::Subtract),
            TokenKind::Symbol("*=") => Assignment::Compound(BinaryOp::Multiply),
            TokenKind::Symbol("/=") => Assignment::Compound(BinaryOp::Divide),
            TokenKind::Symbol("%=") => Assignment::Compound(BinaryOp::Remainder),
            _ => return None,
        };
        self.advance();
        Some(assignment)
    }

    fn if_stmt(&mut self) -> Result<Stmt> {
        let position = self.position();
        self.advance();
        let condition = self.condition()?;
        let then = self.block()?;
        let otherwise = match (self.eat(&TokenKind::Else), self.peek()) {
            (false, _) => Box::default(),
            (true, TokenKind::If) => Box::from([self.nested(Self::if_stmt)?]),
            (true, _) => self.block()?,
        };
        Ok(Stmt {
            kind: StmtKind::If {
                condition,
                then,
                otherwise,
            },
            position,
        })
    }

    fn while_stmt(&mut self) -> Result<Stmt> {
        let position = self.position();
        self.advance();
        let condition = self.condition()?;
        let step = if self.eat(&TokenKind::Symbol(":")) {
            Some(self.step()?)
        } else {
            None
        };
        let body = self.block()?;
        Ok(Stmt {
            kind: StmtKind::While {
                condition,
                step,
                body,
            },
            position,
        })
    }

    /// An expression followed by a block, so a `{` after a name is the block.
    fn condition(&mut self) -> Result<Expr> {
        let before = mem::replace(&mut self.struct_literals, false);
        let condition = self.expr();
        self.struct_literals = before;
        condition
    }

    fn step(&mut self) -> Result<Box<Stmt>> {
        self.symbol("(")?;
        let position = self.position();
        let kind = self.simple_stmt()?;
        self.symbol(")")?;
        Ok(Box::new(Stmt { kind, position }))
    }

    fn expr(&mut self) -> Result<Expr> {
        self.binary(1)
    }

    /// Precedence climbing: parses operators that bind at least as tightly as `min`.
    fn binary(&mut self, min: u8) -> Result<Expr> {
        let depth = self.depth;
        let mut left = self.nested(Self::unary)?;
        while let Some((op, precedence)) = self.operator().filter(|(_, found)| *found >= min) {
            // a long chain builds a deep tree too, and later passes recurse over it
            if self.depth == MAX_DEPTH {
                return Err(Error::TooDeep(self.position()));
            }
            self.depth += 1;
            self.check_invariants();
            let position = self.position();
            self.advance();
            let right = self.binary(precedence + 1)?;
            left = Expr {
                kind: ExprKind::Binary(op, Box::new(left), Box::new(right)),
                position,
            };
        }
        self.depth = depth;
        Ok(left)
    }

    fn operator(&self) -> Option<(BinaryOp, u8)> {
        let TokenKind::Symbol(symbol) = self.peek() else {
            return None;
        };
        Some(match *symbol {
            "||" => (BinaryOp::Or, 1),
            "&&" => (BinaryOp::And, 2),
            "==" => (BinaryOp::Equal, 3),
            "!=" => (BinaryOp::NotEqual, 3),
            "<" => (BinaryOp::Less, 3),
            "<=" => (BinaryOp::LessEqual, 3),
            ">" => (BinaryOp::Greater, 3),
            ">=" => (BinaryOp::GreaterEqual, 3),
            "+" => (BinaryOp::Add, 4),
            "+%" => (BinaryOp::WrappingAdd, 4),
            "-" => (BinaryOp::Subtract, 4),
            "*" => (BinaryOp::Multiply, 5),
            "/" => (BinaryOp::Divide, 5),
            "%" => (BinaryOp::Remainder, 5),
            _ => return None,
        })
    }

    fn unary(&mut self) -> Result<Expr> {
        let position = self.position();
        let op = match self.peek() {
            TokenKind::Symbol("-") => UnaryOp::Negate,
            TokenKind::Symbol("!") => UnaryOp::Not,
            TokenKind::Symbol(symbol @ ("@" | "&")) => {
                let owning = *symbol == "@";
                self.advance();
                let mutable = self.eat(&TokenKind::Mut);
                let inner = Box::new(self.nested(Self::unary)?);
                let kind = if owning {
                    ExprKind::Move { inner, mutable }
                } else {
                    ExprKind::Borrow { inner, mutable }
                };
                return Ok(Expr { kind, position });
            }
            TokenKind::Symbol("#") => {
                self.advance();
                let inner = Box::new(self.nested(Self::unary)?);
                return Ok(Expr {
                    kind: ExprKind::Freeze(inner),
                    position,
                });
            }
            _ => return self.postfix(),
        };
        self.advance();
        let operand = self.nested(Self::unary)?;
        Ok(Expr {
            kind: ExprKind::Unary(op, Box::new(operand)),
            position,
        })
    }

    /// A primary expression followed by any number of `.field` and `.method(args)`.
    fn postfix(&mut self) -> Result<Expr> {
        let depth = self.depth;
        let mut expr = self.primary()?;
        while self.eat(&TokenKind::Symbol(".")) {
            // a long chain builds a deep tree too, and later passes recurse over it
            if self.depth == MAX_DEPTH {
                return Err(Error::TooDeep(self.position()));
            }
            self.depth += 1;
            self.check_invariants();
            let position = self.position();
            let name = self.name("a field or method name")?;
            let receiver = Box::new(expr);
            let kind = if *self.peek() == TokenKind::Symbol("(") {
                let args = self.list(Self::expr)?;
                ExprKind::Method {
                    receiver,
                    name,
                    args,
                }
            } else {
                ExprKind::Field(receiver, name)
            };
            expr = Expr { kind, position };
        }
        self.depth = depth;
        Ok(expr)
    }

    fn primary(&mut self) -> Result<Expr> {
        let position = self.position();
        let kind = match self.peek().clone() {
            TokenKind::Integer(value) => ExprKind::Integer(value),
            TokenKind::Float(value) => ExprKind::Float(value),
            TokenKind::Str(text) => ExprKind::Str(text),
            TokenKind::True => ExprKind::Bool(true),
            TokenKind::False => ExprKind::Bool(false),
            TokenKind::Name(name) => return self.name_or_call(name, position),
            TokenKind::Symbol("(") => return self.parenthesized(),
            _ => return Err(self.expected("an expression")),
        };
        self.advance();
        Ok(Expr { kind, position })
    }

    fn starts_struct_literal(&self, name: &str) -> bool {
        self.struct_literals
            && *self.peek() == TokenKind::Symbol("{")
            && name.starts_with(|c: char| c.is_ascii_uppercase())
    }

    fn name_or_call(&mut self, name: Box<str>, position: Position) -> Result<Expr> {
        self.advance();
        let callee = if self.eat(&TokenKind::Symbol("::")) {
            let module = Some(name);
            let name = self.name("a name after `::`")?;
            if self.starts_struct_literal(&name) {
                return self.struct_literal(module, name, position);
            }
            Callee { module, name }
        } else if *self.peek() == TokenKind::Symbol("(") {
            Callee { module: None, name }
        } else if self.starts_struct_literal(&name) {
            return self.struct_literal(None, name, position);
        } else {
            return Ok(Expr {
                kind: ExprKind::Name(name),
                position,
            });
        };
        let args = self.list_with_literals(Self::expr)?;
        Ok(Expr {
            kind: ExprKind::Call(callee, args),
            position,
        })
    }

    fn list_with_literals<T>(&mut self, item: fn(&mut Self) -> Result<T>) -> Result<Box<[T]>> {
        let before = mem::replace(&mut self.struct_literals, true);
        let items = self.list(item);
        self.struct_literals = before;
        items
    }

    fn struct_literal(
        &mut self,
        module: Option<Box<str>>,
        name: Box<str>,
        position: Position,
    ) -> Result<Expr> {
        let before = mem::replace(&mut self.struct_literals, true);
        let fields = self.nested(Self::field_inits);
        self.struct_literals = before;
        Ok(Expr {
            kind: ExprKind::Struct(StructLiteral {
                module,
                name,
                fields: fields?,
            }),
            position,
        })
    }

    fn field_inits(&mut self) -> Result<Box<[FieldInit]>> {
        self.symbol("{")?;
        let mut fields = Vec::new();
        while !self.eat(&TokenKind::Symbol("}")) {
            let position = self.position();
            let name = self.name("a field name")?;
            self.symbol(":")?;
            let value = self.expr()?;
            fields.push(FieldInit {
                name,
                value,
                position,
            });
            if !self.eat(&TokenKind::Symbol(",")) {
                self.symbol("}")?;
                break;
            }
        }
        Ok(fields.into_iter().collect())
    }

    fn parenthesized(&mut self) -> Result<Expr> {
        self.advance();
        let before = mem::replace(&mut self.struct_literals, true);
        let inner = self.expr();
        self.struct_literals = before;
        let inner = inner?;
        self.symbol(")")?;
        Ok(inner)
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            self.index < self.tokens.len(),
            "the parser stops at the final End token"
        );
        assert!(
            self.depth <= MAX_DEPTH,
            "nesting is refused before it passes the limit"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer;

    fn tokens(source: &str) -> Vec<Token> {
        lexer::lex(source).unwrap()
    }

    fn first_stmt(module: &Module) -> &Stmt {
        let ProcBody::Gruv(body) = &module.procs[0].body else {
            panic!("the proc is written in Gruv");
        };
        &body[0]
    }

    #[test]
    fn func_proc_and_raw_function_are_told_apart() {
        let module = parse(&tokens("func f() { } proc g() { } raw h() { }")).unwrap();
        let kinds: Vec<_> = module.procs.iter().map(|proc| proc.kind).collect();
        assert_eq!(kinds, [Kind::Func, Kind::Proc, Kind::Raw]);
    }

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        let module = parse(&tokens("proc f() i32 { return 1 + 2 * 3; }")).unwrap();
        let StmtKind::Return(Some(value)) = &first_stmt(&module).kind else {
            panic!("a return")
        };
        assert!(
            matches!(value.kind, ExprKind::Binary(BinaryOp::Add, _, _)),
            "the addition is the root"
        );
    }

    #[test]
    fn a_name_before_a_block_is_not_a_struct_literal() {
        let module = parse(&tokens("proc f() { if X { return; } }")).unwrap();
        let StmtKind::If { condition, .. } = &first_stmt(&module).kind else {
            panic!("an if")
        };
        assert!(
            matches!(condition.kind, ExprKind::Name(_)),
            "the braces are the body of the if"
        );
    }

    #[test]
    fn a_parenthesized_struct_literal_works_in_a_condition() {
        let module = parse(&tokens("proc f() { if (P { x: 1 }).x == 1 { } }")).unwrap();
        let StmtKind::If { condition, .. } = &first_stmt(&module).kind else {
            panic!("an if")
        };
        assert!(
            matches!(condition.kind, ExprKind::Binary(BinaryOp::Equal, _, _)),
            "the literal is inside the parentheses"
        );
    }

    #[test]
    fn a_field_can_be_assigned_to() {
        let module = parse(&tokens("proc f() { a.b.c += 1; }")).unwrap();
        assert!(
            matches!(
                first_stmt(&module).kind,
                StmtKind::Assign {
                    op: Some(BinaryOp::Add),
                    ..
                }
            ),
            "a compound assignment to a field"
        );
    }

    #[test]
    fn a_call_cannot_be_assigned_to() {
        let err = parse(&tokens("proc f() { g() = 1; }")).unwrap_err();
        assert!(
            matches!(err, Error::NotAPlace(_)),
            "only variables and fields can be assigned"
        );
    }

    #[test]
    fn abilities_and_open_structs_are_items() {
        let source = "pub open struct S { x: @mut i32 } S has Copy;";
        let module = parse(&tokens(source)).unwrap();
        assert_eq!(
            (
                module.structs.len(),
                module.abilities.len(),
                module.structs[0].open
            ),
            (1, 1, true),
            "one struct, open, and one ability"
        );
    }

    #[test]
    fn missing_semicolon_is_reported() {
        let err = parse(&tokens("proc f() { let x = 1 }")).unwrap_err();
        assert_eq!(
            err.to_string(),
            "1:22: expected `;`, found `}`",
            "points at the brace"
        );
    }

    #[test]
    fn deep_nesting_is_an_error() {
        let source = format!("proc f() {{ let x = {}1; }}", "(".repeat(10_000));
        assert!(
            matches!(parse(&tokens(&source)), Err(Error::TooDeep(_))),
            "no stack overflow"
        );
    }
}
