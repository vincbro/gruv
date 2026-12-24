//! Generic structs, enums and procs: making an instance of one for a list of type arguments,
//! and working the arguments out from how it is used.
//!
//! A generic item is a template, kept as it was written. An instance resolves the template again
//! with its type parameters standing for the arguments, so every instance is an ordinary struct,
//! enum or proc that the rest of the compiler knows nothing special about.
//!
//! Generic code is checked once as it is written, with each type parameter standing for a
//! placeholder: a struct with no fields and no abilities, so nothing can be done with it except
//! pass it on. A type made of placeholders, such as `Pair<T, T>`, is an instance too, and it is
//! never built.

use std::{collections::HashMap, mem, rc::Rc, result};

use super::{Declarations, ProcTemplate, Scope, Signature};
use crate::{
    ast::{self, Position, Visibility},
    check::{
        Error, Result,
        ir::{Enum, EnumId, EnumVariant, Generic, Lines, Struct, StructField, StructId, Type},
    },
};

/// How many instances of types, and of procs, a program can have before the compiler gives up,
/// which only a generic item that builds a bigger type from itself on every use gets to.
const MAX_INSTANCES: usize = 4096;

/// How deep an instance may hold other instances.
const MAX_DEPTH: usize = 48;

/// A generic proc and the type arguments of one instance of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct InstanceKey {
    pub(crate) module: Box<str>,
    pub(crate) name: Box<str>,
    pub(crate) args: Box<[Type]>,
}

/// An enum a written path names: one that is made as it is, or one that is generic and waits
/// for its type arguments.
#[derive(Debug, Clone, Copy)]
pub(in crate::check) enum EnumRef {
    Plain(EnumId),
    Template(usize),
}

/// The structs, enums and instances of procs of the program, which grow as generic items are
/// used. A struct's fields and an enum's variants are filled in after it is added.
///
/// After every call each id in an instance map names an entry of `structs` or `enums`, and
/// every pending instance has a signature in `proc_instances`; `Declarations::check_invariants`
/// checks the first.
#[derive(Debug, Default)]
pub(super) struct Arena {
    structs: Vec<Rc<Struct>>,
    enums: Vec<Rc<Enum>>,
    struct_instances: HashMap<(usize, Box<[Type]>), StructId>,
    enum_instances: HashMap<(usize, Box<[Type]>), EnumId>,
    proc_instances: HashMap<InstanceKey, Rc<Signature>>,
    pending: Vec<InstanceKey>,
    /// Instances that are made and not yet checked for cycles, `Copy` and frozen fields, with
    /// where they were used and in which file.
    unverified: Vec<(Type, Position, Box<str>)>,
    /// Whether every declaration is in, so an instance can be verified as it is made.
    ready: bool,
    depth: usize,
}

impl Arena {
    pub(super) fn structs(&self) -> &[Rc<Struct>] {
        &self.structs
    }

    pub(super) fn enums(&self) -> &[Rc<Enum>] {
        &self.enums
    }

    pub(super) fn add_struct(&mut self, item: Struct) -> StructId {
        self.structs.push(Rc::new(item));
        StructId(self.structs.len() - 1)
    }

    pub(super) fn add_enum(&mut self, item: Enum) -> EnumId {
        self.enums.push(Rc::new(item));
        EnumId(self.enums.len() - 1)
    }

    pub(super) fn set_fields(&mut self, id: StructId, fields: Box<[StructField]>) {
        Rc::make_mut(&mut self.structs[id.0]).fields = fields;
    }

    pub(super) fn set_variants(&mut self, id: EnumId, variants: Box<[EnumVariant]>) {
        Rc::make_mut(&mut self.enums[id.0]).variants = variants;
    }

    pub(super) fn struct_copy_mut(&mut self, id: StructId) -> &mut bool {
        &mut Rc::make_mut(&mut self.structs[id.0]).copy
    }

    pub(super) fn enum_copy_mut(&mut self, id: EnumId) -> &mut bool {
        &mut Rc::make_mut(&mut self.enums[id.0]).copy
    }

    /// Gives every instance of a generic struct made so far `Copy`: they are verified later.
    pub(super) fn copy_struct_instances(&mut self, template: usize) {
        for id in self
            .struct_instances
            .clone()
            .into_iter()
            .filter_map(|((origin, _), id)| (origin == template).then_some(id))
        {
            *self.struct_copy_mut(id) = true;
        }
    }

