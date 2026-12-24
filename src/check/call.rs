use super::{
    Checker, Disposal, Error, Result,
    declare::{Bindings, ParamSig, Signature},
    ir::{self, CType, Mode, Type},
    place::{self, PlaceInfo},
    variable::Access,
};
use crate::ast::{self, Callee, ExprKind, Kind, Position};

/// A method call, `receiver.name(args)`, taken apart.
#[derive(Clone, Copy)]
pub(super) struct MethodCall<'e> {
    pub(super) receiver: &'e ast::Expr,
    pub(super) name: &'e str,
    pub(super) args: &'e [ast::Expr],
    pub(super) position: Position,
}

impl<'e> MethodCall<'e> {
    pub(super) fn of(expr: &'e ast::Expr) -> Option<Self> {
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
    pub(super) fn consumed(expr: &'e ast::Expr) -> Option<(Self, bool)> {
        let ExprKind::Move { inner, mutable } = &expr.kind else {
            return None;
        };
        Some((Self::of(inner)?, *mutable))
    }
}

/// A call that is being checked: what it calls, and what is known around it.
struct Call<'a> {
    target: ir::ProcName,
    signature: &'a Signature,
    /// The type arguments that are written in the call.
    written_args: &'a [ast::TypeName],
    /// The type the call is expected to have, if its surroundings say.
    expected: Option<Type>,
    position: Position,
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

impl Checker<'_> {
    pub(super) fn call(
        &mut self,
        callee: &Callee,
        args: &[ast::Expr],
        expected: Option<Type>,
        position: Position,
    ) -> Result<ir::Expr> {
        let (target, signature) = self.module.resolve(callee, position)?;
        let sources: Vec<Source<'_>> = args.iter().map(Source::Written).collect();
        let call = Call {
            target,
            signature: &signature,
            written_args: &callee.args,
            expected,
            position,
        };
        self.finish_call(call, &sources)
    }

