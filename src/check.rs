mod declare;
mod error;
#[cfg(test)]
mod fuzz;
pub(crate) mod ir;

use std::{
    collections::{HashMap, HashSet},
    mem,
};

pub(crate) use declare::{Declarations, declare};
use declare::{ParamSig, Signature};
pub(crate) use error::{Error, Result};
use ir::{CType, Mode, Place, Type};

use crate::ast::{self, BinaryOp, Callee, ExprKind, Position, StmtKind, UnaryOp, Visibility};

/// Checks the bodies of the module called `name`.
///
/// # Panics
///
/// Panics if `declarations` does not hold `name` or one of the modules it imports.
pub(crate) fn procs(
    name: &str,
    module: &ast::Module,
    declarations: &Declarations,
) -> Result<Box<[ir::Proc]>> {
    let scope = ModuleScope {
        name,
        imports: &module.imports,
        declarations,
    };
    let mut procs = Vec::with_capacity(module.procs.len());
    for proc in &module.procs {
        procs.push(Checker::new(scope).proc(proc)?);
    }
    Ok(procs.into_iter().collect())
}

/// What code in one module can call and name.
#[derive(Clone, Copy)]
struct ModuleScope<'a> {
    name: &'a str,
    imports: &'a [ast::Import],
    declarations: &'a Declarations,
}

impl<'a> ModuleScope<'a> {
    fn resolve(self, callee: &Callee, position: Position) -> Result<(ir::ProcName, &'a Signature)> {
        let module = callee.module.as_deref().unwrap_or(self.name);
        let imported = self.imports.iter().any(|import| &*import.name == module);
        if module != self.name && !imported {
            return Err(Error::NotImported(position, module.into()));
        }
        let signature = self
            .declarations
            .proc_signature(module, &callee.name)
            .ok_or_else(|| Error::UnknownProc(position, callee.name.clone()))?;
        let (module, name): (Box<str>, _) = (module.into(), callee.name.clone());
        if signature.visibility == Visibility::Private && &*module != self.name {
            return Err(Error::Private {
                position,
                module,
                name,
            });
        }
        Ok((ir::ProcName { module, name }, signature))
    }
}

/// Whether every path through `body` ends in a `return`.
fn always_returns(body: &[ir::Stmt]) -> bool {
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

/// Whether the type of `expr` is decided by its surroundings, as with `1` or `2 + 3`.
fn is_untyped(expr: &ast::Expr) -> bool {
    match &expr.kind {
        ExprKind::Integer(_) | ExprKind::Float(_) => true,
        ExprKind::Unary(UnaryOp::Negate, operand) => is_untyped(operand),
        ExprKind::Binary(_, left, right) => is_untyped(left) && is_untyped(right),
        _ => false,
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
        ir::ExprKind::Call(_, args) => args.iter().any(|arg| uses(arg, local)),
        ir::ExprKind::Unary(_, operand) => uses(operand, local),
        ir::ExprKind::Binary(_, left, right) => uses(left, local) || uses(right, local),
    }
}

/// A variable as the user wrote it: `v3_total` is `total`.
fn written_name(local: &str) -> Box<str> {
    local.split_once('_').map_or(local, |(_, name)| name).into()
}

/// How a place is written in an error message.
fn text(expr: &ast::Expr) -> String {
    match &expr.kind {
        ExprKind::Name(name) => name.to_string(),
        ExprKind::Field(base, field) => format!("{}.{field}", text(base)),
        _ => "value".to_owned(),
    }
}

fn operand_fits(op: BinaryOp, ty: Type) -> bool {
    match op {
        BinaryOp::And | BinaryOp::Or => ty == Type::Bool,
        // what `==` means on a struct is undecided
        BinaryOp::Equal | BinaryOp::NotEqual => !matches!(ty, Type::Struct(_)),
        BinaryOp::WrappingAdd | BinaryOp::Remainder => ty.is_integer(),
        _ => ty.is_integer() || ty.is_float(),
    }
}

/// How a variable holds its value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Owned {
        writable: bool,
    },
    /// A `&` parameter.
    Ref,
    /// A `&mut` parameter.
    RefMut,
}