    pub(super) fn copy_enum_instances(&mut self, template: usize) {
        for id in self
            .enum_instances
            .clone()
            .into_iter()
            .filter_map(|((origin, _), id)| (origin == template).then_some(id))
        {
            *self.enum_copy_mut(id) = true;
        }
    }

    /// Forgets an instance, so that using it again makes it again, and fails again.
    fn forget(&mut self, ty: Type) {
        match ty {
            Type::Struct(id) => {
                let found = &self.structs[id.0];
                if let Some(origin) = found.origin {
                    self.struct_instances.remove(&(origin, found.args.clone()));
                }
            }
            Type::Enum(id) => {
                let found = &self.enums[id.0];
                if let Some(origin) = found.origin {
                    self.enum_instances.remove(&(origin, found.args.clone()));
                }
            }
            _ => {}
        }
    }

    /// Starts an instance, which counts as one level deep until [`Self::leave`].
    fn enter(&mut self, position: Position, name: &str) -> Result<()> {
        let count = self.structs.len() + self.enums.len();
        if self.depth >= MAX_DEPTH || count >= MAX_INSTANCES {
            return Err(Error::GenericTooDeep(position, name.into()));
        }
        self.depth += 1;
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }
}

/// What each type parameter of a generic item is worked out to be, from the types of what it
/// is used with.
#[derive(Debug)]
pub(in crate::check) struct Bindings {
    placeholders: Vec<Type>,
    bound: Vec<Option<Type>>,
}

impl Bindings {
    pub(in crate::check) fn new(placeholders: &[Type]) -> Self {
        Self {
            placeholders: placeholders.to_vec(),
            bound: vec![None; placeholders.len()],
        }
    }

    fn index_of(&self, ty: Type) -> Option<usize> {
        self.placeholders
            .iter()
            .position(|placeholder| *placeholder == ty)
    }

    /// Takes the type arguments that are written as what the parameters are.
    pub(in crate::check) fn bind_all(
        &mut self,
        args: &[Type],
        name: &str,
        position: Position,
    ) -> Result<()> {
        if args.len() != self.bound.len() {
            return Err(Error::TypeArgCount {
                position,
                name: name.into(),
                expected: self.bound.len(),
                found: args.len(),
            });
        }
        for (slot, arg) in self.bound.iter_mut().zip(args) {
            *slot = Some(*arg);
        }
        Ok(())
    }

    /// The type arguments, if every parameter is worked out.
    pub(in crate::check) fn arguments(&self) -> Option<Vec<Type>> {
        self.bound.iter().copied().collect()
    }

    /// The index of the first parameter that is not worked out.
    pub(in crate::check) fn first_unbound(&self) -> Option<usize> {
        self.bound.iter().position(Option::is_none)
    }
}

impl Declarations {
    /// The type parameters of an item, each with what it stands for.
    pub(super) fn bound(generics: &[ast::TypeParam], types: &[Type]) -> Vec<(Box<str>, Type)> {
        generics
            .iter()
            .zip(types)
            .map(|(generic, ty)| (generic.name.clone(), *ty))
            .collect()
    }

    /// Whether a list of type arguments has a placeholder somewhere in it.
    fn generic_of(&self, args: &[Type]) -> Generic {
        let open = args.iter().any(|arg| match arg.thaw() {
            Type::Struct(id) => self.struct_def(id).generic != Generic::Concrete,
            Type::Enum(id) => self.enum_def(id).generic != Generic::Concrete,
            _ => false,
        });
        if open {
            Generic::Open
        } else {
            Generic::Concrete
        }
    }

    /// Fails for an argument that is not a plain type for now.
    fn check_args(args: &[Type], position: Position) -> Result<()> {
        if args.iter().any(|arg| matches!(arg, Type::Frozen(_))) {
            return Err(Error::TypeArgMode(position));
        }
        Ok(())
    }

