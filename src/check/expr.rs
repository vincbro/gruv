use super::{
    Checker, Error, Result,
    call::MethodCall,
    declare::{self, Bindings},
    ir::{self, Plain, Type},
    place,
    variable::Access,
};
use crate::ast::{self, BinaryOp, ExprKind, Position, UnaryOp};

/// Whether the type of `expr` is decided by its surroundings, as with `1` or `2 + 3`.
fn is_untyped(expr: &ast::Expr) -> bool {
    match &expr.kind {
        ExprKind::Integer(_) | ExprKind::Float(_) => true,
        ExprKind::Unary(UnaryOp::Negate, operand) => is_untyped(operand),
        ExprKind::Binary(_, left, right) => is_untyped(left) && is_untyped(right),
        _ => false,
    }
}

pub(super) fn operand_fits(op: BinaryOp, ty: Type) -> bool {
    match op {
        BinaryOp::And | BinaryOp::Or => ty == Type::Bool,
        // what `==` means on a struct is undecided
        BinaryOp::Equal | BinaryOp::NotEqual => !matches!(ty, Type::Struct(_) | Type::Enum(_)),
        BinaryOp::WrappingAdd | BinaryOp::Remainder => ty.is_integer(),
        _ => ty.is_integer() || ty.is_float(),
    }
}

