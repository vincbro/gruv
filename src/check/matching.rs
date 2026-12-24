//! `match` and `if value is Enum::Variant(..)`, and the values of enums.

use std::collections::HashMap;

use super::{
    Checker, Error, Result,
    declare::{Bindings, EnumRef},
    ir::{self, EnumId, Type},
    place::{self, PlaceInfo},
    variable::{self, Access},
};
use crate::ast::{self, ExprKind, Position};

/// How the arms of a `match` hold the data of the variant they match.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    /// `&value`, or a borrow that was passed in: the data is borrowed.
    Borrowed,
    /// `@value`: the data is moved into the arm.
    Owned,
    /// A frozen value: the data is frozen with it.
    Frozen,
}

/// What a `match` or an `is` looks into.
struct Subject {
    info: PlaceInfo,
    enum_id: EnumId,
    held: Held,
    /// The local that is borrowed while the arms run, if any.
    lock: Option<Box<str>>,
}

impl Checker<'_> {
    /// `Shape::Circle(1.5)` or `Shape::Empty`. For a generic enum, its type arguments are
    /// written, or worked out from the values and from the type the surroundings expect.
    pub(super) fn variant_literal(
        &mut self,
        literal: &ast::VariantLiteral,
        expected: Option<Type>,
        position: Position,
    ) -> Result<ir::Expr> {
        let declarations = self.module.declarations;
        let found = declarations.resolve_enum(self.scope(), &literal.path, position)?;
        let (shape, mut bindings, template) = match found {
            EnumRef::Plain(id) => {
                self.expect(Type::Enum(id), expected, position)?;
                (id, Bindings::new(&[]), None)
            }
            EnumRef::Template(index) => {
                let (placeholders, own) = declarations.enum_template_self(index);
                let mut bindings = Bindings::new(placeholders);
                let name = &literal.path.enum_name;
                self.bind_written(&mut bindings, &literal.path.args, name, position)?;
                declarations.bind_expected(expected, index, &mut bindings);
                let Type::Enum(own) = own else {
                    unreachable!("the type of a generic enum is an enum")
                };
                (own, bindings, Some(index))
            }
        };
        let definition = declarations.enum_def(shape);
        let (index, variant) =
            definition
                .variant(&literal.path.name)
                .ok_or_else(|| Error::UnknownVariant {
                    position,
                    name: definition.name.clone(),
                    variant: literal.path.name.clone(),
                })?;
        let written = literal.args.as_deref().unwrap_or_default();
        if written.len() != variant.data.len() {
            return Err(Error::VariantData {
                position,
                name: definition.name.clone(),
                variant: variant.name.clone(),
                expected: variant.data.len(),
                found: written.len(),
            });
        }
        let mut values = Vec::with_capacity(written.len());
        let mut moves = Vec::with_capacity(written.len());
        for (arg, datum) in written.iter().zip(&variant.data) {
            let mark = self.graph.mark();
            let wanted = self.worked_out(*datum, &bindings, position)?;
            let value = self.expr(arg, wanted)?;
            if let Some(found) = value.ty
                && !declarations.unify(*datum, found, &mut bindings)
            {
                return Err(Error::Mismatch {
                    position: value.position,
                    expected: self.name_of(wanted.unwrap_or(*datum)),
                    found: self.name_of(found),
                });
            }
            values.push(value);
            moves.push(self.graph.moved_since(mark));
        }
        let operands: Vec<&ir::Expr> = values.iter().collect();
        Self::reject_ambiguous_moves(&operands, &moves, position)?;
        let id = match template {
            None => shape,
            Some(index) => {
                let name = &definition.name;
                declarations.enum_for(self.scope(), index, &bindings, name, position)?
            }
        };
        let ty = Type::Enum(id);
        self.expect(ty, expected, position)?;
        Ok(ir::Expr {
            kind: ir::ExprKind::Variant(id, index, values.into_iter().collect()),
            ty: Some(ty),
            position,
        })
    }

    /// Works out what is looked into, and borrows or moves it for the arms.
    fn subject(&mut self, value: &ast::Expr) -> Result<Subject> {
        let position = value.position;
        let (info, held) = match &value.kind {
            ExprKind::Borrow {
                inner,
                mutable: false,
            } if is_place(inner) => {
                let info = self.place(inner)?;
                Self::reject_frozen(&info, inner)?;
                (info, Held::Borrowed)
            }
            ExprKind::Move {
                inner,
                mutable: false,
            } if is_place(inner) => {
                let info = self.place(inner)?;
                self.take(&info, inner, position)?;
                (info, Held::Owned)
            }
            ExprKind::Name(_) | ExprKind::Field(..) => {
                let info = self.place(value)?;
                let held = match info.access {
                    Access::Ref | Access::RefMut => Held::Borrowed,
                    Access::Frozen => Held::Frozen,
                    Access::Owned { .. } => {
                        return Err(Error::NeedsMode {
                            position,
                            text: place::text(value),
                            ty: self.name_of(info.ty),
                        });
                    }
                };
                (info, held)
            }
            _ => return Err(Error::MatchValue(position)),
        };
        let Type::Enum(enum_id) = info.ty.thaw() else {
            return Err(Error::Mismatch {
                position,
                expected: "an enum".to_owned(),
                found: self.name_of(info.ty),
            });
        };
        // a borrowed value stays where it is while the arms hold its data
        let lock = (held == Held::Borrowed).then(|| info.local.clone());
        Ok(Subject {
            info,
            enum_id,
            held,
            lock,
        })
    }

    pub(super) fn if_is_stmt(
        &mut self,
        value: &ast::Expr,
        pattern: &ast::Pattern,
        then: &[ast::Stmt],
        otherwise: &[ast::Stmt],
    ) -> Result<ir::Stmt> {
        let subject = self.subject(value)?;
        let split = self.graph.current();
        self.graph.branch(split);
        let ir::Arm {
            variant,
            bindings,
            body: then,
        } = match self.impossible_arm(&subject, pattern) {
            Some(empty) => {
                self.graph.jump();
                empty
            }
            None => self.arm(&subject, pattern, then)?,
        };
        let then_end = self.graph.current();
        self.graph.branch(split);
        // what the `else` has is the whole value, which was not taken apart: if it owns memory
        // it is still owned there, and it has to be freed, moved or leaked
        if subject.held == Held::Owned && self.module.declarations.owes(subject.info.ty) {
            self.graph.own(&subject.info.local, value.position);
        }
        let otherwise = if self.is_certain(&subject, pattern) {
            self.graph.jump();
            Box::default()
        } else {
            self.block(otherwise)?
        };
        let otherwise_end = self.graph.current();
        self.graph.join(&[then_end, otherwise_end]);
        Ok(ir::Stmt::IfIs {
            scrutinee: scrutinee(&subject),
            variant,
            bindings,
            then,
            otherwise,
        })
    }

    pub(super) fn match_stmt(
        &mut self,
        value: &ast::Expr,
        arms: &[ast::Arm],
        position: Position,
    ) -> Result<ir::Stmt> {
        let subject = self.subject(value)?;
        let split = self.graph.current();
        let mut checked: Vec<ir::Arm> = Vec::with_capacity(arms.len());
        let mut ends = Vec::with_capacity(arms.len());
        for written in arms {
            self.graph.branch(split);
            let arm = match self.impossible_arm(&subject, &written.pattern) {
                Some(empty) => {
                    self.graph.jump();
                    empty
                }
                None => self.arm(&subject, &written.pattern, &written.body)?,
            };
            if checked.iter().any(|done| done.variant == arm.variant) {
                let definition = self.module.declarations.enum_def(subject.enum_id);
                return Err(Error::DuplicateArm(
                    written.pattern.position,
                    definition.name.clone(),
                    definition.variants[arm.variant].name.clone(),
                ));
            }
            checked.push(arm);
            ends.push(self.graph.current());
        }
        self.require_every_variant(&subject, &checked, position)?;
        self.graph.join(&ends);
        Ok(ir::Stmt::Match {
            scrutinee: scrutinee(&subject),
            arms: checked.into_iter().collect(),
        })
    }

    /// A `match` that leaves a variant out is an error that names what is missing.
    fn require_every_variant(
        &self,
        subject: &Subject,
        arms: &[ir::Arm],
        position: Position,
    ) -> Result<()> {
        let definition = self.module.declarations.enum_def(subject.enum_id);
        let missing: Vec<String> = definition
            .variants
            .iter()
            .enumerate()
            .filter(|(index, _)| arms.iter().all(|arm| arm.variant != *index))
            .map(|(_, variant)| format!("`{}::{}`", definition.name, variant.name))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(Error::MissingVariants {
            position,
            name: definition.name.clone(),
            missing: missing.join(", "),
        })
    }

    /// One arm: its pattern against the subject, the data bound to variables, and the body
    /// checked with them in scope.
    fn arm(
        &mut self,
        subject: &Subject,
        pattern: &ast::Pattern,
        body: &[ast::Stmt],
    ) -> Result<ir::Arm> {
        let declarations = self.module.declarations;
        let position = pattern.position;
        let named = declarations.resolve_enum(self.scope(), &pattern.path, position)?;
        let definition = declarations.enum_def(subject.enum_id);
        let same = match named {
            EnumRef::Plain(id) => id == subject.enum_id,
            EnumRef::Template(index) => definition.origin == Some(index),
        };
        if !same {
            let found = match named {
                EnumRef::Plain(id) => declarations.enum_def(id).name.to_string(),
                EnumRef::Template(_) => pattern.path.enum_name.to_string(),
            };
            return Err(Error::Mismatch {
                position,
                expected: self.name_of(Type::Enum(subject.enum_id)),
                found,
            });
        }
        let (index, variant) =
            definition
                .variant(&pattern.path.name)
                .ok_or_else(|| Error::UnknownVariant {
                    position,
                    name: definition.name.clone(),
                    variant: pattern.path.name.clone(),
                })?;
        if pattern.bindings.len() != variant.data.len() {
            return Err(Error::VariantData {
                position,
                name: definition.name.clone(),
                variant: variant.name.clone(),
                expected: variant.data.len(),
                found: pattern.bindings.len(),
            });
        }
        self.scopes.push(HashMap::new());
        self.open_facts_scope();
        let result = self.arm_in_scope(subject, pattern, index, &variant.data, body);
        if result.is_ok() {
            let first = self.scopes.len() - 1;
            self.exit_scopes(first, pattern.position, "goes out of scope");
        }
        self.close_facts_scope();
        self.scopes.pop();
        self.check_invariants();
        result
    }

    fn arm_in_scope(
        &mut self,
        subject: &Subject,
        pattern: &ast::Pattern,
        variant: usize,
        data: &[Type],
        body: &[ast::Stmt],
    ) -> Result<ir::Arm> {
        let mut bindings = Vec::with_capacity(data.len());
        for (index, (written, ty)) in pattern.bindings.iter().zip(data).enumerate() {
            if &*written.name == "_" {
                self.ignorable(subject, *ty, written.position)?;
                continue;
            }
            if self.scope_mut().contains_key(&written.name) {
                return Err(Error::DuplicateVariable(
                    written.position,
                    written.name.clone(),
                ));
            }
            let (ty, access) = match subject.held {
                Held::Borrowed => (*ty, Access::Ref),
                Held::Owned => (*ty, Access::Owned { writable: false }),
                Held::Frozen => (place::frozen_inside(*ty), Access::Frozen),
            };
            let local = self.declare(&written.name, ty, access, false, written.position);
            bindings.push(ir::Bound {
                local,
                ty,
                index,
                pointer: subject.held == Held::Borrowed,
            });
        }
        if let Some(local) = &subject.lock {
            self.locked.push(local.clone());
        }
        let body = self.block(body);
        if subject.lock.is_some() {
            self.locked.pop();
        }
        Ok(ir::Arm {
            variant,
            bindings: bindings.into_iter().collect(),
            body: body?,
        })
    }

    /// The empty arm that stands for one that cannot run, because the value looked at is
    /// known to be another variant at this exit. `None` if the value is not known, or the arm
    /// can run.
    fn impossible_arm(&self, subject: &Subject, pattern: &ast::Pattern) -> Option<ir::Arm> {
        let (local, known) = self.known_output.as_ref()?;
        if *local != subject.info.local || !subject.info.fields.is_empty() {
            return None;
        }
        let definition = self.module.declarations.enum_def(subject.enum_id);
        let (index, _) = definition.variant(&pattern.path.name)?;
        (index != *known).then(|| ir::Arm {
            variant: index,
            bindings: Box::default(),
            body: Box::default(),
        })
    }

    /// Whether the value looked at is known to be the variant of `pattern` at this exit.
    fn is_certain(&self, subject: &Subject, pattern: &ast::Pattern) -> bool {
        let Some((local, known)) = self.known_output.as_ref() else {
            return false;
        };
        let definition = self.module.declarations.enum_def(subject.enum_id);
        *local == subject.info.local
            && subject.info.fields.is_empty()
            && definition
                .variant(&pattern.path.name)
                .is_some_and(|(index, _)| index == *known)
    }

    /// Fails if a `_` in a pattern would throw away data that owns memory.
    fn ignorable(&self, subject: &Subject, ty: Type, position: Position) -> Result<()> {
        if subject.held == Held::Owned && self.module.declarations.owes(ty) {
            let what = "the data matched by `_`".to_owned();
            return Err(Error::DropsOwner(position, what.into()));
        }
        Ok(())
    }

    /// Fails if `local` is borrowed by a `match` or `is` that the code is inside.
    pub(super) fn ensure_unlocked(&self, local: &str, position: Position) -> Result<()> {
        if self.locked.iter().any(|locked| **locked == *local) {
            return Err(Error::BorrowedByMatch(
                position,
                variable::written_name(local),
            ));
        }
        Ok(())
    }
}

fn scrutinee(subject: &Subject) -> ir::Scrutinee {
    ir::Scrutinee {
        place: subject.info.to_place(),
        enum_id: subject.enum_id,
    }
}

/// Whether `expr` is a variable or a field of one.
fn is_place(expr: &ast::Expr) -> bool {
    match &expr.kind {
        ExprKind::Name(_) => true,
        ExprKind::Field(base, _) => is_place(base),
        _ => false,
    }
}