    /// Checks the type parameters of an item, and makes a placeholder for each.
    pub(super) fn make_placeholders(&self, generics: &[ast::TypeParam]) -> Result<Vec<Type>> {
        for (index, generic) in generics.iter().enumerate() {
            if !generic.name.starts_with(|c: char| c.is_ascii_uppercase()) {
                return Err(Error::TypeParamName(generic.position, generic.name.clone()));
            }
            if generics[..index]
                .iter()
                .any(|other| other.name == generic.name)
            {
                return Err(Error::DuplicateTypeParam(
                    generic.position,
                    generic.name.clone(),
                ));
            }
            if !generic.bounds.is_empty() {
                return Err(Error::BoundsNotBuilt(
                    generic.position,
                    generic.name.clone(),
                ));
            }
        }
        let mut arena = self.arena.borrow_mut();
        Ok(generics
            .iter()
            .map(|generic| {
                let id = arena.add_struct(Struct {
                    module: Box::default(),
                    name: generic.name.clone(),
                    args: Box::default(),
                    origin: None,
                    generic: Generic::Parameter,
                    visibility: Visibility::Public,
                    open: false,
                    fields: Box::default(),
                    copy: false,
                    lines: Lines { first: 0, last: 0 },
                });
                Type::Struct(id)
            })
            .collect())
    }

    /// The placeholders for the type parameters of a proc.
    pub(super) fn proc_placeholders(&self, proc: &ast::Proc) -> Result<Vec<Type>> {
        self.make_placeholders(&proc.generics)
    }

    /// Makes the struct for a generic struct and a list of type arguments, or finds the one
    /// that was made.
    pub(super) fn instantiate_struct(
        &self,
        scope: Scope<'_>,
        template: usize,
        args: &[Type],
        position: Position,
    ) -> Result<StructId> {
        let key = (template, args.into());
        if let Some(id) = self.arena.borrow().struct_instances.get(&key) {
            return Ok(*id);
        }
        Self::check_args(args, position)?;
        let item = &self.struct_templates[template];
        let generic = self.generic_of(args);
        let id = {
            let mut arena = self.arena.borrow_mut();
            arena.enter(position, &item.item.name)?;
            let id = arena.add_struct(Struct {
                module: item.module.clone(),
                name: item.item.name.clone(),
                args: args.into(),
                origin: Some(template),
                generic,
                visibility: item.item.visibility,
                open: item.item.open,
                fields: Box::default(),
                copy: item.copy,
                lines: Lines {
                    first: item.item.position.line,
                    last: item.item.end_line,
                },
            });
            arena.struct_instances.insert(key.clone(), id);
            id
        };
        let env = Self::bound(&item.item.generics, args);
        let inner = Scope {
            module: &item.module,
            imports: &item.imports,
            generics: &env,
        };
        let fields = self.resolve_struct_fields(inner, &item.item);
        let mut arena = self.arena.borrow_mut();
        arena.leave();
        match fields {
            Ok(fields) => arena.set_fields(id, fields),
            Err(error) => {
                arena.struct_instances.remove(&key);
                return Err(error);
            }
        }
        let outermost = arena.depth == 0 && arena.ready;
        arena
            .unverified
            .push((Type::Struct(id), position, scope.module.into()));
        drop(arena);
        if outermost {
            self.verify_unverified().map_err(|(_, error)| error)?;
        }
        Ok(id)
    }

    /// Makes the enum for a generic enum and a list of type arguments, or finds the one that
    /// was made.
    pub(super) fn instantiate_enum(
        &self,
        scope: Scope<'_>,
        template: usize,
        args: &[Type],
        position: Position,
    ) -> Result<EnumId> {
        let key = (template, args.into());
        if let Some(id) = self.arena.borrow().enum_instances.get(&key) {
            return Ok(*id);
        }
        Self::check_args(args, position)?;
        let item = &self.enum_templates[template];
        let generic = self.generic_of(args);
        let id = {
            let mut arena = self.arena.borrow_mut();
            arena.enter(position, &item.item.name)?;
            let id = arena.add_enum(Enum {
                module: item.module.clone(),
                name: item.item.name.clone(),
                args: args.into(),
                origin: Some(template),
                generic,
                visibility: item.item.visibility,
                variants: Box::default(),
                copy: item.copy,
                lines: Lines {
                    first: item.item.position.line,
                    last: item.item.end_line,
                },
            });
            arena.enum_instances.insert(key.clone(), id);
            id
        };
        let env = Self::bound(&item.item.generics, args);
        let inner = Scope {
            module: &item.module,
            imports: &item.imports,
            generics: &env,
        };
        let variants = self.resolve_enum_variants(inner, &item.item);
        let mut arena = self.arena.borrow_mut();
        arena.leave();
        match variants {
            Ok(variants) => arena.set_variants(id, variants),
            Err(error) => {
                arena.enum_instances.remove(&key);
                return Err(error);
            }
        }
        let outermost = arena.depth == 0 && arena.ready;
        arena
            .unverified
            .push((Type::Enum(id), position, scope.module.into()));
        drop(arena);
        if outermost {
            self.verify_unverified().map_err(|(_, error)| error)?;
        }
        Ok(id)
    }

