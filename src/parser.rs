mod error;
#[cfg(test)]
pub(crate) mod fuzz;

use std::mem;

pub(crate) use error::{Error, Result};

use crate::{
    ast::{
        Ability, Arm, BinaryOp, Binding, Callee, Enum, Expr, ExprKind, Field, FieldInit, Handler,
        Import, Kind, Modifier, Module, Param, Pattern, Position, Proc, ProcBody, RawText, Stmt,
        StmtKind, Struct, StructLiteral, Try, TypeName, TypeParam, UnaryOp, Variant,
        VariantLiteral, VariantPath, Visibility,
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
        enums: Box::default(),
        abilities: Box::default(),
        procs: Box::default(),
    };
    let (mut raws, mut structs, mut enums, mut abilities, mut procs) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    while *parser.peek() != TokenKind::End {
        match parser.item()? {
            Item::Raw(text) => raws.push(text),
            Item::Struct(item) => structs.push(item),
            Item::Enum(item) => enums.push(item),
            Item::Ability(item) => abilities.push(item),
            Item::Proc(item) => procs.push(*item),
        }
    }
    module.raws = raws.into_iter().collect();
    module.structs = structs.into_iter().collect();
    module.enums = enums.into_iter().collect();
    module.abilities = abilities.into_iter().collect();
    module.procs = procs.into_iter().collect();
    Ok(module)
}

