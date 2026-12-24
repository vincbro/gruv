use std::collections::HashMap;

use super::{
    Checker, Error, Result,
    ir::{Mode, Type},
};
use crate::ast::Position;

/// A variable as the user wrote it: `v3_total` is `total`.
pub(super) fn written_name(local: &str) -> Box<str> {
    local.split_once('_').map_or(local, |(_, name)| name).into()
}

/// The number in a local's name: `v3_total` is the fourth local the proc declared.
pub(super) fn number(local: &str) -> Option<usize> {
    local.strip_prefix('v')?.split_once('_')?.0.parse().ok()
}

/// How a variable holds its value.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    Owned {
        writable: bool,
    },
    /// A `&` parameter.
    Ref,
    /// A `&mut` parameter.
    RefMut,
    /// A frozen value: read and passed by its name, and never written.
    Frozen,
}

impl Access {
    pub(super) fn of(mode: Mode) -> Self {
        match mode {
            Mode::Own => Self::Owned { writable: false },
            Mode::OwnMut => Self::Owned { writable: true },
            Mode::Ref => Self::Ref,
            Mode::RefMut => Self::RefMut,
            Mode::Frozen => Self::Frozen,
        }
    }
}

#[derive(Clone)]
pub(super) struct Variable {
    pub(super) local: Box<str>,
    pub(super) ty: Type,
    pub(super) access: Access,
    /// Declared with `let mut`, so it can be assigned a new value.
    pub(super) reassignable: bool,
    /// A parameter written as a bare type parameter, which is passed on by its name.
    pub(super) forward: bool,
    /// It owns memory, so it has to be freed, moved or leaked before it goes out of reach.
    pub(super) owner: bool,
}

impl Checker<'_> {
    /// Declares `name` in the innermost scope and returns its unique name.
    pub(super) fn declare(
        &mut self,
        name: &str,
        ty: Type,
        access: Access,
        reassignable: bool,
        position: Position,
    ) -> Box<str> {
        let local = self.fresh_local(name);
        let owner = matches!(access, Access::Owned { .. }) && self.module.declarations.owes(ty);
        if owner {
            self.graph.own(&local, position);
        }
        self.bind(name, &local, ty, access, reassignable);
        if let Some(variable) = self.scope_mut().get_mut(name) {
            variable.owner = owner;
        }
        self.record_local(&local, name, ty, access, reassignable);
        local
    }

    /// Makes the unique name for a local, which is not visible yet.
    pub(super) fn fresh_local(&mut self, name: &str) -> Box<str> {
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
            forward: false,
            owner: false,
        };
        self.scope_mut().insert(name.into(), variable);
        self.check_invariants();
    }

    /// Marks the variable `name`, which was just declared, as one that is passed on by its name.
    pub(super) fn forward(&mut self, name: &str) {
        if let Some(variable) = self.scope_mut().get_mut(name) {
            variable.forward = true;
        }
    }

    /// The owners of the scopes from `first` on go out of reach at `position`, which `leaves`
    /// describes. Nothing happens where the code cannot be reached.
    pub(super) fn exit_scopes(&mut self, first: usize, position: Position, leaves: &'static str) {
        if self.graph.is_dead() {
            return;
        }
        let mut owners: Vec<Box<str>> = self.scopes[first.min(self.scopes.len())..]
            .iter()
            .flat_map(|scope| scope.values())
            .filter(|variable| variable.owner)
            .map(|variable| variable.local.clone())
            .collect();
        owners.sort_by_key(|local| number(local));
        for local in owners {
            self.graph.exit(&local, position, leaves);
        }
    }

    pub(super) fn scope_mut(&mut self) -> &mut HashMap<Box<str>, Variable> {
        self.scopes
            .last_mut()
            .expect("a checker always has a scope")
    }

    pub(super) fn lookup(&self, name: &str, position: Position) -> Result<Variable> {
        let found = self.scopes.iter().rev().find_map(|scope| scope.get(name));
        found.cloned().ok_or_else(|| {
            let is_module = self
                .module
                .imports
                .iter()
                .any(|import| &*import.name == name);
            if is_module {
                Error::ModuleAsVariable(position, name.into())
            } else {
                Error::UnknownVariable(position, name.into())
            }
        })
    }
}