impl Checker<'_> {
    fn integer(&self, value: i128, expected: Option<Type>, position: Position) -> Result<ir::Expr> {
        let ty = expected.unwrap_or(Type::I32);
        let Some((min, max)) = ty.range() else {
            return Err(Error::Mismatch {
                position,
                expected: self.name_of(ty),
                found: "integer".to_owned(),
            });
        };
        if value < min || value > max {
            return Err(Error::OutOfRange {
                position,
                value,
                ty: self.name_of(ty),
            });
        }
        Ok(ir::Expr {
            kind: ir::ExprKind::Integer(value),
            ty: Some(ty),
            position,
        })
    }

    fn float(&self, value: f64, expected: Option<Type>, position: Position) -> Result<ir::Expr> {
        let ty = expected.unwrap_or(Type::F64);
        if !ty.is_float() {
            return Err(Error::Mismatch {
                position,
                expected: self.name_of(ty),
                found: "float".to_owned(),
            });
        }
        Ok(ir::Expr {
            kind: ir::ExprKind::Float(value),
            ty: Some(ty),
            position,
        })
    }

    /// Checks an expression that must produce a value, of type `expected` if given.
    pub(super) fn expr(&mut self, expr: &ast::Expr, expected: Option<Type>) -> Result<ir::Expr> {
        let position = expr.position;
        match &expr.kind {
            ExprKind::Integer(value) => self.integer((*value).into(), expected, position),
            ExprKind::Float(value) => self.float(*value, expected, position),
            ExprKind::Bool(value) => {
                let ty = Some(self.expect(Type::Bool, expected, position)?);
                Ok(ir::Expr {
                    kind: ir::ExprKind::Bool(*value),
                    ty,
                    position,
                })
            }
            ExprKind::Name(_) | ExprKind::Field(..) => {
                let info = self.place(expr)?;
                if info.forward && info.fields.is_empty() {
                    // a bare type parameter is passed on by its name, which gives it away
                    let moved = self.take(&info, expr, position)?;
                    self.expect(info.ty, expected, position)?;
                    return Ok(moved);
                }
                if matches!(info.ty, Type::Frozen(_)) {
                    // a frozen value is passed by its name, as often as you like
                    self.expect(info.ty, expected, position)?;
                    return Ok(Self::read(&info, position));
                }
                Err(Error::NeedsMode {
                    position,
                    text: place::text(expr),
                    ty: self.name_of(info.ty),
                })
            }
            ExprKind::Call(callee, args) => {
                let call = self.call(callee, args, expected, position)?;
                self.call_value(call, &callee.name, expected, position)
            }
            ExprKind::Method {
                receiver,
                name,
                args,
            } => {
                let method = MethodCall {
                    receiver,
                    name,
                    args,
                    position,
                };
                let call = self.method(&method, false, expected)?;
                self.call_value(call, name, expected, position)
            }
            ExprKind::Struct(literal) => self.struct_literal(literal, expected, position),
            ExprKind::Variant(literal) => self.variant_literal(literal, expected, position),
            ExprKind::Borrow { .. } => Err(Error::BorrowPlacement(position)),
            ExprKind::Try(node) => self.try_expr(node, None, expected, position),
            ExprKind::Move { inner, mutable } => {
                if let ExprKind::Try(node) = &inner.kind {
                    return self.try_expr(node, Some(*mutable), expected, position);
                }
                if let Some(method) = MethodCall::of(inner) {
                    let call = self.consuming_method(&method, *mutable, expected)?;
                    return self.call_value(call, method.name, expected, position);
                }
                let info = self.place(inner)?;
                let moved = self.take(&info, inner, position)?;
                self.expect(info.ty, expected, position)?;
                Ok(moved)
            }
            ExprKind::Freeze(inner) => self.freeze(inner, expected, position),
            ExprKind::Str(_) => Err(Error::StringNeedsBorrow(position)),
            ExprKind::Unary(op, operand) => self.unary(*op, operand, expected, position),
            ExprKind::Binary(op, left, right) => self.binary(*op, left, right, expected, position),
        }
    }

    /// Checks an operand of an operator or a condition. A variable or a field is read in
    /// place there, without moving or copying it.
    pub(super) fn operand(&mut self, expr: &ast::Expr, expected: Option<Type>) -> Result<ir::Expr> {
        if !matches!(expr.kind, ExprKind::Name(_) | ExprKind::Field(..)) {
            let value = self.expr(expr, expected)?;
            // an operator reads its operand and takes no duty to free a temporary
            if value.ty.is_some_and(|ty| self.module.declarations.owes(ty)) {
                let what = "this operand".to_owned();
                return Err(Error::DropsOwner(expr.position, what.into()));
            }
            return Ok(value);
        }
        let info = self.place(expr)?;
        if matches!(info.ty, Type::Struct(_) | Type::Enum(_)) {
            return Err(Error::NeedsMode {
                position: expr.position,
                text: place::text(expr),
                ty: self.name_of(info.ty),
            });
        }
        // a number read out of a frozen value is a plain number, which is a copy of it
        let ty = match info.ty {
            Type::Frozen(Plain::Struct(_) | Plain::Enum(_)) => info.ty,
            other => other.thaw(),
        };
        self.expect(ty, expected, expr.position)?;
        let mut read = Self::read(&info, expr.position);
        read.ty = Some(ty);
        Ok(read)
    }

    /// `#inner`: gives up an owned variable, or takes a fresh value, of pure data.
    fn freeze(
        &mut self,
        inner: &ast::Expr,
        expected: Option<Type>,
        position: Position,
    ) -> Result<ir::Expr> {
        let declarations = self.module.declarations;
        let mut frozen = if let ExprKind::Name(_) | ExprKind::Field(..) = inner.kind {
            let info = self.place(inner)?;
            if !matches!(info.access, Access::Owned { .. }) || !info.fields.is_empty() {
                let text = format!("`{}`", place::text(inner));
                return Err(Error::FreezeNeedsOwner(position, text));
            }
            let ty = declarations.frozen(info.ty, position)?;
            self.ensure_unlocked(&info.local, position)?;
            self.graph.move_of(&info.local, position);
            self.check_invariants();
            let mut read = Self::read(&info, position);
            read.ty = Some(ty);
            read
        } else {
            let value = self.expr(inner, expected.map(Type::thaw))?;
            let ty = value
                .ty
                .expect("`expr` only returns expressions that have a value");
            if matches!(ty, Type::Frozen(_)) {
                return Err(Error::FreezeNeedsOwner(
                    position,
                    "a frozen value".to_owned(),
                ));
            }
            let mut frozen = value;
            frozen.ty = Some(declarations.frozen(ty, position)?);
            frozen
        };
        frozen.position = position;
        let ty = frozen.ty.expect("a frozen value has a type");
        self.expect(ty, expected, position)?;
        Ok(frozen)
    }

    /// The value of a call, which has to exist and be of the type `expected`.
    fn call_value(
        &self,
        call: ir::Expr,
        name: &str,
        expected: Option<Type>,
        position: Position,
    ) -> Result<ir::Expr> {
        let ty = call
            .ty
            .ok_or_else(|| Error::NoValue(position, name.into()))?;
        self.expect(ty, expected, position)?;
        Ok(call)
    }

    fn struct_literal(
        &mut self,
        literal: &ast::StructLiteral,
        expected: Option<Type>,
        position: Position,
    ) -> Result<ir::Expr> {
        let module = self.module;
        let declarations = module.declarations;
        let found = declarations.resolve_struct(
            self.scope(),
            literal.module.as_deref(),
            &literal.name,
            position,
        )?;
        let (id, bindings, template) = match found {
            declare::StructRef::Plain(id) => {
                if !literal.args.is_empty() {
                    return Err(Error::TypeArgCount {
                        position,
                        name: literal.name.clone(),
                        expected: 0,
                        found: literal.args.len(),
                    });
                }
                (Some(id), Bindings::new(&[]), None)
            }
            declare::StructRef::Template(index) => {
                let (placeholders, own) = declarations.struct_template_self(index);
                let mut bindings = Bindings::new(placeholders);
                self.bind_written(&mut bindings, &literal.args, &literal.name, position)?;
                declarations.bind_expected(expected, index, &mut bindings);
                let Type::Struct(own) = own else {
                    unreachable!("the type of a generic struct is a struct")
                };
                (None, bindings, Some((index, own)))
            }
        };
        let mut bindings = bindings;
        let shape = match (id, template) {
            (Some(id), _) | (None, Some((_, id))) => declarations.struct_def(id),
            (None, None) => unreachable!("a struct is plain or generic"),
        };
        if let Some(id) = id {
            self.expect(Type::Struct(id), expected, position)?;
        }
        if !shape.open && *shape.module != *module.name {
            return Err(Error::PrivateConstruction {
                position,
                name: shape.name.clone(),
                module: shape.module.clone(),
            });
        }
        let mut values: Vec<(Box<str>, ir::Expr)> = Vec::with_capacity(literal.fields.len());
        let mut moves = Vec::with_capacity(literal.fields.len());
        for init in &literal.fields {
            let field = shape.field(&init.name).ok_or_else(|| Error::UnknownField {
                position: init.position,
                name: shape.name.clone(),
                field: init.name.clone(),
            })?;
            if values.iter().any(|(name, _)| *name == init.name) {
                return Err(Error::FieldSetTwice(init.position, init.name.clone()));
            }
            let mark = self.graph.mark();
            let wanted = self.worked_out(field.ty, &bindings, position)?;
            let value = self.expr(&init.value, wanted)?;
            if let Some(found) = value.ty
                && !declarations.unify(field.ty, found, &mut bindings)
            {
                return Err(Error::Mismatch {
                    position: value.position,
                    expected: self.name_of(wanted.unwrap_or(field.ty)),
                    found: self.name_of(found),
                });
            }
            moves.push(self.graph.moved_since(mark));
            values.push((init.name.clone(), value));
        }
        let id = match (id, template) {
            (Some(id), _) => id,
            (None, Some((index, _))) => {
                declarations.struct_for(self.scope(), index, &bindings, &literal.name, position)?
            }
            (None, None) => unreachable!("a struct is plain or generic"),
        };
        let ty = Type::Struct(id);
        self.expect(ty, expected, position)?;
        let definition = declarations.struct_def(id);
        if let Some(missing) = definition
            .fields
            .iter()
            .find(|field| !values.iter().any(|(name, _)| *name == field.name))
        {
            return Err(Error::MissingField(
                position,
                definition.name.clone(),
                missing.name.clone(),
            ));
        }
        let operands: Vec<&ir::Expr> = values.iter().map(|(_, value)| value).collect();
        self.reject_ambiguous_moves(&operands, &moves, position)?;
        Ok(ir::Expr {
            kind: ir::ExprKind::Struct(id, values.into_iter().collect()),
            ty: Some(ty),
            position,
        })
    }

    fn unary(
        &mut self,
        op: UnaryOp,
        operand: &ast::Expr,
        expected: Option<Type>,
        position: Position,
    ) -> Result<ir::Expr> {
        // `-128` is one literal: 128 on its own would not fit in an i8
        if let (UnaryOp::Negate, ExprKind::Integer(value)) = (op, &operand.kind) {
            return self.integer(-i128::from(*value), expected, position);
        }
        let operand = match op {
            UnaryOp::Not => self.operand(operand, Some(Type::Bool))?,
            UnaryOp::Negate => self.operand(operand, expected)?,
        };
        let ty = operand
            .ty
            .expect("`expr` only returns expressions that have a value");
        self.expect(ty, expected, position)?;
        if op == UnaryOp::Negate && !(ty.is_integer() || ty.is_float()) {
            return Err(Error::InvalidOperand {
                position,
                op: "-",
                ty: self.name_of(ty),
            });
        }
        let kind = ir::ExprKind::Unary(op, Box::new(operand));
        Ok(ir::Expr {
            kind,
            ty: Some(ty),
            position,
        })
    }

    fn binary(
        &mut self,
        op: BinaryOp,
        left: &ast::Expr,
        right: &ast::Expr,
        expected: Option<Type>,
        position: Position,
    ) -> Result<ir::Expr> {
        let (hint, result) = match op {
            BinaryOp::And | BinaryOp::Or => (Some(Type::Bool), Some(Type::Bool)),
            BinaryOp::Equal
            | BinaryOp::NotEqual
            | BinaryOp::Less
            | BinaryOp::LessEqual
            | BinaryOp::Greater
            | BinaryOp::GreaterEqual => (None, Some(Type::Bool)),
            _ => (expected, None),
        };
        let before = self.graph.mark();
        // the side with a known type decides what a literal on the other side is
        let (left, right, moves) = if is_untyped(left) && !is_untyped(right) {
            let right = self.operand(right, hint)?;
            let right_moves = self.graph.moved_since(before);
            let left = self.operand(left, right.ty)?;
            (left, right, [Vec::new(), right_moves])
        } else {
            let left = self.operand(left, hint)?;
            let left_moves = self.graph.moved_since(before);
            let after_left = self.graph.current();
            let mid = self.graph.mark();
            // the right side of `&&` and `||` only runs on one of the paths
            let short_circuit = matches!(op, BinaryOp::And | BinaryOp::Or);
            if short_circuit {
                self.graph.branch(after_left);
            }
            let right = self.operand(right, left.ty)?;
            if short_circuit {
                let after_right = self.graph.current();
                self.graph.join(&[after_left, after_right]);
            }
            let right_moves = self.graph.moved_since(mid);
            (left, right, [left_moves, right_moves])
        };
        self.reject_ambiguous_moves(&[&left, &right], &moves, position)?;
        let operands = left
            .ty
            .expect("`expr` only returns expressions that have a value");
        if !operand_fits(op, operands) {
            return Err(Error::InvalidOperand {
                position,
                op: op.symbol(),
                ty: self.name_of(operands),
            });
        }
        let ty = Some(self.expect(result.unwrap_or(operands), expected, position)?);
        let kind = ir::ExprKind::Binary(op, Box::new(left), Box::new(right));
        Ok(ir::Expr { kind, ty, position })
    }
}