impl Access {
    fn of(mode: Mode) -> Self {
        match mode {
            Mode::Own => Self::Owned { writable: false },
            Mode::OwnMut => Self::Owned { writable: true },
            Mode::Ref => Self::Ref,
            Mode::RefMut => Self::RefMut,
        }
    }
}

#[derive(Clone)]
struct Variable {
    local: Box<str>,
    ty: Type,
    access: Access,
    /// Declared with `let mut`, so it can be assigned a new value.
    reassignable: bool,
}

/// A variable or a field, with what the checker needs to know about writing to it.
struct PlaceInfo {
    local: Box<str>,
    through_pointer: bool,
    fields: Vec<Box<str>>,
    ty: Type,
    access: Access,
    /// The first field on the way that is not `mut`: the struct and the field.
    frozen: Option<(Box<str>, Box<str>)>,
}

impl PlaceInfo {
    fn to_place(&self) -> Place {
        Place {
            local: self.local.clone(),
            through_pointer: self.through_pointer,
            fields: self.fields.iter().cloned().collect(),
        }
    }

    fn root_writable(&self) -> bool {
        matches!(
            self.access,
            Access::Owned { writable: true } | Access::RefMut
        )
    }
}

/// A method call, `receiver.name(args)`, taken apart.
#[derive(Clone, Copy)]
struct MethodCall<'e> {
    receiver: &'e ast::Expr,
    name: &'e str,
    args: &'e [ast::Expr],
    position: Position,
}

impl<'e> MethodCall<'e> {
    fn of(expr: &'e ast::Expr) -> Option<Self> {
        let ExprKind::Method {
            receiver,
            name,
            args,
        } = &expr.kind
        else {
            return None;
        };
        Some(Self {
            receiver,
            name,
            args,
            position: expr.position,
        })
    }

    /// A method call written with `@` in front, and whether it was `@mut`.
    fn consumed(expr: &'e ast::Expr) -> Option<(Self, bool)> {
        let ExprKind::Move { inner, mutable } = &expr.kind else {
            return None;
        };
        Some((Self::of(inner)?, *mutable))
    }
}

/// What a `let` allows to be done with what it declares.
#[derive(Clone, Copy)]
struct Binding {
    /// `let mut x`: `x` can be assigned a new value.
    reassignable: bool,
    /// `let x = mut value`: the value can be written to.
    writable: bool,
}

/// What a call's argument comes from.
enum Source<'e> {
    Written(&'e ast::Expr),
    /// The value before the `.` of a method call.
    Receiver {
        expr: &'e ast::Expr,
        consuming: bool,
        method: &'e str,
    },
}

/// The variables that were moved when each `break` and `continue` of a loop ran.
#[derive(Default)]
struct LoopFrame {
    breaks: Vec<HashSet<Box<str>>>,
    continues: Vec<HashSet<Box<str>>>,
}

/// Checks one proc.
///
/// Invariants: there is always at least one scope, and every `local` name is unique
/// within the proc and starts with `v`, so shadowing in Gruv never becomes shadowing
/// in C and a local can never have the C name of a proc, which starts with `g_`.
/// `moved` only holds locals that were declared, and `loops` is empty outside a loop.
struct Checker<'a> {
    module: ModuleScope<'a>,
    scopes: Vec<HashMap<Box<str>, Variable>>,
    locals: usize,
    loops: Vec<LoopFrame>,
    /// The locals that have been moved on some path that reaches the current statement.
    moved: HashSet<Box<str>>,
    returns: Option<Type>,
}

impl<'a> Checker<'a> {
    fn new(module: ModuleScope<'a>) -> Self {
        Self {
            module,
            scopes: vec![HashMap::new()],
            locals: 0,
            loops: Vec::new(),
            moved: HashSet::new(),
            returns: None,
        }
    }