    /// Checks the instances that were made since the last time: that none holds itself, that
    /// `Copy` is on pure data, and that a field written `#T` is pure data. An instance that
    /// fails is forgotten, so each use of it is an error.
    fn verify_unverified(&self) -> result::Result<(), (Box<str>, Error)> {
        let pending = mem::take(&mut self.arena.borrow_mut().unverified);
        let mut failed = None;
        for (ty, position, site) in pending {
            if let Err(error) = self.verify_instance(ty, position) {
                self.arena.borrow_mut().forget(ty);
                failed.get_or_insert((site, error));
            }
        }
        failed.map_or(Ok(()), Err)
    }

    fn verify_instance(&self, ty: Type, position: Position) -> Result<()> {
        let (name, concrete, copy) = match ty {
            Type::Struct(id) => {
                let definition = self.struct_def(id);
                (
                    definition.name.clone(),
                    definition.generic.is_concrete(),
                    definition.copy,
                )
            }
            Type::Enum(id) => {
                let definition = self.enum_def(id);
                (
                    definition.name.clone(),
                    definition.generic.is_concrete(),
                    definition.copy,
                )
            }
            _ => return Ok(()),
        };
        if self.contains_itself(ty) {
            let name: Box<str> = self.name_of(ty).into();
            return Err(match ty {
                Type::Enum(_) => Error::RecursiveEnum(position, name),
                _ => Error::RecursiveStruct(position, name),
            });
        }
        if !concrete {
            return Ok(());
        }
        if let Type::Struct(id) = ty {
            self.verify_frozen_instance(id, position)?;
        }
        if copy {
            self.require_pure_data(ty, position)?;
            if let Some(held) = self.uncopyable_part(ty) {
                return Err(Error::NotCopyable(position, name, held));
            }
        }
        Ok(())
    }

    /// A field written `#T` in a generic struct has to be pure data in each instance.
    fn verify_frozen_instance(&self, id: StructId, position: Position) -> Result<()> {
        let definition = self.struct_def(id);
        let Some(origin) = definition.origin else {
            return Ok(());
        };
        let written = &self.struct_templates[origin].item.fields;
        for (field, found) in written.iter().zip(&definition.fields) {
            if field.ty.modifier == ast::Modifier::Frozen {
                self.require_pure_data(found.ty.thaw(), position)?;
            }
        }
        Ok(())
    }

    /// Makes a type for each generic struct and enum that stands for itself, with a placeholder
    /// for each type parameter. It checks what the generic type is made of, and its fields and
    /// variants are what a literal is worked out from.
    pub(super) fn validate_templates(&mut self, module: &str, ast: &ast::Module) -> Result<()> {
        for item in ast.structs.iter().filter(|item| !item.generics.is_empty()) {
            let index = self.modules[module].struct_templates[&item.name];
            let placeholders = self.make_placeholders(&item.generics)?;
            let scope = Scope {
                module,
                imports: &ast.imports,
                generics: &[],
            };
            let id = self.instantiate_struct(scope, index, &placeholders, item.position)?;
            self.struct_templates[index].own = Some((placeholders, Type::Struct(id)));
        }
        for item in ast.enums.iter().filter(|item| !item.generics.is_empty()) {
            let index = self.modules[module].enum_templates[&item.name];
            let placeholders = self.make_placeholders(&item.generics)?;
            let scope = Scope {
                module,
                imports: &ast.imports,
                generics: &[],
            };
            let id = self.instantiate_enum(scope, index, &placeholders, item.position)?;
            self.enum_templates[index].own = Some((placeholders, Type::Enum(id)));
        }
        Ok(())
    }

    /// Checks every instance made while declaring, and from now on an instance is checked as
    /// it is made.
    pub(super) fn finish_instances(&self) -> result::Result<(), (Box<str>, Error)> {
        self.verify_unverified()?;
        self.arena.borrow_mut().ready = true;
        Ok(())
    }