    /// Checks the arguments against the parameters, and for a generic proc works out its type
    /// arguments from them and makes the instance that is called.
    fn finish_call(&mut self, call: Call<'_>, sources: &[Source<'_>]) -> Result<ir::Expr> {
        let Call {
            mut target,
            signature,
            written_args,
            expected,
            position,
        } = call;
        if self.kind == Kind::Func && signature.kind == Kind::Proc {
            let name = if *target.module == *self.module.name {
                target.name.to_string()
            } else {
                format!("{}::{}", target.module, target.name)
            };
            return Err(Error::FuncCallsProc(position, name.into()));
        }
        let (wanted, found) = (signature.params.len(), sources.len());
        if wanted != found {
            return Err(Error::ArgumentCount {
                position,
                name: target.name,
                expected: wanted,
                found,
            });
        }
        let mut bindings = Bindings::new(&signature.placeholders);
        self.bind_written(&mut bindings, written_args, &target.name, position)?;
        let declarations = self.module.declarations;
        if let (Some(returns), Some(expected)) = (signature.returns, expected) {
            declarations.unify(returns, expected, &mut bindings);
        }
        let mut args = Vec::with_capacity(found);
        let mut moves = Vec::with_capacity(found);
        for (param, source) in signature.params.iter().zip(sources) {
            let mark = self.graph.mark();
            let wanted = self.worked_out(param.ty, &bindings, position)?;
            let arg = self.argument(param, wanted, source)?;
            if let Some(found) = arg.ty
                && !declarations.unify(param.ty, found, &mut bindings)
            {
                let wanted = wanted.unwrap_or(param.ty);
                return Err(Error::Mismatch {
                    position: arg.position,
                    expected: self.name_of(wanted),
                    found: self.name_of(found),
                });
            }
            args.push(arg);
            moves.push(self.graph.moved_since(mark));
        }
        let operands: Vec<&ir::Expr> = args.iter().collect();
        Self::reject_ambiguous_moves(&operands, &moves, position)?;
        let mut returns = signature.returns;
        if !signature.placeholders.is_empty() {
            let types = declarations.require_arguments(&bindings, &target.name, position)?;
            let instance =
                declarations.instantiate_proc(&target.module, &target.name, &types, position)?;
            returns = instance.returns;
            target.args = types.into_iter().collect();
        }
        Ok(ir::Expr {
            kind: ir::ExprKind::Call(target, args.into_iter().collect()),
            ty: returns,
            position,
        })
    }

    /// Takes the type arguments written in a call, as in `first<i32>(..)`, as what the type
    /// parameters are.
    pub(super) fn bind_written(
        &self,
        bindings: &mut Bindings,
        written: &[ast::TypeName],
        name: &str,
        position: Position,
    ) -> Result<()> {
        if written.is_empty() {
            return Ok(());
        }
        let declarations = self.module.declarations;
        let args = declarations.resolve_arg_list(self.scope(), written)?;
        bindings.bind_all(&args, name, position)
    }

    /// The type `ty` has once what is known of the type parameters is put in, or `None` while
    /// one of them is not known.
    pub(super) fn worked_out(
        &self,
        ty: Type,
        bindings: &Bindings,
        position: Position,
    ) -> Result<Option<Type>> {
        self.module
            .declarations
            .substitute(self.scope(), ty, bindings, position)
    }

    fn argument(
        &mut self,
        param: &ParamSig,
        ty: Option<Type>,
        source: &Source<'_>,
    ) -> Result<ir::Expr> {
        match (source, param.mode) {
            (Source::Written(arg), Mode::Own | Mode::OwnMut) => self.owned_argument(arg, param, ty),
            (Source::Written(arg), Mode::Ref | Mode::RefMut) => {
                self.borrowed_argument(arg, param, ty)
            }
            (Source::Written(arg), Mode::Frozen) => self.expr(arg, ty),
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

    fn owned_argument(
        &mut self,
        arg: &ast::Expr,
        param: &ParamSig,
        ty: Option<Type>,
    ) -> Result<ir::Expr> {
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
        self.expr(arg, ty)
    }

    fn borrowed_argument(
        &mut self,
        arg: &ast::Expr,
        param: &ParamSig,
        ty: Option<Type>,
    ) -> Result<ir::Expr> {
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
                Self::reject_frozen(&info, inner)?;
                if mutable {
                    self.require_writable(&info, position)?;
                }
                info
            }
            ExprKind::Str(text) if !mutable => {
                return self.string_argument(text, ty, position);
            }
            ExprKind::Name(_) | ExprKind::Field(..) => {
                // a borrow that was passed in can be passed on as it is
                let info = self.place(arg)?;
                Self::reject_frozen(&info, arg)?;
                let same_kind = match info.access {
                    Access::Ref => !mutable,
                    Access::RefMut => mutable,
                    Access::Owned { .. } | Access::Frozen => false,
                };
                if !same_kind || !info.fields.is_empty() {
                    return Err(needs_borrow);
                }
                info
            }
            _ => return Err(needs_borrow),
        };
        self.expect(info.ty, ty, position)?;
        Ok(ir::Expr {
            kind: ir::ExprKind::Borrow(info.to_place()),
            ty: Some(info.ty),
            position,
        })
    }

    /// A frozen value has no borrow: it is passed by its name.
    pub(super) fn reject_frozen(info: &PlaceInfo, written: &ast::Expr) -> Result<()> {
        if info.access == Access::Frozen || matches!(info.ty, Type::Frozen(_)) {
            return Err(Error::FrozenUse(
                written.position,
                place::text(written).into(),
            ));
        }
        Ok(())
    }

    fn string_argument(
        &self,
        text: &str,
        wanted: Option<Type>,
        position: Position,
    ) -> Result<ir::Expr> {
        let ty = Type::CType(CType::Char);
        self.expect(ty, wanted, position)?;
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
        let info = self.place_before_dot(receiver)?;
        match (mode, consuming) {
            (Mode::Frozen, false) => Ok(Self::read(&info, position)),
            (Mode::Own, true) => self.take(&info, receiver, position),
            (Mode::Own | Mode::OwnMut, false) => Err(Error::NeedsConsume(position, method.into())),
            (Mode::OwnMut, true) => Err(Error::ConsumeMut(position, method.into())),
            (Mode::Frozen | Mode::Ref | Mode::RefMut, true) => {
                Err(Error::NoConsume(position, method.into()))
            }
            (Mode::Ref | Mode::RefMut, false) => {
                Self::reject_frozen(&info, receiver)?;
                if mode == Mode::RefMut {
                    self.require_writable(&info, position)?;
                }
                Ok(ir::Expr {
                    kind: ir::ExprKind::Borrow(info.to_place()),
                    ty: Some(info.ty),
                    position,
                })
            }
        }
    }

    pub(super) fn consuming_method(
        &mut self,
        method: &MethodCall<'_>,
        mutable: bool,
        expected: Option<Type>,
    ) -> Result<ir::Expr> {
        if mutable {
            return Err(Error::ConsumeMut(method.position, method.name.into()));
        }
        self.method(method, true, expected)
    }

    /// A method call: `value.name(args)`, or `value.copy()`.
    pub(super) fn method(
        &mut self,
        call: &MethodCall<'_>,
        consuming: bool,
        expected: Option<Type>,
    ) -> Result<ir::Expr> {
        let MethodCall {
            receiver,
            name,
            args,
            position,
        } = *call;
        if name == "copy" {
            return self.copy(receiver, args, consuming, position);
        }
        let info = self.place_before_dot(receiver)?;
        let declarations = self.module.declarations;
        if name == "leak" || (name == "free" && !self.has_own_free(info.ty)) {
            return self.dispose(&info, call, consuming);
        }
        let (owner, type_name) = match info.ty.thaw() {
            Type::Struct(id) => {
                let definition = declarations.struct_def(id);
                (definition.module.clone(), definition.name.clone())
            }
            Type::Enum(id) => {
                let definition = declarations.enum_def(id);
                (definition.module.clone(), definition.name.clone())
            }
            _ => {
                return Err(Error::UnknownMethod(
                    position,
                    self.name_of(info.ty),
                    name.into(),
                ));
            }
        };
        let defined_in = (*owner != *self.module.name).then_some(owner);
        let callee = Callee {
            module: defined_in,
            name: name.into(),
            args: Box::default(),
        };
        let unknown = || Error::UnknownMethod(position, type_name.to_string(), name.into());
        let (target, signature) =
            self.module
                .resolve(&callee, position)
                .map_err(|error| match error {
                    Error::UnknownProc(..) => unknown(),
                    other => other,
                })?;
        let Some(first) = signature.params.first() else {
            return Err(unknown());
        };
        let mut found = Bindings::new(&signature.placeholders);
        if !declarations.unify(first.ty, info.ty, &mut found) {
            return Err(unknown());
        }
        let mut sources = vec![Source::Receiver {
            expr: receiver,
            consuming,
            method: name,
        }];
        sources.extend(args.iter().map(Source::Written));
        let call = Call {
            target,
            signature: &signature,
            written_args: &[],
            expected,
            position,
        };
        self.finish_call(call, &sources)
    }

    /// Whether the type is a struct or an enum whose file has a proc called `free`, which is
    /// its own cleanup and takes the place of the built-in one.
    fn has_own_free(&self, ty: Type) -> bool {
        let declarations = self.module.declarations;
        let owner = match ty.thaw() {
            Type::Struct(id) => declarations.struct_def(id).module.clone(),
            Type::Enum(id) => declarations.enum_def(id).module.clone(),
            _ => return false,
        };
        declarations
            .proc_signature(&owner, "free")
            .and_then(|signature| signature.params.first().map(|param| param.ty))
            == Some(ty.thaw())
    }

    /// The name of a struct or an enum held somewhere inside `ty` that has a `free` of its own,
    /// which the generated cleanup would walk past.
    fn inner_own_free(&self, ty: Type) -> Option<String> {
        let declarations = self.module.declarations;
        let held: Vec<Type> = match ty.thaw() {
            Type::Struct(id) => declarations
                .struct_def(id)
                .fields
                .iter()
                .map(|field| field.ty)
                .collect(),
            Type::Enum(id) => declarations
                .enum_def(id)
                .variants
                .iter()
                .flat_map(|variant| variant.data.iter().copied())
                .collect(),
            _ => return None,
        };
        held.into_iter().find_map(|inner| {
            if self.has_own_free(inner) {
                return Some(declarations.name_of(inner));
            }
            self.inner_own_free(inner)
        })
    }

    /// `@x.free()` and `@x.leak()`: `x` gives up its duty to be freed, and `free` also
    /// releases what it owns.
    fn dispose(
        &mut self,
        info: &PlaceInfo,
        call: &MethodCall<'_>,
        consuming: bool,
    ) -> Result<ir::Expr> {
        let MethodCall {
            receiver,
            name,
            args,
            position,
        } = *call;
        if !consuming {
            return Err(Error::NeedsConsume(position, name.into()));
        }
        if !args.is_empty() {
            return Err(Error::DisposeArguments(position, name.into()));
        }
        let leak = name == "leak";
        if !leak && let Some(inner) = self.inner_own_free(info.ty) {
            return Err(Error::HiddenFree(position, inner.into()));
        }
        let disposal = if leak {
            Disposal::Leaked
        } else {
            Disposal::Freed
        };
        self.take_as(info, receiver, position, disposal)?;
        Ok(ir::Expr {
            kind: ir::ExprKind::Dispose {
                place: info.to_place(),
                ty: info.ty,
                leak,
            },
            ty: None,
            position,
        })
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
        let info = self.place_before_dot(receiver)?;
        let declarations = self.module.declarations;
        if matches!(info.ty.thaw(), Type::Ptr(_)) {
            return Err(Error::CopyPointer(position, place::text(receiver).into()));
        }
        if declarations.has_copy(info.ty.thaw()) == Some(false) {
            return Err(Error::NoCopy(
                position,
                declarations.name_of(info.ty.thaw()).into(),
            ));
        }
        // a copy of a frozen value is a new value that nothing has frozen
        let mut copy = Self::read(&info, position);
        copy.ty = Some(info.ty.thaw());
        Ok(copy)
    }
}