    fn proc(mut self, proc: &ast::Proc) -> Result<ir::Proc> {
        let signature = self
            .module
            .declarations
            .proc_signature(self.module.name, &proc.name)
            .expect("the declarations hold every proc of the module");
        self.returns = signature.returns;
        let mut params = Vec::with_capacity(proc.params.len());
        for (param, declared) in proc.params.iter().zip(signature.params.iter()) {
            if self.scope_mut().contains_key(&param.name) {
                return Err(Error::DuplicateParam(param.ty.position, param.name.clone()));
            }
            let local = self.declare(&param.name, declared.ty, Access::of(declared.mode), false);
            params.push(ir::Param {
                local,
                ty: declared.ty,
                mode: declared.mode,
            });
        }
        let statements = match &proc.body {
            ast::ProcBody::Gruv(statements) => statements,
            ast::ProcBody::Raw(text) => return self.raw_proc(proc, params, text),
        };
        let body = self.block(statements)?;
        assert!(
            self.loops.is_empty(),
            "every loop frame is popped when its loop ends"
        );
        if self.returns.is_some() && !always_returns(&body) {
            return Err(Error::MissingReturn(proc.position, proc.name.clone()));
        }
        let checked = ir::Proc {
            visibility: proc.visibility,
            name: proc.name.clone(),
            params: params.into_iter().collect(),
            returns: self.returns,
            body: ir::Body::Gruv(body),
        };
        Ok(checked)
    }

    /// A `raw proc`: its C text is kept as written, and its parameters keep their names.
    fn raw_proc(
        &self,
        proc: &ast::Proc,
        mut params: Vec<ir::Param>,
        text: &ast::RawText,
    ) -> Result<ir::Proc> {
        for (param, written) in params.iter_mut().zip(&proc.params) {
            if ir::is_c_keyword(&written.name) {
                let position = written.ty.position;
                return Err(Error::CKeywordParam(position, written.name.clone()));
            }
            param.local = written.name.clone();
        }
        Ok(ir::Proc {
            visibility: proc.visibility,
            name: proc.name.clone(),
            params: params.into_iter().collect(),
            returns: self.returns,
            body: ir::Body::Raw(text.clone()),
        })
    }

    /// Declares `name` in the innermost scope and returns its unique name.
    fn declare(&mut self, name: &str, ty: Type, access: Access, reassignable: bool) -> Box<str> {
        let local = self.fresh_local(name);
        self.bind(name, &local, ty, access, reassignable);
        local
    }

    /// Makes the unique name for a local, which is not visible yet.
    fn fresh_local(&mut self, name: &str) -> Box<str> {
        let local = format!("v{}_{name}", self.locals).into();
        self.locals += 1;
        local
    }

    fn bind(&mut self, name: &str, local: &str, ty: Type, access: Access, reassignable: bool) {
        let variable = Variable {
            local: local.into(),
            ty,
            access,
            reassignable,
        };
        self.scope_mut().insert(name.into(), variable);
        self.check_invariants();
    }

    fn scope_mut(&mut self) -> &mut HashMap<Box<str>, Variable> {
        self.scopes
            .last_mut()
            .expect("a checker always has a scope")
    }

    fn lookup(&self, name: &str, position: Position) -> Result<Variable> {
        let found = self.scopes.iter().rev().find_map(|scope| scope.get(name));
        found
            .cloned()
            .ok_or_else(|| Error::UnknownVariable(position, name.into()))
    }

    fn innermost_loop(&mut self) -> &mut LoopFrame {
        self.loops
            .last_mut()
            .expect("`break` and `continue` are only checked inside a loop")
    }

    fn name_of(&self, ty: Type) -> String {
        self.module.declarations.name_of(ty)
    }

    fn expect(&self, found: Type, expected: Option<Type>, position: Position) -> Result<Type> {
        match expected {
            Some(expected) if expected != found => Err(Error::Mismatch {
                position,
                expected: self.name_of(expected),
                found: self.name_of(found),
            }),
            _ => Ok(found),
        }
    }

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

    fn block(&mut self, stmts: &[ast::Stmt]) -> Result<Box<[ir::Stmt]>> {
        self.scopes.push(HashMap::new());
        let checked = stmts.iter().map(|stmt| self.stmt(stmt)).collect();
        self.scopes.pop();
        self.check_invariants();
        checked
    }