    /// The type that a generic struct is, with a placeholder for each of its parameters, and
    /// the placeholders.
    pub(in crate::check) fn struct_template_self(&self, index: usize) -> (&[Type], Type) {
        let (placeholders, ty) = self.struct_templates[index]
            .own
            .as_ref()
            .expect("every generic struct has its own type once declared");
        (placeholders, *ty)
    }

    pub(in crate::check) fn enum_template_self(&self, index: usize) -> (&[Type], Type) {
        let (placeholders, ty) = self.enum_templates[index]
            .own
            .as_ref()
            .expect("every generic enum has its own type once declared");
        (placeholders, *ty)
    }

    /// Makes a generic struct's instance for the arguments `bindings` worked out.
    pub(in crate::check) fn struct_for(
        &self,
        scope: Scope<'_>,
        template: usize,
        bindings: &Bindings,
        name: &str,
        position: Position,
    ) -> Result<StructId> {
        let args = self.require_arguments(bindings, name, position)?;
        self.instantiate_struct(scope, template, &args, position)
    }

    pub(in crate::check) fn enum_for(
        &self,
        scope: Scope<'_>,
        template: usize,
        bindings: &Bindings,
        name: &str,
        position: Position,
    ) -> Result<EnumId> {
        let args = self.require_arguments(bindings, name, position)?;
        self.instantiate_enum(scope, template, &args, position)
    }

    /// The type arguments, or an error that names the first type parameter that is not worked
    /// out.
    pub(in crate::check) fn require_arguments(
        &self,
        bindings: &Bindings,
        name: &str,
        position: Position,
    ) -> Result<Vec<Type>> {
        if let Some(args) = bindings.arguments() {
            return Ok(args);
        }
        let missing = bindings.first_unbound().unwrap_or(0);
        let parameter = self.name_of(bindings.placeholders[missing]);
        Err(Error::CannotInfer {
            position,
            parameter: parameter.into(),
            name: name.into(),
        })
    }

    /// Works out what the type parameters are from `pattern`, a type made of them, and the type
    /// `actual` that is there instead. Returns whether the two fit.
    pub(in crate::check) fn unify(
        &self,
        pattern: Type,
        actual: Type,
        bindings: &mut Bindings,
    ) -> bool {
        if let Some(index) = bindings.index_of(pattern) {
            if let Some(known) = bindings.bound[index] {
                return known == actual;
            }
            bindings.bound[index] = Some(actual);
            return true;
        }
        match (pattern, actual) {
            (Type::Struct(left), Type::Struct(right)) => {
                let (left, right) = (self.struct_def(left), self.struct_def(right));
                self.unify_args(
                    (left.origin, &left.args),
                    (right.origin, &right.args),
                    bindings,
                ) || (left.origin.is_none() && pattern == actual)
            }
            (Type::Enum(left), Type::Enum(right)) => {
                let (left, right) = (self.enum_def(left), self.enum_def(right));
                self.unify_args(
                    (left.origin, &left.args),
                    (right.origin, &right.args),
                    bindings,
                ) || (left.origin.is_none() && pattern == actual)
            }
            (Type::Frozen(_), Type::Frozen(_)) => {
                self.unify(pattern.thaw(), actual.thaw(), bindings)
            }
            _ => pattern == actual,
        }
    }

    fn unify_args(
        &self,
        left: (Option<usize>, &[Type]),
        right: (Option<usize>, &[Type]),
        bindings: &mut Bindings,
    ) -> bool {
        match (left.0, right.0) {
            (Some(one), Some(other)) if one == other => left
                .1
                .iter()
                .zip(right.1)
                .all(|(pattern, actual)| self.unify(*pattern, *actual, bindings)),
            _ => false,
        }
    }

