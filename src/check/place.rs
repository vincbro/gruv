use super::{
    Checker, Error, Result,
    ir::{self, Place, Type},
    variable::{self, Access},
};
use crate::ast::{self, ExprKind, Position};

/// How a place is written in an error message.
pub(super) fn text(expr: &ast::Expr) -> String {
    match &expr.kind {
        ExprKind::Name(name) => name.to_string(),
        ExprKind::Field(base, field) => format!("{}.{field}", text(base)),
        _ => "value".to_owned(),
    }
}

/// The type of a field read out of a frozen value: a struct is frozen with it, and a number is
/// a plain number.
pub(super) fn frozen_inside(field: Type) -> Type {
    match field {
        Type::Struct(_) | Type::Enum(_) => field.freeze().unwrap_or(field),
        other => other,
    }
}

/// A variable or a field, with what the checker needs to know about writing to it.
pub(super) struct PlaceInfo {
    pub(super) local: Box<str>,
    pub(super) through_pointer: bool,
    pub(super) fields: Vec<Box<str>>,
    pub(super) ty: Type,
    pub(super) access: Access,
    /// Whether it is a variable written as a bare type parameter, which is passed on by name.
    pub(super) forward: bool,
    /// The first field on the way that is not `mut`: the struct and the field.
    pub(super) frozen: Option<(Box<str>, Box<str>)>,
}

impl PlaceInfo {
    pub(super) fn to_place(&self) -> Place {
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

impl Checker<'_> {
    /// Finds the variable or field `expr` names, which counts as a use of the variable.
    pub(super) fn place(&mut self, expr: &ast::Expr) -> Result<PlaceInfo> {
        let position = expr.position;
        match &expr.kind {
            ExprKind::Name(name) => {
                let variable = self.lookup(name, position)?;
                self.graph.use_of(&variable.local, name, position);
                Ok(PlaceInfo {
                    through_pointer: matches!(variable.access, Access::Ref | Access::RefMut),
                    local: variable.local,
                    fields: Vec::new(),
                    ty: variable.ty,
                    access: variable.access,
                    forward: variable.forward,
                    frozen: None,
                })
            }
            ExprKind::Field(base, field) => {
                let mut info = self.place_before_dot(base)?;
                let inside_frozen = matches!(info.ty, Type::Frozen(_));
                let Type::Struct(id) = info.ty.thaw() else {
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
                info.forward = false;
                info.ty = found.ty;
                if inside_frozen {
                    // what is inside a frozen value is frozen too, and cannot be written
                    info.access = Access::Frozen;
                    info.ty = frozen_inside(found.ty);
                }
                Ok(info)
            }
            _ => Err(Error::NotAPlace(position)),
        }
    }

    /// Like [`Self::place`] for what is written before a `.`: a name that is not a variable
    /// may be a module used the way other languages do.
    pub(super) fn place_before_dot(&mut self, expr: &ast::Expr) -> Result<PlaceInfo> {
        self.place(expr).map_err(|error| match (error, &expr.kind) {
            (Error::UnknownVariable(position, name), ExprKind::Name(_)) => {
                Error::UnknownBeforeDot(position, name)
            }
            (error, _) => error,
        })
    }

    pub(super) fn require_writable(&self, info: &PlaceInfo, position: Position) -> Result<()> {
        self.ensure_unlocked(&info.local, position)?;
        if !info.root_writable() {
            return Err(Error::NotWritable(
                position,
                variable::written_name(&info.local).into(),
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

    pub(super) fn read(info: &PlaceInfo, position: Position) -> ir::Expr {
        ir::Expr {
            kind: ir::ExprKind::Place(info.to_place()),
            ty: Some(info.ty),
            position,
        }
    }
}