    fn stmt(&mut self, stmt: &ast::Stmt) -> Result<ir::Stmt> {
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
            StmtKind::While {
                condition,
                step,
                body,
            } => self.while_stmt(condition, step.as_deref(), body, position)?,
            StmtKind::Break | StmtKind::Continue if self.loops.is_empty() => {
                return Err(Error::OutsideLoop(position));
            }
            StmtKind::Break => {
                let moved = self.moved.clone();
                self.innermost_loop().breaks.push(moved);
                ir::Stmt::Break
            }
            StmtKind::Continue => {
                let moved = self.moved.clone();
                self.innermost_loop().continues.push(moved);
                ir::Stmt::Continue
            }
            StmtKind::Return(value) => self.return_stmt(value.as_ref(), position)?,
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
                if annotation.modifier != ast::Modifier::Bare {
                    return Err(Error::LocalModifier(annotation.position));
                }
                let module = self.module;
                module
                    .declarations
                    .resolve_type(module.name, module.imports, annotation)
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
        let local = self.declare(name, ty, Access::Owned { writable }, binding.reassignable);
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
            let module = self.module;
            let ty = module
                .declarations
                .resolve_type(module.name, module.imports, annotation)?;
            let borrow = ast::Modifier::Borrow { mutable: false };
            if ty != Type::CType(CType::Char) || annotation.modifier != borrow {
                return Err(Error::StringType(position));
            }
        }
        if self.scope_mut().contains_key(name) {
            return Err(Error::DuplicateVariable(position, name.into()));
        }
        let ty = Type::CType(CType::Char);
        let local = self.declare(name, ty, Access::Ref, false);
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
            if !matches!(variable.access, Access::Owned { .. }) {
                return Err(Error::AssignBorrow(position, name.clone()));
            }
            if !variable.reassignable {
                return Err(Error::NotMutable(position, name.clone()));
            }
            if op.is_some() && self.moved.contains(&variable.local) {
                return Err(Error::UseAfterMove(position, name.clone()));
            }
            let place = Place {
                local: variable.local.clone(),
                through_pointer: false,
                fields: Box::default(),
            };
            (place, variable.ty, Some(variable.local))
        } else {
            let info = self.place(target)?;
            Self::require_writable(&info, target.position)?;
            (info.to_place(), info.ty, None)
        };
        let mut value = if op.is_some() {
            self.operand(value, Some(ty))?
        } else {
            self.expr(value, Some(ty))?
        };
        if let Some(op) = op {
            if !operand_fits(op, ty) {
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
            self.moved.remove(&local);
        }
        Ok(ir::Stmt::Assign {
            target: place,
            value,
        })
    }

    fn expr_stmt(&mut self, expr: &ast::Expr) -> Result<ir::Stmt> {
        let call = if let ExprKind::Call(callee, args) = &expr.kind {
            self.call(callee, args, expr.position)?
        } else if let Some(method) = MethodCall::of(expr) {
            self.method(&method, false)?
        } else if let Some((method, mutable)) = MethodCall::consumed(expr) {
            self.consuming_method(&method, mutable)?
        } else {
            return Err(Error::UnusedExpression(expr.position));
        };
        Ok(ir::Stmt::Expr(call))
    }

    fn if_stmt(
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

    fn while_stmt(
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
            return Err(Error::MovedInLoop(position, written_name(local)));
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

    fn return_stmt(&mut self, value: Option<&ast::Expr>, position: Position) -> Result<ir::Stmt> {
        match (value, self.returns) {
            (None, None) => Ok(ir::Stmt::Return(None)),
            (Some(value), Some(ty)) => Ok(ir::Stmt::Return(Some(self.expr(value, Some(ty))?))),
            (Some(_), None) => Err(Error::UnexpectedReturnValue(position)),
            (None, Some(ty)) => Err(Error::Mismatch {
                position,
                expected: self.name_of(ty),
                found: "nothing".to_owned(),
            }),
        }
    }

    /// Finds the variable or field `expr` names. The variable must not have been moved.
    fn place(&self, expr: &ast::Expr) -> Result<PlaceInfo> {
        let position = expr.position;
        match &expr.kind {
            ExprKind::Name(name) => {
                let variable = self.lookup(name, position)?;
                if self.moved.contains(&variable.local) {
                    return Err(Error::UseAfterMove(position, name.clone()));
                }
                Ok(PlaceInfo {
                    through_pointer: matches!(variable.access, Access::Ref | Access::RefMut),
                    local: variable.local,
                    fields: Vec::new(),
                    ty: variable.ty,
                    access: variable.access,
                    frozen: None,
                })
            }
            ExprKind::Field(base, field) => {
                let mut info = self.place(base)?;
                let Type::Struct(id) = info.ty else {
                    return Err(Error::NoFields(
                        position,
                        text(base).into(),
                        self.name_of(info.ty),
                    ));
                };
                let declarations = self.module.declarations;
                let definition = declarations.struct_def(id);
                let found = definition.field(field).ok_or_else(|| Error::UnknownField {
                    position,
                    name: definition.name.clone(),
                    field: field.clone(),
                })?;
                if !definition.open && *definition.module != *self.module.name {
                    return Err(Error::PrivateField {
                        position,
                        name: definition.name.clone(),
                        field: field.clone(),
                        module: definition.module.clone(),
                    });
                }
                if !found.mutable && info.frozen.is_none() {
                    info.frozen = Some((definition.name.clone(), field.clone()));
                }
                info.fields.push(field.clone());
                info.ty = found.ty;
                Ok(info)
            }
            _ => Err(Error::NotAPlace(position)),
        }
    }

    fn require_writable(info: &PlaceInfo, position: Position) -> Result<()> {
        if !info.root_writable() {
            return Err(Error::NotWritable(
                position,
                written_name(&info.local).into(),
            ));
        }
        match &info.frozen {
            Some((name, field)) => Err(Error::FieldNotMutable {
                position,
                name: name.clone(),
                field: field.clone(),
            }),
            None => Ok(()),
        }
    }

    fn read(info: &PlaceInfo, position: Position) -> ir::Expr {
        ir::Expr {
            kind: ir::ExprKind::Place(info.to_place()),
            ty: Some(info.ty),
            position,
        }
    }

    /// Checks an expression that must produce a value, of type `expected` if given.
    fn expr(&mut self, expr: &ast::Expr, expected: Option<Type>) -> Result<ir::Expr> {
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
                Err(Error::NeedsMode {
                    position,
                    text: text(expr),
                    ty: self.name_of(info.ty),
                })
            }
            ExprKind::Call(callee, args) => {
                let call = self.call(callee, args, position)?;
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
                let call = self.method(&method, false)?;
                self.call_value(call, name, expected, position)
            }
            ExprKind::Struct(literal) => self.struct_literal(literal, expected, position),
            ExprKind::Borrow { .. } => Err(Error::BorrowPlacement(position)),
            ExprKind::Move { inner, mutable } => {
                if let Some(method) = MethodCall::of(inner) {
                    let call = self.consuming_method(&method, *mutable)?;
                    return self.call_value(call, method.name, expected, position);
                }
                let info = self.place(inner)?;
                let moved = self.take(&info, inner, position)?;
                self.expect(info.ty, expected, position)?;
                Ok(moved)
            }
            ExprKind::Str(_) => Err(Error::StringNeedsBorrow(position)),
            ExprKind::Unary(op, operand) => self.unary(*op, operand, expected, position),
            ExprKind::Binary(op, left, right) => self.binary(*op, left, right, expected, position),
        }
    }

    /// Checks an operand of an operator or a condition. A variable or a field is read in
    /// place there, without moving or copying it.
    fn operand(&mut self, expr: &ast::Expr, expected: Option<Type>) -> Result<ir::Expr> {
        if !matches!(expr.kind, ExprKind::Name(_) | ExprKind::Field(..)) {
            return self.expr(expr, expected);
        }
        let info = self.place(expr)?;
        if let Type::Struct(_) = info.ty {
            return Err(Error::NeedsMode {
                position: expr.position,
                text: text(expr),
                ty: self.name_of(info.ty),
            });
        }
        self.expect(info.ty, expected, expr.position)?;
        Ok(Self::read(&info, expr.position))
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

    /// Moves the value out of the variable `info` names, which is written as `written`.
    fn take(
        &mut self,
        info: &PlaceInfo,
        written: &ast::Expr,
        position: Position,
    ) -> Result<ir::Expr> {
        if !info.fields.is_empty() {
            return Err(Error::MoveField(written.position));
        }
        if !matches!(info.access, Access::Owned { .. }) {
            return Err(Error::MoveBorrow(written.position, text(written).into()));
        }
        self.moved.insert(info.local.clone());
        self.check_invariants();
        Ok(Self::read(info, position))
    }

    fn struct_literal(
        &mut self,
        literal: &ast::StructLiteral,
        expected: Option<Type>,
        position: Position,
    ) -> Result<ir::Expr> {
        let module = self.module;
        let written = ast::TypeName {
            modifier: ast::Modifier::Bare,
            pointer: false,
            module: literal.module.clone(),
            name: literal.name.clone(),
            position,
        };
        let ty = module
            .declarations
            .resolve_type(module.name, module.imports, &written)?;
        let Type::Struct(id) = ty else {
            return Err(Error::UnknownType(position, literal.name.clone()));
        };
        self.expect(ty, expected, position)?;
        let declarations = module.declarations;
        let definition = declarations.struct_def(id);
        if !definition.open && *definition.module != *module.name {
            return Err(Error::PrivateConstruction {
                position,
                name: definition.name.clone(),
                module: definition.module.clone(),
            });
        }
        let mut values: Vec<(Box<str>, ir::Expr)> = Vec::with_capacity(literal.fields.len());
        let mut moves = Vec::with_capacity(literal.fields.len());
        for init in &literal.fields {
            let field = definition
                .field(&init.name)
                .ok_or_else(|| Error::UnknownField {
                    position: init.position,
                    name: definition.name.clone(),
                    field: init.name.clone(),
                })?;
            if values.iter().any(|(name, _)| *name == init.name) {
                return Err(Error::FieldSetTwice(init.position, init.name.clone()));
            }
            let before = self.moved.clone();
            let value = self.expr(&init.value, Some(field.ty))?;
            moves.push(self.moves_since(&before));
            values.push((init.name.clone(), value));
        }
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
        Self::reject_ambiguous_moves(&operands, &moves, position)?;
        Ok(ir::Expr {
            kind: ir::ExprKind::Struct(id, values.into_iter().collect()),
            ty: Some(ty),
            position,
        })
    }

    fn moves_since(&self, before: &HashSet<Box<str>>) -> Vec<Box<str>> {
        self.moved.difference(before).cloned().collect()
    }

    /// C does not say in which order the operands of a call or an operator run, so a
    /// variable that one of them moves cannot be used by another.
    fn reject_ambiguous_moves(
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
            Some((_, local)) => Err(Error::MovedAndUsed(position, written_name(local))),
            None => Ok(()),
        }
    }

    fn call(
        &mut self,
        callee: &Callee,
        args: &[ast::Expr],
        position: Position,
    ) -> Result<ir::Expr> {
        let (target, signature) = self.module.resolve(callee, position)?;
        let sources: Vec<Source<'_>> = args.iter().map(Source::Written).collect();
        self.finish_call(target, signature, &sources, position)
    }

    fn finish_call(
        &mut self,
        target: ir::ProcName,
        signature: &Signature,
        sources: &[Source<'_>],
        position: Position,
    ) -> Result<ir::Expr> {
        let (expected, found) = (signature.params.len(), sources.len());
        if expected != found {
            return Err(Error::ArgumentCount {
                position,
                name: target.name,
                expected,
                found,
            });
        }
        let mut args = Vec::with_capacity(found);
        let mut moves = Vec::with_capacity(found);
        for (param, source) in signature.params.iter().zip(sources) {
            let before = self.moved.clone();
            args.push(self.argument(param, source)?);
            moves.push(self.moves_since(&before));
        }
        let operands: Vec<&ir::Expr> = args.iter().collect();
        Self::reject_ambiguous_moves(&operands, &moves, position)?;
        Ok(ir::Expr {
            kind: ir::ExprKind::Call(target, args.into_iter().collect()),
            ty: signature.returns,
            position,
        })
    }

    fn argument(&mut self, param: &ParamSig, source: &Source<'_>) -> Result<ir::Expr> {
        match (source, param.mode) {
            (Source::Written(arg), Mode::Own | Mode::OwnMut) => self.owned_argument(arg, param),
            (Source::Written(arg), Mode::Ref | Mode::RefMut) => self.borrowed_argument(arg, param),
            (
                Source::Receiver {
                    expr,
                    consuming,
                    method,
                },
                mode,
            ) => self.receiver_argument(expr, *consuming, method, mode),
        }
    }

    fn owned_argument(&mut self, arg: &ast::Expr, param: &ParamSig) -> Result<ir::Expr> {
        let wants_write = param.mode == Mode::OwnMut;
        if let ExprKind::Move { mutable, .. } = &arg.kind
            && *mutable != wants_write
        {
            let wanted = if wants_write { "@mut" } else { "@" };
            return Err(Error::NeedsMove {
                position: arg.position,
                wanted,
            });
        }
        self.expr(arg, Some(param.ty))
    }

    fn borrowed_argument(&mut self, arg: &ast::Expr, param: &ParamSig) -> Result<ir::Expr> {
        let position = arg.position;
        let mutable = param.mode == Mode::RefMut;
        let (wanted, wanted_text) = if mutable {
            ("writable borrow", "&mut")
        } else {
            ("borrow", "&")
        };
        let needs_borrow = Error::NeedsBorrow {
            position,
            wanted,
            wanted_text,
        };
        let info = match &arg.kind {
            ExprKind::Borrow {
                inner,
                mutable: written,
            } => {
                if *written != mutable {
                    return Err(needs_borrow);
                }
                let info = self.place(inner)?;
                if mutable {
                    Self::require_writable(&info, position)?;
                }
                info
            }
            ExprKind::Str(text) if !mutable => {
                return self.string_argument(text, param, position);
            }
            ExprKind::Name(_) | ExprKind::Field(..) => {
                // a borrow that was passed in can be passed on as it is
                let info = self.place(arg)?;
                let same_kind = match info.access {
                    Access::Ref => !mutable,
                    Access::RefMut => mutable,
                    Access::Owned { .. } => false,
                };
                if !same_kind || !info.fields.is_empty() {
                    return Err(needs_borrow);
                }
                info
            }
            _ => return Err(needs_borrow),
        };
        self.expect(info.ty, Some(param.ty), position)?;
        Ok(ir::Expr {
            kind: ir::ExprKind::Borrow(info.to_place()),
            ty: Some(info.ty),
            position,
        })
    }

    fn string_argument(
        &self,
        text: &str,
        param: &ParamSig,
        position: Position,
    ) -> Result<ir::Expr> {
        let ty = Type::CType(CType::Char);
        self.expect(ty, Some(param.ty), position)?;
        Ok(ir::Expr {
            kind: ir::ExprKind::Str(text.into()),
            ty: Some(ty),
            position,
        })
    }

    fn receiver_argument(
        &mut self,
        receiver: &ast::Expr,
        consuming: bool,
        method: &str,
        mode: Mode,
    ) -> Result<ir::Expr> {
        let position = receiver.position;
        let info = self.place(receiver)?;
        match (mode, consuming) {
            (Mode::Own, true) => self.take(&info, receiver, position),
            (Mode::Own | Mode::OwnMut, false) => Err(Error::NeedsConsume(position, method.into())),
            (Mode::OwnMut, true) => Err(Error::ConsumeMut(position, method.into())),
            (Mode::Ref | Mode::RefMut, true) => Err(Error::NoConsume(position, method.into())),
            (Mode::Ref | Mode::RefMut, false) => {
                if mode == Mode::RefMut {
                    Self::require_writable(&info, position)?;
                }
                Ok(ir::Expr {
                    kind: ir::ExprKind::Borrow(info.to_place()),
                    ty: Some(info.ty),
                    position,
                })
            }
        }
    }

    fn consuming_method(&mut self, method: &MethodCall<'_>, mutable: bool) -> Result<ir::Expr> {
        if mutable {
            return Err(Error::ConsumeMut(method.position, method.name.into()));
        }
        self.method(method, true)
    }

    /// A method call: `value.name(args)`, or `value.copy()`.
    fn method(&mut self, call: &MethodCall<'_>, consuming: bool) -> Result<ir::Expr> {
        let MethodCall {
            receiver,
            name,
            args,
            position,
        } = *call;
        if name == "copy" {
            return self.copy(receiver, args, consuming, position);
        }
        let info = self.place(receiver)?;
        let Type::Struct(id) = info.ty else {
            return Err(Error::UnknownMethod(
                position,
                self.name_of(info.ty),
                name.into(),
            ));
        };
        let declarations = self.module.declarations;
        let definition = declarations.struct_def(id);
        let defined_in =
            (*definition.module != *self.module.name).then(|| definition.module.clone());
        let callee = Callee {
            module: defined_in,
            name: name.into(),
        };
        let unknown = || Error::UnknownMethod(position, definition.name.to_string(), name.into());
        let (target, signature) =
            self.module
                .resolve(&callee, position)
                .map_err(|error| match error {
                    Error::UnknownProc(..) => unknown(),
                    other => other,
                })?;
        if signature.params.first().map(|param| param.ty) != Some(info.ty) {
            return Err(unknown());
        }
        let mut sources = vec![Source::Receiver {
            expr: receiver,
            consuming,
            method: name,
        }];
        sources.extend(args.iter().map(Source::Written));
        self.finish_call(target, signature, &sources, position)
    }

    fn copy(
        &mut self,
        receiver: &ast::Expr,
        args: &[ast::Expr],
        consuming: bool,
        position: Position,
    ) -> Result<ir::Expr> {
        if consuming {
            return Err(Error::NoConsume(position, "copy".into()));
        }
        if !args.is_empty() {
            return Err(Error::CopyArguments(position));
        }
        let info = self.place(receiver)?;
        if let Type::Struct(id) = info.ty {
            let definition = self.module.declarations.struct_def(id);
            if !definition.copy {
                return Err(Error::NoCopy(position, definition.name.clone()));
            }
        }
        Ok(Self::read(&info, position))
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
        let before = self.moved.clone();
        // the side with a known type decides what a literal on the other side is
        let (left, right, moves) = if is_untyped(left) && !is_untyped(right) {
            let right = self.operand(right, hint)?;
            let right_moves = self.moves_since(&before);
            let left = self.operand(left, right.ty)?;
            (left, right, [Vec::new(), right_moves])
        } else {
            let left = self.operand(left, hint)?;
            let left_moves = self.moves_since(&before);
            let mid = self.moved.clone();
            let right = self.operand(right, left.ty)?;
            let right_moves = self.moves_since(&mid);
            (left, right, [left_moves, right_moves])
        };
        Self::reject_ambiguous_moves(&[&left, &right], &moves, position)?;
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

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            !self.scopes.is_empty(),
            "a proc's outermost scope is never popped"
        );
        assert!(
            self.moved.iter().all(|local| self.is_declared(local)),
            "only a declared local can be moved"
        );
    }

    /// Whether `local` is a name that [`Self::fresh_local`] has handed out.
    fn is_declared(&self, local: &str) -> bool {
        let number = local
            .strip_prefix('v')
            .and_then(|rest| rest.split_once('_'));
        number
            .and_then(|(number, _)| number.parse::<usize>().ok())
            .is_some_and(|number| number < self.locals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer, parser};

    /// Whether `main` checks, with a `Point`, and a `proc eat` that takes one, in scope.
    fn checks(body: &str) -> bool {
        let source = format!(
            "struct Point {{ x: @i32 }}
             proc eat(p: @Point) {{ }}
             raw proc take(p: @Point) {{ }}
             proc main() {{ let p = Point {{ x: 1 }}; {body} }}"
        );
        let tokens = lexer::lex(&source).unwrap();
        let module = parser::parse(&tokens).unwrap();
        let declarations = declare(&[("main", &module)]).unwrap();
        procs("main", &module, &declarations).is_ok()
    }

    fn stmt_list(source: &str) -> Box<[ir::Stmt]> {
        let source = format!("proc f() {{ {source} }}");
        let tokens = lexer::lex(&source).unwrap();
        let module = parser::parse(&tokens).unwrap();
        let declarations = declare(&[("main", &module)]).unwrap();
        let body = procs("main", &module, &declarations)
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

    #[test]
    fn a_raw_proc_is_not_checked_inside() {
        assert!(
            checks("take(@p);"),
            "the call is checked like any other, and the C text is kept as written"
        );
    }

    #[test]
    fn a_raw_proc_moves_what_it_takes() {
        assert!(
            !checks("take(@p); take(@p);"),
            "`@p` gave `p` away to the first call"
        );
    }
}