    /// The type `ty` with each parameter replaced by what it was worked out to be, or `None`
    /// if one is not worked out yet.
    pub(in crate::check) fn substitute(
        &self,
        scope: Scope<'_>,
        ty: Type,
        bindings: &Bindings,
        position: Position,
    ) -> Result<Option<Type>> {
        if let Some(index) = bindings.index_of(ty) {
            return Ok(bindings.bound[index]);
        }
        match ty {
            Type::Struct(id) => {
                let definition = self.struct_def(id);
                let (Some(origin), true) = (definition.origin, definition.generic == Generic::Open)
                else {
                    return Ok(Some(ty));
                };
                let Some(args) =
                    self.substitute_all(scope, &definition.args, bindings, position)?
                else {
                    return Ok(None);
                };
                let id = self.instantiate_struct(scope, origin, &args, position)?;
                Ok(Some(Type::Struct(id)))
            }
            Type::Enum(id) => {
                let definition = self.enum_def(id);
                let (Some(origin), true) = (definition.origin, definition.generic == Generic::Open)
                else {
                    return Ok(Some(ty));
                };
                let Some(args) =
                    self.substitute_all(scope, &definition.args, bindings, position)?
                else {
                    return Ok(None);
                };
                let id = self.instantiate_enum(scope, origin, &args, position)?;
                Ok(Some(Type::Enum(id)))
            }
            Type::Frozen(_) => {
                let Some(inner) = self.substitute(scope, ty.thaw(), bindings, position)? else {
                    return Ok(None);
                };
                self.frozen(inner, position).map(Some)
            }
            other => Ok(Some(other)),
        }
    }

    fn substitute_all(
        &self,
        scope: Scope<'_>,
        types: &[Type],
        bindings: &Bindings,
        position: Position,
    ) -> Result<Option<Vec<Type>>> {
        let mut done = Vec::with_capacity(types.len());
        for ty in types {
            match self.substitute(scope, *ty, bindings, position)? {
                Some(found) => done.push(found),
                None => return Ok(None),
            }
        }
        Ok(Some(done))
    }

    /// If `expected` is an instance of the generic type `origin`, takes its arguments as what
    /// the parameters are.
    pub(in crate::check) fn bind_expected(
        &self,
        expected: Option<Type>,
        origin: usize,
        bindings: &mut Bindings,
    ) {
        let args = match expected.map(Type::thaw) {
            Some(Type::Struct(id)) => {
                let definition = self.struct_def(id);
                (definition.origin == Some(origin)).then(|| definition.args.clone())
            }
            Some(Type::Enum(id)) => {
                let definition = self.enum_def(id);
                (definition.origin == Some(origin)).then(|| definition.args.clone())
            }
            _ => None,
        };
        let Some(args) = args else { return };
        for (slot, arg) in bindings.bound.iter_mut().zip(args.iter()) {
            slot.get_or_insert(*arg);
        }
    }

    /// The instance of a generic proc for these type arguments, which is made and has its body
    /// checked later.
    pub(in crate::check) fn instantiate_proc(
        &self,
        module: &str,
        name: &str,
        args: &[Type],
        position: Position,
    ) -> Result<Rc<Signature>> {
        let key = InstanceKey {
            module: module.into(),
            name: name.into(),
            args: args.into(),
        };
        if let Some(found) = self.arena.borrow().proc_instances.get(&key) {
            return Ok(Rc::clone(found));
        }
        Self::check_args(args, position)?;
        if self.arena.borrow().proc_instances.len() >= MAX_INSTANCES {
            return Err(Error::GenericTooDeep(position, name.into()));
        }
        let template = self
            .proc_template(module, name)
            .expect("an instance is made of a generic proc, which has a template");
        let env = Self::bound(&template.item.generics, args);
        let scope = Scope {
            module: &template.module,
            imports: &template.imports,
            generics: &env,
        };
        let signature = Rc::new(self.signature(scope, &template.item)?);
        // an instance made of type parameters is the call of one generic proc in another: it is
        // checked with the proc, and never built
        let built = self.generic_of(args) == Generic::Concrete;
        let mut arena = self.arena.borrow_mut();
        arena
            .proc_instances
            .insert(key.clone(), Rc::clone(&signature));
        if built {
            arena.pending.push(key);
        }
        Ok(signature)
    }

    pub(in crate::check) fn proc_template(
        &self,
        module: &str,
        name: &str,
    ) -> Option<&ProcTemplate> {
        self.proc_templates.get(&(module.into(), name.into()))
    }

    /// The instances of generic procs that were made and whose bodies are not checked yet,
    /// each with its signature. Asking again gives the ones made since.
    pub(in crate::check) fn take_pending(&self) -> Vec<(InstanceKey, Rc<Signature>)> {
        let mut arena = self.arena.borrow_mut();
        let keys = mem::take(&mut arena.pending);
        keys.into_iter()
            .map(|key| {
                let signature = Rc::clone(&arena.proc_instances[&key]);
                (key, signature)
            })
            .collect()
    }
}