enum Item {
    Raw(RawText),
    Struct(Struct),
    Enum(Enum),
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
        let args = if *self.peek() == TokenKind::Symbol("<") {
            self.nested(Self::type_args)?
        } else {
            Box::default()
        };
        Ok(TypeName {
            modifier,
            pointer,
            module,
            name,
            args,
            position,
        })
    }

    /// `<i32, @String>`: at least one type.
    fn type_args(&mut self) -> Result<Box<[TypeName]>> {
        self.symbol("<")?;
        let mut args = vec![self.type_name()?];
        while self.eat(&TokenKind::Symbol(",")) {
            args.push(self.type_name()?);
        }
        self.symbol(">")?;
        Ok(args.into_iter().collect())
    }

    /// `<T, U has Clone + Print>` after the name of an item, or nothing.
    fn type_params(&mut self) -> Result<Box<[TypeParam]>> {
        if !self.eat(&TokenKind::Symbol("<")) {
            return Ok(Box::default());
        }
        let mut params = vec![self.type_param()?];
        while self.eat(&TokenKind::Symbol(",")) {
            params.push(self.type_param()?);
        }
        self.symbol(">")?;
        Ok(params.into_iter().collect())
    }

    /// `T`, or `T has Clone + Print`.
    fn type_param(&mut self) -> Result<TypeParam> {
        let position = self.position();
        let name = self.name("a type parameter")?;
        let mut bounds = Vec::new();
        if self.is_word("has") {
            self.advance();
            bounds.push(self.name("an ability")?);
            while self.eat(&TokenKind::Symbol("+")) {
                bounds.push(self.name("an ability")?);
            }
        }
        Ok(TypeParam {
            name,
            bounds: bounds.into_iter().collect(),
            position,
        })
    }

    /// Reads `<types>` if they are there and what follows says they are type arguments of an
    /// expression and not a comparison: `(`, `::`, or `{` where a struct literal can start.
    /// Otherwise nothing is read.
    fn expression_type_args(&mut self, literal_follows: bool) -> Box<[TypeName]> {
        if *self.peek() != TokenKind::Symbol("<") {
            return Box::default();
        }
        let (index, depth) = (self.index, self.depth);
        let found = self
            .nested(Self::type_args)
            .ok()
            .filter(|_| match self.peek() {
                TokenKind::Symbol("(" | "::") => true,
                TokenKind::Symbol("{") => literal_follows && self.struct_literals,
                _ => false,
            });
        if let Some(args) = found {
            return args;
        }
        self.index = index;
        self.depth = depth;
        Box::default()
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
        if visibility == Visibility::Private && self.ability_follows() {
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
            TokenKind::Enum => self.enum_item(visibility, position).map(Item::Enum),
            TokenKind::Name(_) if self.is_word("open") => {
                self.advance();
                if *self.peek() != TokenKind::Struct {
                    return Err(self.expected("`struct`"));
                }
                self.struct_item(visibility, true, position)
                    .map(Item::Struct)
            }
            _ => Err(self.expected("`proc`, `func`, `struct`, `enum` or `pub`")),
        }
    }

    /// Whether the item ahead is `Name has Ability;` or `Name<A, B> has Ability;`.
    fn ability_follows(&self) -> bool {
        let kind = |offset: usize| {
            self.tokens
                .get(self.index + offset)
                .map(|token| &token.kind)
        };
        if !matches!(kind(0), Some(TokenKind::Name(_))) {
            return false;
        }
        let mut offset = 1;
        if matches!(kind(1), Some(TokenKind::Symbol("<"))) {
            while !matches!(
                kind(offset),
                Some(TokenKind::Symbol(">") | TokenKind::End) | None
            ) {
                offset += 1;
            }
            offset += 1;
        }
        matches!(kind(offset), Some(TokenKind::Name(name)) if &**name == "has")
    }

    fn ability(&mut self, position: Position) -> Result<Ability> {
        let ty = self.name("a type")?;
        let mut params = Vec::new();
        if self.eat(&TokenKind::Symbol("<")) {
            params.push(self.name("a name for the type parameter")?);
            while self.eat(&TokenKind::Symbol(",")) {
                params.push(self.name("a name for the type parameter")?);
            }
            self.symbol(">")?;
        }
        self.advance();
        let name = self.name("an ability")?;
        self.symbol(";")?;
        Ok(Ability {
            ty,
            params: params.into_iter().collect(),
            name,
            position,
        })
    }

    fn struct_item(
        &mut self,
        visibility: Visibility,
        open: bool,
        position: Position,
    ) -> Result<Struct> {
        self.advance();
        let name = self.name("a name for the struct")?;
        let generics = self.type_params()?;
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
            generics,
            fields: fields.into_iter().collect(),
            position,
            end_line: self.last_line(),
        })
    }

    fn enum_item(&mut self, visibility: Visibility, position: Position) -> Result<Enum> {
        self.advance();
        let name = self.name("a name for the enum")?;
        let generics = self.type_params()?;
        self.symbol("{")?;
        let mut variants = Vec::new();
        while !self.eat(&TokenKind::Symbol("}")) {
            let position = self.position();
            let variant = self.name("a variant name")?;
            let data = if *self.peek() == TokenKind::Symbol("(") {
                self.list(Self::type_name)?
            } else {
                Box::default()
            };
            variants.push(Variant {
                name: variant,
                data,
                position,
            });
            if !self.eat(&TokenKind::Symbol(",")) {
                self.symbol("}")?;
                break;
            }
        }
        Ok(Enum {
            visibility,
            name,
            generics,
            variants: variants.into_iter().collect(),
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
        let generics = self.type_params()?;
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
            generics,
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
            TokenKind::Match => return self.nested(Self::match_stmt),
            TokenKind::While => return self.while_stmt(),
            TokenKind::Defer => return self.defer_stmt(),
            TokenKind::Let => self.let_stmt()?,
            TokenKind::Return => self.return_stmt()?,
            TokenKind::Name(_) if self.out_follows() => self.out_stmt()?,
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

    /// `defer (&output) { .. }`, `defer { .. }`, or `defer` and one statement.
    fn defer_stmt(&mut self) -> Result<Stmt> {
        let position = self.position();
        self.advance();
        let output = if self.eat(&TokenKind::Symbol("(")) {
            self.symbol("&")?;
            if !self.is_word("output") {
                return Err(self.expected("`output`, as in `defer (&output) { .. }`"));
            }
            self.advance();
            self.symbol(")")?;
            true
        } else {
            false
        };
        let body = if *self.peek() == TokenKind::Symbol("{") {
            self.block()?
        } else if output {
            return Err(self.expected("a block, as in `defer (&output) { .. }`"));
        } else {
            let position = self.position();
            let kind = self.simple_stmt()?;
            self.symbol(";")?;
            Box::from([Stmt { kind, position }])
        };
        Ok(Stmt {
            kind: StmtKind::Defer { output, body },
            position,
        })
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
        // an arm without braces ends in `,` or the `}` of the `match`
        if matches!(self.peek(), TokenKind::Symbol(";" | "," | "}")) {
            return Ok(StmtKind::Return(None));
        }
        Ok(StmtKind::Return(Some(self.expr()?)))
    }

    /// Whether the statement is `out value;`: the word `out` and then something that starts a
    /// value, which a variable called `out` is never followed by.
    fn out_follows(&self) -> bool {
        self.is_word("out")
            && matches!(
                self.tokens.get(self.index + 1).map(|token| &token.kind),
                Some(
                    TokenKind::Name(_)
                        | TokenKind::Integer(_)
                        | TokenKind::Float(_)
                        | TokenKind::Str(_)
                        | TokenKind::True
                        | TokenKind::False
                        | TokenKind::Symbol("@" | "#" | "!")
                )
            )
    }

    fn out_stmt(&mut self) -> Result<StmtKind> {
        self.advance();
        Ok(StmtKind::Out(self.expr()?))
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
        let pattern = if self.is_word("is") {
            self.advance();
            Some(self.pattern()?)
        } else {
            None
        };
        let then = self.block()?;
        let otherwise = match (self.eat(&TokenKind::Else), self.peek()) {
            (false, _) => Box::default(),
            (true, TokenKind::If) => Box::from([self.nested(Self::if_stmt)?]),
            (true, _) => self.block()?,
        };
        let kind = match pattern {
            Some(pattern) => StmtKind::IfIs {
                value: condition,
                pattern,
                then,
                otherwise,
            },
            None => StmtKind::If {
                condition,
                then,
                otherwise,
            },
        };
        Ok(Stmt { kind, position })
    }

    fn match_stmt(&mut self) -> Result<Stmt> {
        let position = self.position();
        self.advance();
        let value = self.condition()?;
        self.symbol("{")?;
        let mut arms = Vec::new();
        while !self.eat(&TokenKind::Symbol("}")) {
            arms.push(self.arm()?);
        }
        let kind = StmtKind::Match {
            value,
            arms: arms.into_iter().collect(),
        };
        Ok(Stmt { kind, position })
    }

    /// `Pattern => { block }` or `Pattern => statement,`.
    fn arm(&mut self) -> Result<Arm> {
        let pattern = self.pattern()?;
        self.symbol("=>")?;
        if *self.peek() == TokenKind::Symbol("{") {
            let body = self.block()?;
            self.eat(&TokenKind::Symbol(","));
            return Ok(Arm { pattern, body });
        }
        let position = self.position();
        let kind = match self.peek() {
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
        if *self.peek() != TokenKind::Symbol("}") {
            self.symbol(",")?;
        }
        let body = Box::from([Stmt { kind, position }]);
        Ok(Arm { pattern, body })
    }

    /// `Shape::Circle(radius)`, `Shape::Empty` or `shapes::Shape::Rect(_, height)`.
    fn pattern(&mut self) -> Result<Pattern> {
        let position = self.position();
        let first = self.name("a variant such as `Shape::Circle`")?;
        self.symbol("::")?;
        let second = self.name("a variant name after `::`")?;
        let path = if self.eat(&TokenKind::Symbol("::")) {
            let third = self.name("a variant name after `::`")?;
            VariantPath {
                module: Some(first),
                enum_name: second,
                args: Box::default(),
                name: third,
            }
        } else {
            VariantPath {
                module: None,
                enum_name: first,
                args: Box::default(),
                name: second,
            }
        };
        let bindings = if *self.peek() == TokenKind::Symbol("(") {
            self.list(|parser| {
                let position = parser.position();
                let name = parser.name("a name for the data, or `_`")?;
                Ok(Binding { name, position })
            })?
        } else {
            Box::default()
        };
        Ok(Pattern {
            path,
            bindings,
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

    /// A primary expression followed by any number of `.field`, `.method(args)` and `?`.
    fn postfix(&mut self) -> Result<Expr> {
        let depth = self.depth;
        let mut expr = self.primary()?;
        loop {
            let question = *self.peek() == TokenKind::Symbol("?");
            if !question && *self.peek() != TokenKind::Symbol(".") {
                break;
            }
            // a long chain builds a deep tree too, and later passes recurse over it
            if self.depth == MAX_DEPTH {
                return Err(Error::TooDeep(self.position()));
            }
            self.depth += 1;
            self.check_invariants();
            let position = self.position();
            self.advance();
            expr = if question {
                self.question(expr, position)?
            } else {
                self.member(expr, position)?
            };
        }
        self.depth = depth;
        Ok(expr)
    }

    /// `.field` or `.method(args)` after `receiver`, with the `.` read.
    fn member(&mut self, receiver: Expr, position: Position) -> Result<Expr> {
        let name = self.name("a field or method name")?;
        let receiver = Box::new(receiver);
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
        Ok(Expr { kind, position })
    }

    /// What follows a `?` after `value`: nothing, or a handler block, with a name for the
    /// failure or without. Where a `{` starts the body of an `if` or a `while`, a handler is
    /// written in parentheses.
    fn question(&mut self, value: Expr, position: Position) -> Result<Expr> {
        let handler = if self.struct_literals {
            self.handler()?
        } else {
            None
        };
        let kind = ExprKind::Try(Box::new(Try { value, handler }));
        Ok(Expr { kind, position })
    }

    fn handler(&mut self) -> Result<Option<Handler>> {
        let rest = if *self.peek() == TokenKind::Symbol("(") && self.name_in_parentheses_follows() {
            self.advance();
            let position = self.position();
            let name = self.name("a name for what is left")?;
            self.symbol(")")?;
            Some(Binding { name, position })
        } else {
            None
        };
        if rest.is_none() && *self.peek() != TokenKind::Symbol("{") {
            return Ok(None);
        }
        let body = self.block()?;
        Ok(Some(Handler { rest, body }))
    }

    /// Whether the tokens are `( name ) {`, the binding of a handler block.
    fn name_in_parentheses_follows(&self) -> bool {
        let kinds: Vec<_> = self.tokens[self.index..]
            .iter()
            .take(4)
            .map(|token| &token.kind)
            .collect();
        matches!(
            kinds.as_slice(),
            [
                TokenKind::Symbol("("),
                TokenKind::Name(_),
                TokenKind::Symbol(")"),
                TokenKind::Symbol("{")
            ]
        )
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
        let first_is_type = name.starts_with(|c: char| c.is_ascii_uppercase());
        let args = self.expression_type_args(first_is_type);
        let callee = if self.eat(&TokenKind::Symbol("::")) {
            let second = self.name("a name after `::`")?;
            let second_is_type = second.starts_with(|c: char| c.is_ascii_uppercase());
            let second_args = self.expression_type_args(second_is_type);
            if self.eat(&TokenKind::Symbol("::")) {
                let third = self.name("a variant name after `::`")?;
                let path = VariantPath {
                    module: Some(name),
                    enum_name: second,
                    args: second_args,
                    name: third,
                };
                return self.variant(path, position);
            }
            // modules are lowercase and enums start with a capital
            if first_is_type {
                let path = VariantPath {
                    module: None,
                    enum_name: name,
                    args,
                    name: second,
                };
                return self.variant(path, position);
            }
            let module = Some(name);
            let name = second;
            if self.starts_struct_literal(&name) {
                return self.struct_literal(module, name, second_args, position);
            }
            Callee {
                module,
                name,
                args: second_args,
            }
        } else if *self.peek() == TokenKind::Symbol("(") {
            Callee {
                module: None,
                name,
                args,
            }
        } else if self.starts_struct_literal(&name) {
            return self.struct_literal(None, name, args, position);
        } else if args.is_empty() {
            return Ok(Expr {
                kind: ExprKind::Name(name),
                position,
            });
        } else {
            return Err(self.expected("`(`, `{` or `::` after the type arguments"));
        };
        let args = self.list_with_literals(Self::expr)?;
        Ok(Expr {
            kind: ExprKind::Call(callee, args),
            position,
        })
    }

    /// The rest of `Shape::Circle(1.5)`, after the path.
    fn variant(&mut self, path: VariantPath, position: Position) -> Result<Expr> {
        let args = if *self.peek() == TokenKind::Symbol("(") {
            Some(self.list_with_literals(Self::expr)?)
        } else {
            None
        };
        Ok(Expr {
            kind: ExprKind::Variant(VariantLiteral { path, args }),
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
        args: Box<[TypeName]>,
        position: Position,
    ) -> Result<Expr> {
        let before = mem::replace(&mut self.struct_literals, true);
        let fields = self.nested(Self::field_inits);
        self.struct_literals = before;
        Ok(Expr {
            kind: ExprKind::Struct(StructLiteral {
                module,
                name,
                args,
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
        let module = parse(&tokens("proc f() @i32 { return 1 + 2 * 3; }")).unwrap();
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

    #[test]
    fn an_enum_a_match_and_an_is_are_read() {
        let source = "enum Shape { Circle(@i32), Rect(@i32, @i32), Empty }
            proc f(a: &Shape) {
                if a is Shape::Circle(r) { } else { }
                match a { Shape::Rect(w, _) => return, shapes::Shape::Empty => { } }
            }";
        let module = parse(&tokens(source)).unwrap();
        let counts: Vec<_> = module.enums[0]
            .variants
            .iter()
            .map(|variant| variant.data.len())
            .collect();
        assert_eq!(counts, [1, 2, 0], "the data of each variant");
        let ProcBody::Gruv(body) = &module.procs[0].body else {
            panic!("the proc is written in Gruv");
        };
        assert!(matches!(body[0].kind, StmtKind::IfIs { .. }), "an `is`");
        let StmtKind::Match { arms, .. } = &body[1].kind else {
            panic!("a match")
        };
        assert_eq!(arms[1].pattern.path.module.as_deref(), Some("shapes"));
        assert_eq!(
            arms[0].body.len(),
            1,
            "an arm without braces is one statement"
        );
    }

    /// The value of the first `let` of the first proc.
    fn first_let_value(module: &Module) -> &Expr {
        let ProcBody::Gruv(body) = &module.procs[0].body else {
            panic!("the proc is written in Gruv");
        };
        let StmtKind::Let { value, .. } = &body[0].kind else {
            panic!("a `let`");
        };
        value
    }

    #[test]
    fn a_question_mark_follows_a_call_and_may_be_followed_by_more() {
        let module = parse(&tokens("proc f() { let a = g(1)?.h(); }")).unwrap();
        let ExprKind::Method { receiver, name, .. } = &first_let_value(&module).kind else {
            panic!("a method call on the result of `?`");
        };
        assert_eq!(&**name, "h");
        assert!(
            matches!(&receiver.kind, ExprKind::Try(node) if node.handler.is_none()),
            "`?` alone has no handler"
        );
    }

    #[test]
    fn a_handler_block_has_a_name_for_the_failure_or_none() {
        let module = parse(&tokens(
            "proc f() { let a = g()? { out 1; }; let b = g()? (e) { out e; }; }",
        ))
        .unwrap();
        let ProcBody::Gruv(body) = &module.procs[0].body else {
            panic!("the proc is written in Gruv");
        };
        let handlers: Vec<Option<&str>> = body
            .iter()
            .map(|stmt| {
                let StmtKind::Let { value, .. } = &stmt.kind else {
                    panic!("a `let`");
                };
                let ExprKind::Try(node) = &value.kind else {
                    panic!("a `?`");
                };
                let handler = node.handler.as_ref().expect("a handler block");
                assert!(
                    matches!(handler.body[0].kind, StmtKind::Out(_)),
                    "`out` is a statement"
                );
                handler.rest.as_ref().map(|rest| &*rest.name)
            })
            .collect();
        assert_eq!(handlers, [None, Some("e")], "the names of the failure");
    }

    #[test]
    fn the_brace_after_a_question_mark_in_a_condition_is_the_body() {
        let module = parse(&tokens(
            "proc f() { if g()? { return; } while (g()? { out true; }) { } }",
        ))
        .unwrap();
        let ProcBody::Gruv(body) = &module.procs[0].body else {
            panic!("the proc is written in Gruv");
        };
        let StmtKind::If {
            condition, then, ..
        } = &body[0].kind
        else {
            panic!("an `if`");
        };
        assert!(
            matches!(&condition.kind, ExprKind::Try(node) if node.handler.is_none()),
            "no handler: the brace is the body"
        );
        assert_eq!(then.len(), 1, "the body is the `return`");
        let StmtKind::While { condition, .. } = &body[1].kind else {
            panic!("a `while`");
        };
        assert!(
            matches!(&condition.kind, ExprKind::Try(node) if node.handler.is_some()),
            "in parentheses the brace is a handler"
        );
    }

    #[test]
    fn out_is_a_statement_only_before_a_value() {
        let module = parse(&tokens(
            "proc f() { let mut out = 1; out = 2; out += out; }",
        ))
        .unwrap();
        let ProcBody::Gruv(body) = &module.procs[0].body else {
            panic!("the proc is written in Gruv");
        };
        assert!(
            body.iter()
                .all(|stmt| !matches!(stmt.kind, StmtKind::Out(_))),
            "a variable called `out` is still a variable"
        );
    }

    #[test]
    fn a_variant_value_is_told_from_a_module_call() {
        let module = parse(&tokens("proc f() { a::g(); A::B(1); a::A::B; }")).unwrap();
        let ProcBody::Gruv(body) = &module.procs[0].body else {
            panic!("the proc is written in Gruv");
        };
        let kinds: Vec<bool> = body
            .iter()
            .map(|stmt| matches!(&stmt.kind, StmtKind::Expr(expr) if matches!(expr.kind, ExprKind::Variant(_))))
            .collect();
        assert_eq!(
            kinds,
            [false, true, true],
            "only the capitalized path is a variant"
        );
    }
}
